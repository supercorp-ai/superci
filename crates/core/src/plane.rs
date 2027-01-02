//! A control plane: the part that lives in the user's own cloud account (Cloudflare, AWS or Modal). It is headless: setup
//! and changes happen in the dashboard on the user's machine, which gives the control plane its GitHub App credentials and
//! AWS connect token as the runtime's encrypted secrets. Online, a control plane answers only:
//! - `POST /webhook`: the App's `workflow_job` events (signed with the App's webhook secret);
//! - `GET /.well-known/openid-configuration`, `/.well-known/jwks.json`: its OpenID Connect identity (public keys only),
//!   which the connected AWS account trusts;
//! - `POST /aws/callback`: the dashboard reporting the AWS role it made, with a one-time token (closes once used);
//! - `GET /health`: whether GitHub and AWS are connected (yes/no only), for the setup page.
//! Each job labelled for it runs on a spot machine in the connected AWS account.
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::pin::pin;

use futures::channel::{mpsc, oneshot};
use futures::future::{select, Either};
use futures::stream::{FuturesUnordered, StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};

use crate::aws::{self, Credentials, Launch};
use crate::cache;
use crate::catalog::{Ctx, Meter, Per};
use crate::crypto::{safe_eq, sha256_hex, verify_hub_signature, SigningKeyStore};
use crate::github::{self, App, Owner};
use crate::gitlab::{self, GitLab};
use crate::kept_images;
use crate::people::{self, Asker, By, Need, Role};
use crate::io::{before, done, Containers, get_json, put_json, Clock, Http, Request, Response, Result, Store, Timer, Work};
use crate::spec::{aws_instance_types, disk_speed, Capacity, Size, Spec, DISK_IOPS_INCLUDED, DISK_MIBS_INCLUDED};
use crate::ways::{way, Of, To, Within};

pub const AUDIENCE: &str = "superci";
/// How long a job's machine lives in a cloud, in minutes: the longest a job may run as set (six hours unless set),
/// never more than that cloud lets a machine live.
/// The layer store's own disk of a machine that has one, an hour (its size, and its speed above what AWS includes).
pub fn store_disk_usd_per_hour(gb_month: f64, layers: bool, at_ms: u64) -> f64 {
    if !layers { return 0.0 }
    aws::extras_usd_per_hour(gb_month, cache::STORE_DISK.0, cache::STORE_DISK.1, DISK_IOPS_INCLUDED, false, at_ms)
}

/// How long a machine that keeps its job's images after the job may take before it is ended all the same (it gives
/// itself three minutes, see `aws::with_keep`).
pub const KEEPING_MS: u64 = 5 * 60_000;

pub fn job_minutes(set: Option<u32>, cloud: &str) -> u32 { set.unwrap_or(MAX_JOB_MINUTES).clamp(1, max_minutes(cloud)) }

/// The longest a cloud lets a machine live, in minutes. AWS sets no limit, so there it is the longest GitHub lets a
/// job run on a runner of your own (five days); Cloudflare keeps a container six hours at most; a Modal sandbox
/// lives a day at most. The longest a job may run (`Routing::max_minutes`, six hours unless set) is never more. (A
/// sandbox provider's is its account's plan's: see `minutes_there`.)
pub fn max_minutes(cloud: &str) -> u32 {
    match cloud { "cloudflare" => 6 * 60, "modal" => 24 * 60, _ => 5 * 24 * 60 }
}

/// Why a job of a public repository not allowed here (Settings) is refused: what its page says, with its Allow button
/// (the dashboard knows the refusal by it).
pub const PUBLIC_REFUSED: &str = "a public repository: allow it in the dashboard (Settings) for its jobs to run on your clouds";

/// What the runtime gives a control plane: its id and label, and (once set up on the user's machine) the App and AWS connect
/// token from its secrets.
#[derive(Clone)]
pub struct Config {
    pub plane_id: String,
    /// Where it is reached, when that is not the root of a host (`https://ci.example.com/superci`: a proxy that gives it
    /// a path and takes that path off what it passes on). None: the host each request came to.
    pub public_url: Option<String>,
    /// The label workflows name (`runs-on: superci`), and the ones it also answers to: a label changed in the
    /// dashboard keeps the one before working until that is removed, so no workflow has to change the same day.
    pub label: String,
    pub more_labels: Vec<String>,
    /// What it is called where people read it (the dashboard's header, the App's name, what it says on a job it
    /// could not run), when that is not SuperCI: a team's own name for its CI (AcmeCI).
    pub name: Option<String>,
    pub app: Option<App>,
    /// GitHub Apps for further organizations (a private App belongs to one account, so each has its own); `app` is
    /// the first one made.
    pub more_apps: Vec<App>,
    /// GitLab, when connected from the dashboard (jobs from its projects' webhooks).
    pub gitlab: Option<GitLab>,
    /// Further GitLab connections (another GitLab, or another account's token); `gitlab` is the first one made.
    pub more_gitlabs: Vec<GitLab>,
    /// Gitea, when connected (jobs from its repositories' webhooks), and each further connection: the first is in front.
    pub giteas: Vec<crate::gitea::Gitea>,
    /// What a computer may sign in to it with, where it keeps its settings itself (see `signin`).
    pub sign_ins: Vec<crate::signin::Application>,
    /// What its program says it is, and how it takes newer ones itself, where it does (see `updates`).
    pub version: String,
    pub updates: Option<std::sync::Arc<dyn crate::updates::Updates>>,
    pub aws_region: Option<String>,
    pub aws_connect_token: Option<String>,
    /// The AWS regions machines go to, in order, set from the dashboard: the next one when a region has no spot
    /// capacity (or quota) left. None set: the connection's region.
    pub aws_regions: Vec<String>,
    /// Networks of the account's own, by region, set from the dashboard: machines there start in these subnets and
    /// security groups, not in the control plane's own network.
    pub aws_networks: HashMap<String, aws::GivenNetwork>,
    /// Where Cloudflare's containers start: a Durable Object location hint ("enam", "weur"…), or "auto" (Cloudflare
    /// chooses). Set from the dashboard; eastern North America (near GitHub and GitLab) when unset.
    pub cloudflare_location: String,
    /// Where GitHub's full image is published for Cloudflare's containers (see `docker::start`); none: the
    /// container's own small image.
    pub cloudflare_image: Option<String>,
    /// Set by each dashboard session on your machine (through the cloud's API): keys to read `/status`, each with
    /// the time it expires (ms).
    pub device_keys: Vec<(u64, String)>,
    /// The same keys by name (`DEVICE_KEY_<expires>_<random>`, as kept), for whoever looks after the CI to see
    /// which computers have one.
    pub device_key_names: Vec<(String, String)>,
    /// Keys that only read (`superci keys create`, for a coding agent or a script that should look and not change):
    /// each with the time it expires (ms), its name, and the SHA-256 of the key (the key itself is not kept here).
    /// Set through the cloud's API like the dashboard's, as READ_KEY_<expires, unix seconds>_<NAME>.
    pub read_keys: Vec<(u64, String, String)>,
    /// A one-time token for moving to another control plane, set by the dashboard through the cloud's API (so only
    /// someone who controls this cloud account can ask): the old one hands over its settings with it, the new one
    /// takes its history and GitLab's project runners with it.
    pub move_token: Option<String>,
    /// Launchers in other clouds (Cloudflare containers, Modal sandboxes), set from the dashboard.
    pub launchers: Vec<Launcher>,
    /// The keys of the sandbox providers whose machines jobs run in (SANDBOX_KEY_<PROVIDER>), each its provider's own,
    /// made for SuperCI: they take nothing else (no signed token of this control plane's). Never said in an answer.
    pub sandbox_keys: Vec<(crate::sandboxes::Sandboxes, String)>,
    /// Where jobs run, set from the dashboard (workflows only say `runs-on: <label>`).
    pub routing: Routing,
    /// Machines started by this control plane itself: containers (a Cloudflare control plane with its container
    /// application) or sandboxes (a Modal control plane), in `own_cloud`.
    pub containers: bool,
    pub own_cloud: String,
    /// The further accounts and runners (see `Records`).
    pub records: Records,
    /// When the control plane runs in AWS: its own account and the region for machines, and the runtime's credentials
    /// (no role to assume, no OpenID Connect).
    pub aws_own: Option<(String, String)>,
    /// A control plane in AWS whose AWS runners were removed (`AWS_RUNNERS=off`): it starts no machines there.
    pub aws_runners_off: bool,
    pub aws_own_creds: Option<Credentials>,
    /// The AWS account this control plane, itself elsewhere, runs jobs in has the layer store's converter, in the
    /// connection's region, and the control plane's role there may call it.
    pub aws_converter: bool,
    /// Who asks what is asked now, where the runtime says so: a front of its own signs people in and passes nothing on
    /// that it has not (see `people`). None: by the keys the request comes with.
    pub asker: Option<crate::people::Asker>,
    /// Where the programs a job's machine fetches are for anyone to read, each at its key (`cache::job_key`), with no slash
    /// after it: for a container whose control plane neither starts it nor runs in AWS. None: they are in the buckets of
    /// the AWS account connected.
    pub programs_at: Option<String>,
    /// Rules over it from outside it, which nothing in it changes (see `rules`).
    pub rules: std::sync::Arc<dyn crate::rules::Rules>,
    /// Where these settings are, for a control plane that keeps them itself (see `keeps`). None: in the cloud it runs in.
    pub keeps: Option<std::sync::Arc<dyn crate::keeps::Keeps>>,
    pub image_owner: String,
    pub image_name: String,
    pub instance_types: Vec<String>,
    /// The default machine (`runs-on: superci`), set from the dashboard; a job's label may ask for another.
    pub machine: Spec,
    /// Secrets kept for runs from a computer (`superci secrets create`), each a setting of its own
    /// (SECRET_<NAME>_<its scope's id>), by setting.
    pub secrets: Vec<(String, crate::secrets::Stored)>,
}

/// This control plane's version (SuperCI's): the dashboard offers an update when it is older than the dashboard.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Optional public revision for rehearsals that share a version. Set it for both the plane and CLI builds.
pub const BUILD: Option<&str> = option_env!("SUPERCI_BUILD_ID");

#[path = "app_asks.rs"]
mod app_asks;
#[path = "beside.rs"]
mod beside;
#[path = "gitea_jobs.rs"]
mod gitea_jobs;
#[path = "gone_labels.rs"]
mod gone_labels;
#[path = "label_rows.rs"]
mod label_rows;
#[path = "route_jobs.rs"]
pub mod route_jobs;
#[path = "past_jobs.rs"]
mod past_jobs;
#[path = "skips.rs"]
mod skips;
pub use route_jobs::Route;
pub use label_rows::{month_of, Usage, CARRIER_FILE, CARRIER_PS1, CARRIER_SH, CARRIER_YML, MARGIN_MIN, STALL_MS};

impl Config {
    /// The CI's queues: those kept, or, before any is, `standard` as its order and machine are (its rows those in the
    /// order and not taken out, in order).
    pub fn queues(&self) -> Vec<Queue> {
        // (Kept: the default queue's runners are the order's, as placement reads them, see `keep_default`.)
        if !self.records.queues.is_empty() {
            let default = self.default_queue();
            // (And its machine the control plane's, which an older SuperCI sets as it always has.)
            // (A runner service is in another queue while it is connected: in the order, taken out of it or not.)
            let connected = |w: &String| crate::vendors::vendor(w).is_none() || self.routing.order.iter().any(|p| p.cloud == *w);
            return self.records.queues.iter().cloned().map(|mut q| { if q.name == default { q.order = self.routing.order.iter().filter(|p| !p.off).map(|p| p.cloud.clone()).collect(); q.machine = self.machine.clone() } else { q.order.retain(connected) } q }).collect()
        }
        vec![standard_queue(&self.routing, &self.machine)]
    }

    /// The queues, the default one first.
    pub fn queues_default_first(&self) -> Vec<Queue> { let d = self.default_queue(); let mut q = self.queues(); q.sort_by_key(|q| q.name != d); q }

    /// The queue a label without `queue=` goes to.
    pub fn default_queue(&self) -> String { self.routing.default_queue.clone().unwrap_or_else(|| STANDARD.into()) }

    /// The queue a label names (none: the default one), or why there is none to go to: no such queue, or one kept by
    /// a newer SuperCI with what this one does not know.
    pub fn queue_for(&self, named: Option<&str>) -> std::result::Result<Queue, String> {
        let queues = self.queues();
        let want = named.map(str::to_string).unwrap_or_else(|| self.default_queue());
        let Some(q) = queues.iter().find(|q| q.name == want) else {
            // (A name it had: what it is called now, for the label to say.)
            if let Some(now) = queues.iter().find(|q| q.was.contains(&want)) { return Err(format!("the queue {want} was renamed {}: label its jobs queue={}", now.name, now.name)) }
            return Err(format!("queue={want} is no queue of {} (its queues: {})", self.name(), queues.iter().map(|q| q.name.as_str()).collect::<Vec<_>>().join(", ")))
        };
        if !q.other.is_empty() || !q.allow.other.is_empty() { return Err(format!("the queue {want} has settings a newer SuperCI made: update the control plane ({}) for its jobs to run", way(To::Update))) }
        Ok(q.clone())
    }

    /// Why a job of `repo` may not run in `queue`: other queues pin the repository and this one does not (None: it may).
    pub fn pinned_elsewhere(&self, queue: &str, repo: &str) -> Option<String> {
        let pinning: Vec<String> = self.queues().into_iter().filter(|q| q.pins.iter().any(|p| repo_like(p, repo))).map(|q| q.name).collect();
        (!pinning.is_empty() && !pinning.iter().any(|q| q == queue)).then(|| format!("{repo} runs only in {} (pinned there), and this job's queue is {queue}", pinning.join(" and ")))
    }

    /// A label's machine with what its queue's machine says where the label says nothing (a queue there is none of:
    /// the CI's machine, and the job fails at its placement, saying so).
    pub fn machine_for(&self, label: &Spec) -> Spec {
        let mut s = label.or(&self.queue_for(label.queue.as_deref()).map(|q| q.machine).unwrap_or_else(|_| self.machine.clone()));
        s.folder = s.own_image().is_some_and(|i| !self.routing.images.contains_key(i));
        // (As `Spec::or` takes a queue's: a label that names a system, a GPU or a machine family has its own.)
        s.arch_unsaid = label.arch.is_none() && label.os.is_none() && label.gpu.is_none() && label.families.is_empty();
        s.size_unsaid = label.cpu.is_none() && label.ram_gb.is_none();
        s
    }

    /// Every label it answers to, its own first.
    pub fn labels(&self) -> Vec<String> { std::iter::once(self.label.clone()).chain(self.more_labels.iter().filter(|l| **l != self.label).cloned()).collect() }

    /// The labels as set in the dashboard (a JSON list, the one workflows are shown first): taken when it holds at
    /// least one that can be a label.
    pub fn set_labels(&mut self, json: &str) {
        let mut set: Vec<String> = serde_json::from_str::<Vec<String>>(json).unwrap_or_default().into_iter().map(|l| l.to_ascii_lowercase()).filter(|l| crate::spec::valid_label(l).is_ok()).collect();
        set.dedup();
        if let Some(first) = set.first().cloned() { self.label = first; self.more_labels = set.split_off(1); }
    }

    /// The settings the dashboard keeps in the control plane's own cloud (SSM parameters on AWS, a Dict on Modal),
    /// by name. An empty value is one taken away.
    pub fn read_settings(&mut self, all: &[(String, String)]) {
        let get = |n: &str| all.iter().find(|(k, v)| k == n && !v.is_empty()).map(|(_, v)| v.as_str());
        let named = |prefix: &'static str| all.iter().filter(move |(k, v)| k.starts_with(prefix) && !v.is_empty());
        if let Some(v) = get("LABELS") { self.set_labels(v) }
        if let Some(v) = get("NAME") { self.set_name(v) }
        let app: Option<crate::github::App> = get("GITHUB_APP").and_then(|v| serde_json::from_str(v).ok());
        // One for each further organization's GitHub App: GITHUB_APP_<its id>.
        self.more_apps = named("GITHUB_APP_").filter_map(|(_, v)| serde_json::from_str::<crate::github::App>(v).ok()).filter(|a| app.as_ref().is_none_or(|f| f.id != a.id)).collect();
        self.app = app;
        self.launchers = get("LAUNCHERS").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
        self.sandbox_keys = crate::sandboxes::KEYED.into_iter().filter_map(|s| Some((s, get(&s.secret())?.trim().to_string()))).filter(|(_, k)| !k.is_empty()).collect();
        self.routing = get("ROUTING").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
        self.gitlab = get("GITLAB").and_then(|v| serde_json::from_str(v).ok());
        // One for each further GitLab connection: GITLAB_<its name>.
        self.more_gitlabs = named("GITLAB_").filter_map(|(_, v)| serde_json::from_str::<crate::gitlab::GitLab>(v).ok()).filter(|g| crate::gitlab::valid_id(&g.id)).collect();
        // The same of Gitea: GITEA, and GITEA_<its name>.
        let gitea = |v: &str| serde_json::from_str::<crate::gitea::Gitea>(v).ok();
        self.giteas = get("GITEA").and_then(|v| gitea(v)).map(|g| crate::gitea::Gitea { id: String::new(), ..g }).into_iter()
            .chain(named("GITEA_").filter_map(|(_, v)| gitea(v)).filter(|g| crate::gitlab::valid_id(&g.id))).collect();
        self.sign_ins = crate::signin::applications(&get);
        self.machine = get("MACHINE").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
        // One per dashboard session: DEVICE_KEY_<expires, unix seconds>_<random>.
        self.device_keys = named("DEVICE_KEY_").filter_map(|(n, v)| Some((n["DEVICE_KEY_".len()..].split('_').next().unwrap_or_default().parse::<u64>().ok()? * 1000, v.clone()))).collect();
        self.device_key_names = named("DEVICE_KEY_").filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.to_string(), v.clone())).collect();
        // One per key that only reads: READ_KEY_<expires, unix seconds>_<NAME>, holding the key's SHA-256.
        self.read_keys = named("READ_KEY_").filter_map(|(n, v)| read_key(n, v)).collect();
        self.move_token = get("MOVE_TOKEN").map(str::to_string);
        if let Some(l) = get("CF_LOCATION").filter(|l| CLOUDFLARE_LOCATIONS.iter().any(|(k, _)| k == l)) { self.cloudflare_location = l.to_string() }
        self.cloudflare_image = get("CF_IMAGE").and_then(image_address);
        // The region and one-time token the dashboard gives an AWS account's connecting (a control plane in AWS has none).
        let connect: serde_json::Value = get("AWS_CONNECT").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
        (self.aws_region, self.aws_connect_token) = (connect["region"].as_str().map(str::to_string), connect["token"].as_str().map(str::to_string));
        self.aws_regions = get("AWS_REGIONS").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
        self.aws_networks = get("AWS_NETWORKS").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
        self.aws_runners_off = get("AWS_RUNNERS") == Some("off");
        self.secrets = named("SECRET_").filter_map(|(n, v)| Some((n.clone(), serde_json::from_str::<crate::secrets::Stored>(v).ok()?))).collect();
    }

    /// What it is called: SuperCI, unless given a name of its own.
    pub fn name(&self) -> &str { self.name.as_deref().unwrap_or("SuperCI") }

    /// The name as set in the dashboard: taken when it can be one (see `spec::valid_name`).
    pub fn set_name(&mut self, name: &str) {
        let name = name.trim();
        self.name = (name != "SuperCI" && crate::spec::valid_name(name).is_ok()).then(|| name.to_string());
    }

    /// What a label asks for, by any of its labels.
    pub fn parse(&self, label: &str) -> Option<std::result::Result<Spec, String>> { Spec::parse_among(label, &self.labels()) }

    /// What the label of a job already taken asks for: by any of its labels, or by the one it was taken under, which may
    /// have been taken out since (its job goes on).
    pub fn parse_taken(&self, label: &str) -> Option<std::result::Result<Spec, String>> {
        self.parse(label).or_else(|| { let base = gone_labels::base(label); Spec::parse(label, &base).filter(|_| gone_labels::can_be(&base)) })
    }

    pub fn new(plane_id: String) -> Self {
        Config {
            plane_id,
            label: "superci".into(),
            more_labels: Vec::new(),
            name: None,
            own_cloud: "cloudflare".into(),
            records: Records::default(),
            app: None,
            gitlab: None,
            more_gitlabs: Vec::new(),
            giteas: Vec::new(),
            sign_ins: Vec::new(),
            version: VERSION.into(),
            updates: None,
            more_apps: Vec::new(),
            aws_region: None,
            aws_connect_token: None,
            aws_regions: Vec::new(),
            aws_networks: HashMap::new(),
            cloudflare_location: "enam".into(),
            cloudflare_image: None,
            device_keys: Vec::new(),
            device_key_names: Vec::new(),
            asker: None,
            read_keys: Vec::new(),
            move_token: None,
            launchers: Vec::new(),
            sandbox_keys: Vec::new(),
            routing: Routing::default(),
            containers: false,
            aws_own: None,
            aws_runners_off: false,
            aws_own_creds: None,
            public_url: None,
            aws_converter: false,
            programs_at: None,
            rules: std::sync::Arc::new(crate::rules::NoRules),
            keeps: None,
            // RunsOn's public GitHub-compatible Ubuntu 24.04 image: its snapshot is warm, so machines start in seconds.
            image_owner: "135269210855".into(),
            image_name: "runs-on-v2.2-ubuntu24-full-x64-*".into(),
            instance_types: ["c8a.xlarge", "m8a.xlarge", "c7a.xlarge", "m7a.xlarge", "c8i.xlarge", "m8i.xlarge", "c7i.xlarge", "m7i.xlarge"].map(String::from).to_vec(),
            machine: Spec::default(),
            secrets: Vec::new(),
        }
    }

    /// Every GitHub App of this control plane: the first, then one for each further organization.
    pub fn apps(&self) -> impl Iterator<Item = &App> { self.app.iter().chain(self.more_apps.iter()) }

    /// Every GitLab connection of this control plane: the first, then each further one.
    /// A sandbox provider's key, by the provider's word.
    pub fn sandbox_key(&self, provider: &str) -> Option<(crate::sandboxes::Sandboxes, &str)> { self.sandbox_keys.iter().find(|(s, _)| s.word() == provider).map(|(s, k)| (*s, k.as_str())) }

    pub fn gitlabs(&self) -> impl Iterator<Item = &GitLab> { self.gitlab.iter().chain(self.more_gitlabs.iter()) }
    /// Every Gitea connection.
    pub fn giteas(&self) -> impl Iterator<Item = &crate::gitea::Gitea> { self.giteas.iter() }
}

/// A job among the live ones, as it is now.
fn put_live(live: &mut Vec<(String, Job)>, key: &str, j: &Job) {
    match live.iter_mut().find(|(k, _)| k == key) { Some((_, kept)) => *kept = j.clone(), None => live.push((key.to_string(), j.clone())) }
}

/// What a sweep read once (see `Cache::sweeping`).
/// `refused`: what AWS said when it had no machine for a job that waits, by what was asked for (see `asked_alike`), and
/// where that was: the others that wait for the same are not asked for again in the same sweep. `asked`: what is being
/// asked for such a job, and which (see `Line::puts_off`).
#[derive(Default)]
struct Sweeping { jobs: Vec<(String, Job)>, spend: Option<Spent>, refused: HashMap<String, (String, String, bool)>, asked: HashMap<String, String> }

/// What machines cost this month and today, by place (see `place_of`), and by queue.
#[derive(Clone, Default)]
struct Spent { month: HashMap<String, f64>, today: HashMap<String, f64>, queue_month: HashMap<String, f64>, queue_today: HashMap<String, f64> }

/// Minutes as a person says them (90 minutes, 6 hours, 1 hour 30 minutes).
fn minutes_said(m: u32) -> String {
    let (h, rest) = (m / 60, m % 60);
    let unit = |n: u32, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    match (h, rest) { (0, r) => unit(r, "minute"), (h, 0) => unit(h, "hour"), (h, r) => format!("{} {}", unit(h, "hour"), unit(r, "minute")) }
}

/// Days' sums (by place or by queue), by the day's number since the epoch.
type ByDay = std::collections::BTreeMap<u64, std::collections::BTreeMap<String, f64>>;

/// Some days' totals: each hour's, by the hour since the epoch; each day's spend by place and by queue, and its minutes
/// by place.
#[derive(Default)]
struct Totals { hours: std::collections::BTreeMap<u64, Hour>, spend: ByDay, queues: ByDay, minutes: ByDay }

/// What a runtime keeps between requests while it is alive (credentials, tokens, the image id).
#[derive(Default)]
pub struct Cache {
    /// The control plane's address as this process last read or wrote it (read and written again when a request comes
    /// to another).
    plane_url: RefCell<Option<String>>,
    /// Its settings record (see `SETTINGS`) as last read, and when (ms): read again ten seconds on, or at once by what
    /// must see a write just made (the status, a write).
    settings: RefCell<Option<(u64, Option<Stored>)>>,
    /// Whether the jobs' indexes are complete (once they are, they stay so); and the days' minutes by place.
    indexed: std::cell::Cell<bool>,
    minutes_in: std::cell::Cell<bool>,
    /// While a sweep runs: the live jobs as it read them, with each job it has written since, and the spend as it read
    /// it. Each waiting job it tries again is placed against these, not against every job and day read again: with
    /// hundreds waiting that was hundreds of thousands of reads, and a sweep that ran past its time (see `sweep`).
    sweeping: RefCell<Option<Sweeping>>,
    /// Within one request (a webhook, a command): the live jobs as first read, with each job it has written since. A
    /// launch weighs them several times (its place, limits, quotas, spot endings): each was a read of every live job.
    live: RefCell<Option<Vec<(String, Job)>>>,
    /// Whether this process alone writes the store (a Durable Object). Then the live jobs are read once and kept as each
    /// write leaves them, and read anew by each round, not each request: hundreds of events at once had a copy each.
    pub alone: std::cell::Cell<bool>,
    /// While they are read for that (by how many): the jobs written meanwhile, which what was read may not have.
    reading: std::cell::Cell<usize>,
    missed: RefCell<Vec<(String, Job)>>,
    /// Runners' links known to be a job's (`rjob:<token>`), until when; and a count for posts of lines in one
    /// millisecond (see `ControlPlane::lines_in`).
    runner_links: RefCell<HashMap<String, u64>>,
    lines_seq: std::cell::Cell<u64>,
    /// When each dashboard key's use was last noted (by its name), so it is noted ten minutes apart at most.
    key_seen: RefCell<HashMap<String, u64>>,
    installed: RefCell<Option<(Option<bool>, u64)>>,
    /// Each role's credentials, as last had.
    creds: RefCell<HashMap<String, Credentials>>,
    tokens: RefCell<HashMap<u64, (String, u64)>>,
    /// The machine image per region and architecture (its id and its disk's size), and until when it is taken as current.
    image: RefCell<HashMap<String, ((String, u32, String), u64)>>,
    /// Which of a set of machine types a region has, and until when that is taken as current.
    types: RefCell<HashMap<String, (Vec<String>, u64)>>,
    /// A region's spot prices for a set of types, by (type, zone) (see `spot_steps`), and until when.
    spot_prices: RefCell<HashMap<String, (HashMap<(String, String), f64>, u64)>>,
    /// What the GitHub App asks for and the GitLab token's scopes, and until when they are taken as current.
    app_permissions: RefCell<HashMap<u64, (serde_json::Value, u64)>>,
    /// Each App's address on GitHub as GitHub last said it (its owner may rename the App there).
    app_slugs: RefCell<HashMap<u64, String>>,
    /// Each GitLab connection's token as GitLab last said it (its scopes; its last day, or that GitLab refuses it).
    gitlab_tokens: RefCell<HashMap<String, (Option<Vec<String>>, serde_json::Value, u64)>>,
    /// The public repositories the App is installed on, and until when they are taken as current.
    public_repos: RefCell<Option<(serde_json::Value, u64)>>,
    /// The control plane's own network per AWS region (None: not made there), and until when it is taken as current.
    network: RefCell<HashMap<String, (Option<aws::Network>, u64)>>,
    /// Whether a region's cache bucket has this version's `superci-cache`, and until when that is taken as current.
    cache_ready: RefCell<HashMap<String, (bool, u64)>>,
    /// GitHub's keys for its jobs' tokens, and when they were fetched.
    github_keys: RefCell<Option<(serde_json::Value, u64)>>,
    /// Per organization: whether its default runner group lets public repositories' jobs reach SuperCI's runners,
    /// and until when that is taken as current.
    runner_groups: RefCell<HashMap<String, (bool, u64)>>,
    /// Whether an organization's default runner group leaves a repository out, by repository, and until when that is
    /// good (see `left_out`).
    left_out: RefCell<HashMap<String, (bool, u64)>>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Identity { signing: SigningKeyStore }

#[derive(Serialize, Deserialize, Clone)]
pub struct AwsConnection { pub account_id: String, pub region: String, pub role_arn: String, pub connected: bool, pub error: Option<String>,
    /// A further account's word (none: the first, the account `aws`), and the regions its machines start in.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub regions: Vec<String> }

impl AwsConnection {
    /// The account's word.
    fn account(&self) -> &str { if self.name.is_empty() { "aws" } else { &self.name } }
}

/// Where an AWS account's notes are kept (what AWS said of it: its spot pools, its templates, whether it may ask for
/// many pools at once): zones and rules are each account's own.
fn aws_notes(account: &str) -> String { if account == "aws" { "aws:".to_string() } else { format!("aws:{account}:") } }

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Job {
    pub job_id: u64, pub run_id: u64, pub repo: String, pub state: String, pub at_ms: u64,
    /// A run from a computer's job kept to SuperCI's own runners (`superci runs create --runners=api`): never carried
    /// to a vendor's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub api_only: bool,
    pub runner: Option<String>, pub runner_id: Option<u64>, pub installation_id: u64,
    /// The workflow dispatch hosting this runner, separate from the run that requested it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub carrier_run_id: Option<u64>,
    /// The runner it ran on ("aws", "cloudflare", "modal", or a further one's word), the machine's id there, and its kind.
    pub cloud: String, pub machine_id: Option<String>, pub machine_type: Option<String>,
    /// On a runner service's machine, where a route sent it (see `keep_there`): kept to be listed and counted, its
    /// machine never SuperCI's to start, stop or look after.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub there: bool,
    /// The computer of your own it ran on, by its name (a runner of computers' job).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub computer: Option<String>,
    /// Why the first computer row could not run the job. Kept separately from errors on its actual runner.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub computer_note: Option<String>,
    /// The Xcode it asks for and no Mac before its place in the order has: it waits for it, or went on without.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub no_xcode: Option<String>,
    /// Your own computers before its place that lack nothing for it but its architecture: it waits for one of the two to
    /// change, or went on past them.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub no_arch: Option<crate::archs::Lack>,
    /// The runner services before the row it ran on, passed over: as its run's route job said of them ("Blacksmith has no
    /// free minutes left for another job"), or as the job names SuperCI's label itself, not through a route job
    /// ("Blacksmith passed over: …").
    #[serde(default, skip_serializing_if = "Option::is_none")] pub route_note: Option<String>,
    /// Its run's route job sent it here (asked only where its queue's order has a runner service).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub routed: bool,
    /// In a queue with Auto: why its row came first ("Auto: Blacksmith · 2 CPU $0.09 (…) before GitHub · 4 CPU $0.16 (…)").
    /// A run from a computer's job: its workflow's name, as GitHub would say it, where `workflow` is its file's path
    /// (none: the same). What its estimates are kept under.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub workflow_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub auto_note: Option<String>,
    /// What Auto took its time to be on each row it weighed (ms), checked where it ran as it ends.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub auto_predicted: BTreeMap<String, u64>,
    pub error: Option<String>, pub seen_in_progress: bool,
    /// The label it asked for (`superci`, `superci/cpu=8/arch=arm64`): what machine, and what its runner registers as.
    #[serde(default)] pub label: String,
    /// What its machine costs per hour (estimated from published prices; AWS: the spot price at launch), and when
    /// the job started running and when its machine ended (ms). The machine is paid from launch (`at_ms`) to end.
    #[serde(default)] pub usd_per_hour: Option<f64>,
    /// Its price while its runner waits for the job, when lower (Cloudflare bills CPU only as it is used).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub waiting_usd_per_hour: Option<f64>,
    #[serde(default)] pub started_ms: Option<u64>,
    #[serde(default)] pub ended_ms: Option<u64>,
    /// When its machine was last asked for (ms), and how many times it has been placed again because one never began it.
    #[serde(default)] pub launched_ms: Option<u64>,
    #[serde(default)] pub retries: u32,
    /// Its machine's CPUs (what GitHub's runner of that size would have cost is compared by it).
    #[serde(default)] pub cpu: Option<u32>,
    /// Where it comes from: "gitlab", "gitea", or GitHub (empty). A GitLab job's project (`repo` is its path) and tags.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub project_id: Option<u64>,
    /// Which GitLab connection it came through (see `GitLab::id`); nothing: the first.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub gitlab: String,
    /// Which Gitea connection (see `gitea::Gitea::id`), which time it was queued again there under the same id (its record
    /// is of that time), and its run's page there.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub gitea: String,
    #[serde(default, skip_serializing_if = "no_time")] pub gitea_again: u32,
    /// The job its runner was given by Gitea instead of it (its machine, and what this record says of it, are that one's).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub gitea_ran: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub web: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub tags: Vec<String>,
    /// Its name and its workflow's (GitLab: its stage), for people to tell jobs apart.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub workflow: String,
    /// Added to its runner's name when its first runner went on to run another job (a new one cannot take its name).
    #[serde(default, skip_serializing_if = "String::is_empty")] pub runner_suffix: String,
    /// The AWS region its machine is in (one of the connection's regions), its zone there, and its disk (GB).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub disk_gb: Option<u32>,
    /// Its disk's speed, when above what AWS includes (MiB a second, IOPS): counted in its price.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub disk_mibs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub disk_iops: Option<u32>,
    /// The layer store was set up on its machine (see `layers::plan`): on a disk of its own (`cache::STORE_DISK`, in its
    /// price), or, for a job whose files are in memory or on its machine's own disk, there with them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub layers: bool,
    /// What it had from the cache's Docker images and what it pulled, as its machine said after it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub images: Option<crate::layers::Images>,
    /// Its machine keeps the Docker images its job pulled after the job, and goes off by itself once it has (see
    /// `aws::with_keep`): not ended when the job ends, only if it is still there `KEEPING_MS` later.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub keeps: bool,
    /// How its start went, to see where a slow one lost its time. When GitHub made the job (ms; `at_ms` is when this
    /// control plane heard of it), or let it go, once it had held it back (see `waits_since`). Every request to AWS for its machine, in order (see `Ask`; the last two dozen). The
    /// link its machine says its own part with (`hello`); what it said is kept apart from this record (see
    /// `MachineStart`) and given with it in the status, as `machine`.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub queued_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub asks: Vec<Ask>,
    /// Machine types it could have had and was not asked for on spot: priced over an on-demand machine (see
    /// `aws::Told::priced_out`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub priced_out: Vec<String>,
    /// How many times its start stopped with spot pools still to ask and went on with them a moment later (see
    /// `MORE_SPOT`); back to none once it has a machine.
    #[serde(default, skip_serializing_if = "is_zero")] pub spot_rounds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub hello: Option<String>,
    /// A job of a run from a computer (provider "local"): the token in its runner's address, `/runner/<token>`,
    /// where the runner takes its job from this control plane in place of GitHub (see `runner_service`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub local: Option<String>,
    /// The person or the run key that started it (its name), when one did (see `people::Asker::starts_as`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub by: Option<String>,
    /// What it writes most is in memory, or on its machine's own disk (its label asked: `-ramdisk`, `-localdisk`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub ramdisk: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub local_disk: bool,
    /// Its machine has no public address (a private subnet of the account's own: none is billed).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub private: bool,
    /// What its machine cost, settled once it ended: at the prices the cloud billed for its time ("prices"), or as the
    /// cloud measured it ("measured"). Until then, `usd_per_hour` over its time is the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub cost_from: Option<String>,
    /// What its AWS machine sent (GB, CloudWatch's count, read a little after it ended; -1: AWS would not say); its
    /// cost is in `cost_usd`.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub sent_gb: Option<f64>,
    /// Of that, what it put into this control plane's own bucket in its region (GB; see `OWN_SENT`): not in its cost.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub sent_own_gb: Option<f64>,
    /// Which attempt of its run it is in, as GitHub counts them (a run, or a job of it, run again is the next).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub attempt: Option<u32>,
    /// Nothing here could run it: a runner was started that failed it at once on GitHub, saying why (`fail_fast`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub failed_fast: bool,
    /// The runner that fails it, as GitHub knows it: taken back when its job is cancelled first (see `fail_taken_back`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub failing: Option<u64>,
    /// That runner's name, where it was started for another job, whose own took this one (see `failed_by_runner`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub failing_name: Option<String>,
    /// Its job ended on another job's runner while its own machine had not begun anything: the machine is kept a
    /// while for that other job (still queued, its runner taken), and no new one is started for this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub over: bool,
    /// The job its machine is for now, when its own job went to another job's runner: that other job, still queued
    /// with its runner taken. If this machine never comes up, a new one is started while that job still waits.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub for_job: Option<u64>,
    /// When its job was cancelled at GitHub before any runner took it, its machine kept a moment for the next one
    /// (see `IDLE_KEPT_MS`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub idle_since: Option<u64>,
    /// Its own job began on a runner (its own or another job's), or ended: GitHub no longer has it queued.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub began: bool,
    /// Why it failed, while a failing runner (see `fail_fast`) is still to be started for it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub fail_pending: Option<String>,
    /// GitHub kept its job queued while its runner was up and waiting for it (as when GitHub's Actions are degraded):
    /// its machine was ended, and no other is started for it before this time (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub held_until_ms: Option<u64>,
    /// GitHub held its job back from every runner once its machine had come up (see `github::held`: an environment's
    /// required reviewers or wait timer, say): the machine was ended, and none is started for it until GitHub queues
    /// the job.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub held_by_github: bool,
    /// It waits with no machine because its organization's default runner group leaves its repository out (GitHub
    /// would give it to none of the runners): GitHub's page to change that.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub runner_group: Option<String>,
    /// The GitHub App its event came through (one per organization); none: the first.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub app_id: Option<u64>,
    /// Its AWS machine is an on-demand one (the place `AWS_ON_DEMAND`): as its label asks, or as the order has it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub on_demand: bool,
    /// Not on a spot machine this time, if another place in the order can run it: run again after AWS took its spot
    /// machine back, or a try that ran out of time with every region refusing a spot machine.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub no_spot: bool,
    /// From a public repository (GitHub's own machines count none of its minutes).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub public: bool,
    /// Run again after AWS took its spot machine back (GitHub's new attempt of the job, or GitLab's retry).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub after_reclaim: bool,
    /// Refused spot at the account's limit while machines SuperCI had just ended still counted there (AWS counts a
    /// machine until it has ended it, a minute or two after its job).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub spot_ending: bool,
    /// Since when it waits for spot at the account's spot limit, while SuperCI's own machines that just ended still
    /// count toward it (`SPOT_LIMIT_WAIT_MS` at most, then the next place in the order).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub spot_limit_wait: Option<u64>,
    /// Since when it waits for spot because AWS refused its spot requests for their rate (`RequestLimitExceeded`)
    /// after a launch's own waits (`SPOT_THROTTLE_WAIT_MS` at most, then the next place in the order).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub spot_throttle_wait: Option<u64>,
    /// How long it waited for that before its machine was asked for (its start says the wait apart from AWS's part).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub spot_waited_ms: Option<u64>,
    /// What machines it had before this one cost (each one that never took it, stopped for a new one: `again`).
    #[serde(default, skip_serializing_if = "is_zero_f64")] pub earlier_usd: f64,
    /// Those machines, in order: what became of each (see `unplace`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub earlier: Vec<Earlier>,
    /// Kept off spot machines, and the account's on-demand limit did not let its machine start: asked on a spot
    /// machine again, whatever kept it off them (and kept there: it waits for one rather than for that limit).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub spot_again: bool,
    /// The queue it went to (see `Queue`); empty for a job from before queues, which went to `standard`.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub queue: String,
    /// The places where starting its machine failed: its next try starts with the others (cleared once one starts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub failed_at: Vec<String>,
    /// What each region said when it had no spot machine for it, and the job went down the order (or waits).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub spot_refused: Option<String>,
    /// What its spot machine says its notice with (see `aws::runner_user_data_for`), and whether AWS took it back.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub notice: Option<String>,
    /// What its runner asks with whether the job GitHub gave it may use its queue (a queue that does not take every
    /// run, see `Plane::runner_check`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub check: Option<String>,
    /// Why its queue does not take it (its runner fails it at GitHub before any step, see `ControlPlane::start`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub refused: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub interrupted: bool,
    /// The job its machine took, when that is not its own: GitHub gives a waiting job to any idle runner with its
    /// label, so jobs queued together run on each other's machines. A list of jobs names the machine's row by it
    /// (what failed on that machine is that job, as GitHub shows it).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub ran: Option<u64>,
    /// The record of the job whose machine ran this one (that record lists it, by `ran`): this record, whose own
    /// machine ran nothing of its own, is not listed beside it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub ran_by: Option<u64>,
    /// How the job itself ended, as GitHub said when it was over (`success`, `failure`, `cancelled`, …): whether its
    /// own steps passed. Apart from `state`, which is whether a machine ran it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub conclusion: Option<String>,
    /// The runner that ran it, by its name, when that was another SuperCI's (see `beside`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub elsewhere: Option<String>,
    /// The job its interrupted machine was running, to be run again once its run has finished.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub rerun: Option<Rerun>,
    /// How often the record was written: one more at each write (see `ControlPlane::keep`). A copy whose count is
    /// not the kept record's was read before another request wrote it.
    #[serde(default, skip_serializing_if = "unwritten")] pub rev: std::cell::Cell<u64>,
    /// GitHub's id of its repository, the branch it runs for, and the repository's default branch: what the cache
    /// lets the tools on its machine that have no GitHub token of their own (Turbo, Nx, Bazel) read and write.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub repo_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub default_branch: Option<String>,
    /// What of its cost its day's totals (`Day`) hold: none until it is over, then its cost as counted, so a cost
    /// settled later adds only the difference. Written with the job itself, so it is counted once.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub counted_usd: Option<f64>,
    /// Whether they were counted with its minutes by place (`Day::minutes`): not one counted before those were kept.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub counted_minutes: bool,
}

fn unwritten(rev: &std::cell::Cell<u64>) -> bool { rev.get() == 0 }

/// Where it is noted that this control plane's role could not ask many spot pools in one request (see `aws::fleet`):
/// for ten minutes they are asked one by one without trying.
const NO_FLEET_KEY: &str = "no-fleet";

/// Where a launch template made for one request is noted until it is removed (`aws:template:<region>:<name>`): one
/// still noted later was not, and a sweep removes it.
fn template_key(account: &str, region: &str, name: &str) -> String { format!("{}template:{region}:{name}", aws_notes(account)) }

/// One request to AWS for a job's machine: when (ms after the control plane heard of the job), for which machine type
/// in which zone, spot or on-demand, what AWS said ("started", or its word for no), and how long the answer took (ms).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Ask { pub at: u64, pub kind: String, #[serde(default, skip_serializing_if = "String::is_empty")] pub zone: String, pub spot: bool, pub said: String, pub ms: u64,
    /// How many pools the request asked at once, when more than the one it names (see `aws::fleet`: the type and
    /// zone are then the pool AWS chose, or none).
    #[serde(default, skip_serializing_if = "is_zero")] pub pools: u32,
    /// The pool's spot price an hour when it was asked (none known: 0), to say why a pricier one was taken.
    #[serde(default, skip_serializing_if = "is_zero_f64")] pub usd: f64 }

fn is_zero_f64(v: &f64) -> bool { *v == 0.0 }

/// A machine a job had before the one it has: from when to when (ms), and why it was taken off it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Earlier { pub from_ms: u64, pub to_ms: u64, pub why: String }

/// What a machine said of its own start (see `aws::with_hello`), by its own clock: how long after its kernel started
/// its start-up script began (seconds), when the script began, when it began reading the runner's files, when it was
/// ready to start the runner, and when the runner listened for a job (ms). Kept under `hello:<job>`, apart from the
/// job's record: a machine says so while its job's events arrive, and neither write may undo the other.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct MachineStart {
    #[serde(default)] pub boot_s: f64, #[serde(default)] pub script_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub read_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub ready_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub listening_ms: Option<u64>,
    /// How many seconds GitHub's address for its runner refused it before the runner started (see
    /// `aws::runner_hosts`): none, when it answered at once.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub github_wait_s: Option<u64>,
    /// What its runner logged while it was slow to listen for a job (more than ten seconds): each wait, with the
    /// line before and after, and its warnings and errors. As the machine sent it, cut to what a page can show.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub log: Option<String>,
}

/// Where a job is kept: GitLab's job ids have their own space.
/// A job to run again after a spot interruption: GitHub's job (the one the machine was running, which may be another
/// with the same label), and how that stands ("pending", "asked", or why not).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Rerun { pub job_id: u64, pub run_id: u64, pub repo: String, pub name: String, pub state: String, pub at_ms: u64 }

/// What an AWS machine put into this control plane's own bucket in the machine's region, noted by the machine's id
/// and the upload's until its cost is settled (`settle_sent`): AWS charges nothing for data sent within a region, and
/// CloudWatch counts it as sent all the same. Only what the bucket itself was asked about is noted (a layer for the
/// store, see `layers_uploaded`): a cache entry's size is its machine's word, so it stays counted as sent out.
const OWN_SENT: &str = "sent-own:";
/// (Longer than a machine's cost may still be settled.)
const OWN_SENT_KEPT_MS: u64 = 3 * 86_400_000;

/// How long one request may go on trying AWS's regions for a machine before the rest is left for the job's next try.
const LAUNCH_BUDGET_MS: u64 = 15_000;

/// How a try ends when one request's worth of spot pools was asked and others are left: the job waits a moment and
/// goes on with those (the ones just refused are not asked again), before it goes on down the order to an on-demand
/// machine. Three rounds at most.
const MORE_SPOT: &str = "more spot pools to ask";

/// Where it is noted that a job ended at its code host before any runner took it, while its machine was still being
/// asked for (`gone:<job>`): the start under way stops there, or ends the machine it has just been given.
fn gone_key(j: &Job) -> String { format!("gone:{}", job_key(j).trim_start_matches("job:")) }

/// Where it is noted that AWS does not offer a machine type in a zone (it said "Unsupported"): not asked again for a day.
fn unoffered_key(account: &str, region: &str, kind: &str, zone: &str) -> String { format!("{}unoffered:{region}:{kind}:{zone}", aws_notes(account)) }

fn is_zero(n: &u32) -> bool { *n == 0 }

/// For half an hour after AWS took a spot machine back, its pool (a type in a zone) is asked last; and once two
/// different pools of a region took one back within a quarter of an hour, the region is passed over for the next
/// (see `spot_out`).
const SPOT_PAUSE: (usize, u64, u64) = (2, 15 * 60_000, 30 * 60_000);

/// Where spot machines are passed over now, for those AWS took back lately (see `ControlPlane::spot_out`): a region of
/// an account (by its word), each pool (its account, region, type and zone), or everywhere. By account: a zone's name
/// (`us-east-2a`) is another zone in another account, and one account short of machines says nothing of another's.
#[derive(Default)]
struct SpotOut { everywhere: bool, regions: Vec<(String, String)>, pools: Vec<(String, String, String, String)> }

impl SpotOut {
    /// As the status says it.
    fn said(&self) -> serde_json::Value {
        serde_json::json!({ "everywhere": self.everywhere, "regions": self.regions.iter().map(|(account, region)| serde_json::json!({ "account": account, "region": region })).collect::<Vec<_>>(),
            "pools": self.pools.iter().map(|(account, region, kind, zone)| serde_json::json!({ "account": account, "region": region, "type": kind, "zone": zone })).collect::<Vec<_>>() })
    }

    /// Whether an account's region is passed over.
    fn region_out(&self, account: &str, region: &str) -> bool { self.regions.iter().any(|(a, r)| a == account && r == region) }
}

/// Where each Modal Function preempted is noted (`modal:preempted:<ms>:<job>`), and each job run again for one
/// (`modal:rerun:<ms>:<job>`): counted for the month in the status (`preempted`), kept a little longer than a month.
const PREEMPTED: &str = "modal:preempted:";
const PREEMPTED_RERUN: &str = "modal:rerun:";
const PREEMPTED_KEPT_MS: u64 = 32 * 86_400_000;

/// How much cheaper the first of a place's spot regions counts when they are ranked by what a job costs (see
/// `spot_steps`): its cache and Docker layers are there, where another region reads them from afar.
const HOME_FAVOUR: f64 = 0.15;

/// The most an answer of the control plane's may be (bytes): AWS's function URLs answer 502 for one over six MB, and
/// an AWS control plane hands its answers to Lambda in base64 (a third more), with their headers.
const ANSWER_MAX: usize = 4_200_000;

/// Where the last `want` bytes of a log begin: at a line's start, when the cut falls inside one.
fn tail_from(log: &[u8], want: usize) -> usize {
    let from = log.len().saturating_sub(want);
    if from == 0 { 0 } else { log[from..].iter().position(|b| *b == b'\n').map(|n| from + n + 1).unwrap_or(from) }
}

/// How long a job is held with no machine once GitHub kept it from a runner that was up and waiting for it.
const HELD_MS: u64 = 10 * 60_000;

/// Where a job to be run again off spot machines is noted until it arrives: by its repository, run and name (GitHub gives the
/// new attempt's job a new id).
fn rerun_key(repo: &str, run_id: u64, name: &str) -> String { format!("rerun:{repo}:{run_id}:{name}") }

/// How a failing runner's name ends (see `fail_fast`); a job's own runner's never does.
const FAILING: &str = "-x";
fn failing_runner(name: &str) -> bool { name.ends_with(FAILING) }

/// Where the time of a GitLab connection's last event is kept.
fn last_event_key(connection: &str) -> String { if connection.is_empty() { "gitlab:last_event".into() } else { format!("gitlab:last_event:{connection}") } }

/// An image address as the dashboard may set it: https, and nothing a shell would read as more than a word.
/// Where Cloudflare's containers can start (Durable Object location hints), or where Cloudflare chooses ("auto").
pub const CLOUDFLARE_LOCATIONS: [(&str, &str); 10] = [("auto", "Automatic: Cloudflare chooses"), ("enam", "Eastern North America"), ("wnam", "Western North America"), ("sam", "South America"),
    ("weur", "Western Europe"), ("eeur", "Eastern Europe"), ("apac", "Asia-Pacific"), ("oc", "Oceania"), ("afr", "Africa"), ("me", "Middle East")];

pub fn image_address(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    (s.starts_with("https://") && s.len() <= 300 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b":/._-".contains(&b))).then(|| s.to_string())
}

impl Job {
    /// Whether it is a GitLab job (else GitHub's, or a run from a computer's).
    pub fn on_gitlab(&self) -> bool { self.provider == "gitlab" }
    /// Whether it is a Gitea job.
    pub fn on_gitea(&self) -> bool { self.provider == "gitea" }
    /// Whether its repository is public, where GitHub's sizes go by that on computers of your own (a GitHub job; GitLab's and
    /// a run from a computer have none).
    pub(crate) fn sized_public(&self) -> Option<bool> { self.provider.is_empty().then_some(self.public) }
    /// When its wait for a machine began (ms).
    pub fn waits_since(&self) -> u64 { waits_since(self.at_ms, self.queued_ms, self.started_ms) }
    /// Whether it went past computers of your own that lack something for it for good (an Xcode, its architecture, enough for
    /// its size): that stays said of it, wherever it runs.
    fn past_computers(&self) -> bool { self.no_xcode.is_some() || self.no_arch.is_some() }
}

/// When a job's wait for a machine began (ms), one rule for every figure: when this control plane heard of it, which is
/// as GitHub queued it. Not when GitHub made it (`queued_ms`): one held back by a `concurrency` group or an approval was
/// made long before anything could run it. One held back after it was heard of waits from when GitHub let it go
/// (`queued_ms` is then the later); one heard of only once it had begun, from when GitHub made it.
pub fn waits_since(heard: u64, queued: Option<u64>, started: Option<u64>) -> u64 {
    let queued = queued.unwrap_or(heard);
    if started.is_some_and(|s| s < heard) { queued } else { queued.max(heard) }
}

/// Whether a job was queued once alone (see `Job::gitea_again`).
fn no_time(n: &u32) -> bool { *n == 0 }

pub fn job_key(j: &Job) -> String { if j.on_gitea() { format!("job:gt{}", gitea_jobs::record(&j.gitea, j.job_id, j.gitea_again)) } else if j.on_gitlab() { format!("job:gl{}", gitlab::local(&j.gitlab, j.job_id)) } else { format!("job:{}", j.job_id) } }

/// How long a job's record is kept once it is over (the dashboard's history; spend and usage are kept by the day).
pub const JOB_KEPT_MS: u64 = 90 * 86_400_000;

/// The lines of one job given at most in one answer of a run's status (their records' size): what is left comes at
/// the next ask.
const RUN_LINES_BYTES: usize = 1_500_000;
/// How long a job stays among the live ones once nothing more is done for it (machines counted against an account's
/// limits a little longer than they run).
const LIVE_AFTER_MS: u64 = 30 * 60_000;
/// How long a runner's name is kept with its job: past the longest job.
const RUNNER_KEPT_MS: u64 = MAX_JOB_MINUTES as u64 * 60_000 + 86_400_000;
/// Where it is said that the jobs' indexes are complete.
const INDEXED: &str = "indexed";
/// The newest jobs, by when each was made and its id, the newest last, in one record: read whole, where the newest of
/// the `recent:` index would be read by listing all of it on a store that cannot read the last few of a kind (a
/// Modal Dict, a Durable Object's storage), ninety days of jobs at every status. As many as the most read at once
/// (cancelling a GitHub run looks among the newest 200).
/// How many GitHub runs' numbers a listing asks GitHub for at most, one after another (the rest on the next listing;
/// each kept once known).
const RUN_NUMBERS_ASKED: usize = 10;
/// After GitHub did not answer for a run's number (or its App's token), none asked for this long: a listing while
/// GitHub is down costs it nothing more (`runnum-wait`, the time asking may start again).
const RUN_NUMBERS_WAIT_MS: u64 = 60_000;
/// The most repositories whose workflow files `GET /workflows` lists (the newest jobs' first), and how long each
/// one's list is kept before GitHub is asked again.
const WORKFLOW_REPOS: usize = 10;
const WORKFLOWS_KEPT_MS: u64 = 3_600_000;
const NEWEST: &str = "newest";
const NEWEST_KEPT: usize = 200;
/// Set once the runs of jobs counted before runs were are counted (`recount_runs`).
const RUNS_COUNTED: &str = "runs-counted";
/// Set once this month's days have the minutes by place of the jobs counted before those were kept (`minutes_by_place`).
const MINUTES_COUNTED: &str = "minutes-counted";
/// How long one sweep goes on from day to day for that (each day is a listing or two of its jobs).
const MINUTES_FOR_MS: u64 = 5_000;
/// How long a day's totals are kept.
const DAY_KEPT_MS: u64 = 400 * 86_400_000;

/// Whether a job is over: no machine of its may still be coming or running, and it waits for nothing.
pub fn over(j: &Job) -> bool { !["waiting", "launching", "launched", "running", "orphan", "pending"].contains(&j.state.as_str()) }

/// Over what a job's record is written (see `ControlPlane::write_job`).
enum Over<'a> {
    /// Whatever another request wrote since the copy was read: the two together.
    Any,
    /// The record as the copy was read, and no other.
    AsRead,
    /// A record that still holds this machine (or still none).
    Machine(Option<&'a str>),
}

/// Whether GitHub still has a job of its own queued as far as it told: not begun on any runner, nor ended, failed here
/// or to be run again, and no older than GitHub keeps one queued.
fn queued_still(j: &Job, now: u64) -> bool {
    !(j.began || j.over || j.failed_fast) && j.fail_pending.is_none() && j.rerun.is_none() && now.saturating_sub(j.at_ms) < 86_400_000
}

/// Whether the sweep still has something to do for a job: one not over; one to be run again, or whose failure is
/// still to be said; an AWS machine whose sent data is still to be added to its cost; a job of GitHub's that ended
/// before any runner took it (its machine may still be coming); or one that ended a moment ago.
pub fn needs_care(j: &Job, now: u64) -> bool {
    if j.there { return false }
    let ended = j.ended_ms.unwrap_or(j.at_ms);
    !over(j) || j.rerun.as_ref().is_some_and(|r| r.state == "pending") || j.fail_pending.is_some()
        || (j.region.is_some() && j.cost_from.is_some() && j.sent_gb.is_none() && now < ended + 2 * 86_400_000)
        || (!(j.began || j.over || j.failed_fast) && now.saturating_sub(j.at_ms) < 86_400_000)
        || before(now, ended + LIVE_AFTER_MS)
}

/// A day's totals (UTC), from the jobs queued in it: what each place's machines cost (see `place_of`) and how many
/// minutes they ran (each job rounded up), and its hours.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Day {
    #[serde(default)] pub spend: std::collections::BTreeMap<String, f64>, #[serde(default)] pub hours: Vec<Hour>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")] pub minutes: std::collections::BTreeMap<String, u64>,
    /// How far the minutes of the jobs counted before `minutes` was kept are in it (see `minutes_by_place`): the place
    /// in the `recent:` index of the last one looked at (the newest are looked at first), `ALL_IN` once each of the
    /// day's was.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub minutes_to: Option<String>,
}
/// See `Day::minutes_to`.
const ALL_IN: &str = "all";

/// An hour of a day's jobs: how many were queued, ran and did not run; their machines' time and their minutes, each
/// job rounded up (as GitHub bills); what they cost and what the code host's runners would have (by its own rule:
/// GitLab counts seconds); how long they waited.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Hour {
    /// Runs: each counted once, in the hour of its first job counted.
    #[serde(default)] pub runs: u64,
    #[serde(default)] pub jobs: u64, #[serde(default)] pub ran: u64, #[serde(default)] pub not_ran: u64, #[serde(default)] pub ms: u64,
    #[serde(default)] pub billed: u64, #[serde(default)] pub usd: f64, #[serde(default)] pub host_usd: f64,
    /// Waits as an older control plane reads them. With no `wait_steps`, each job's wait, one number a job, as an
    /// older control plane keeps it: kept as `wait_steps` once added (`add`) or settled (`settle`). With `wait_steps`,
    /// the fastest, median and slowest of them (`list_for_older`), so that a control plane put back reads the hour's
    /// waits as this one does; this one reads them from `wait_steps` alone. (A day's record that kept every wait grew
    /// with every job, and each change of a job's cost rewrites it whole: past 100 KB, a busy day's rewrites took more
    /// than DynamoDB writes to one item a second, and the record would stop being written at DynamoDB's 400 KB.)
    #[serde(default)] pub waits: Vec<u64>,
    /// How many jobs waited about so long, by step (see `wait_step`): a few hundred bytes an hour, however many jobs.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")] pub wait_steps: std::collections::BTreeMap<u16, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub wait_fastest_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub wait_slowest_ms: Option<u64>,
}

/// How finely an hour keeps its jobs' waits: in steps of 10% from 1 ms, so a step's middle is within 5% of any wait
/// in it (and half a millisecond, as it is rounded to one).
const WAIT_STEP: f64 = 1.1;

/// The step a wait is in (see `WAIT_STEP`): 0 for none at all.
pub fn wait_step(ms: u64) -> u16 {
    if ms == 0 { return 0 }
    ((ms as f64).ln() / WAIT_STEP.ln()).floor() as u16 + 1
}

/// A step's middle (see `wait_step`).
fn wait_of_step(step: u16) -> u64 {
    if step == 0 { return 0 }
    WAIT_STEP.powf(step as f64 - 0.5).round() as u64
}

impl Hour {
    pub fn add(&mut self, o: &Hour) {
        (self.runs, self.jobs, self.ran, self.not_ran, self.ms, self.billed) = (self.runs + o.runs, self.jobs + o.jobs, self.ran + o.ran, self.not_ran + o.not_ran, self.ms + o.ms, self.billed + o.billed);
        (self.usd, self.host_usd) = (self.usd + o.usd, self.host_usd + o.host_usd);
        self.settle();
        for (step, n) in &o.wait_steps { *self.wait_steps.entry(*step).or_insert(0) += n }
        self.wait_fastest_ms = [self.wait_fastest_ms, o.wait_fastest_ms].into_iter().flatten().min();
        self.wait_slowest_ms = [self.wait_slowest_ms, o.wait_slowest_ms].into_iter().flatten().max();
        if o.wait_steps.is_empty() { for w in &o.waits { self.wait(*w) } }
    }

    /// Counts one job's wait for a machine.
    pub fn wait(&mut self, ms: u64) {
        *self.wait_steps.entry(wait_step(ms)).or_insert(0) += 1;
        self.wait_fastest_ms = Some(self.wait_fastest_ms.map_or(ms, |f| f.min(ms)));
        self.wait_slowest_ms = Some(self.wait_slowest_ms.map_or(ms, |s| s.max(ms)));
    }

    /// Keeps the waits an older control plane listed (`waits`) as steps; with steps already, `waits` is what
    /// `list_for_older` listed from them, and is let go.
    pub fn settle(&mut self) {
        let listed = std::mem::take(&mut self.waits);
        if self.wait_steps.is_empty() { for w in listed { self.wait(w) } }
    }

    /// Lists the waits as an older control plane reads them (`waits`): one job's or two jobs' exactly, and the fastest,
    /// median and slowest of more, so that its median, fastest and slowest are this one's.
    pub fn list_for_older(&mut self) {
        self.settle();
        let n: u64 = self.wait_steps.values().sum();
        let (Some(fastest), Some(slowest)) = (self.wait_fastest_ms, self.wait_slowest_ms) else { return };
        // (A fastest and slowest kept means a job's wait was: at least one.)
        self.waits = match n {
            ..=1 => vec![fastest],
            2 => vec![fastest, slowest],
            _ => vec![fastest, self.wait_median_ms().unwrap_or(fastest), slowest],
        };
    }

    /// The median wait: its step's middle, within the fastest and slowest (so a single job's is exact), or none
    /// when no job ran.
    pub fn wait_median_ms(&self) -> Option<u64> {
        let mut h = self.clone();
        h.settle();
        let n: u64 = h.wait_steps.values().sum();
        let mut seen = 0;
        let step = h.wait_steps.iter().find(|(_, c)| { seen += **c; seen > n / 2 }).map(|(s, _)| *s)?;
        // (A step found means a job's wait was, so its fastest and slowest are kept.)
        Some(wait_of_step(step).clamp(h.wait_fastest_ms.unwrap_or(0), h.wait_slowest_ms.unwrap_or(u64::MAX)))
    }
}

/// Where a day's totals are kept: by the day's number since the epoch, so they sort by time.
/// What of a job's count its day's or queue's totals do not hold yet (see `Plane::count`): the day's part (`hour`)
/// until it is written, then the queue's (`queue_usd`) until it is.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
struct Uncounted {
    at_ms: u64,
    #[serde(default)] place: String,
    #[serde(default)] queue: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] hour: Option<Hour>,
    #[serde(default)] queue_usd: f64,
    /// Whether its minutes go to the day's by place (`Day::minutes`): not one kept before those were (see
    /// `minutes_by_place`, which adds its job's).
    #[serde(default)] by_place: bool,
}

pub fn day_key(day: u64) -> String { format!("day:{day:06}") }

/// Where a day's spend by queue is kept: a record of its own beside the day's (`day_key`), which an older control plane
/// put back for a while rewrites without it.
pub fn queue_day_key(day: u64) -> String { format!("qday:{day:06}") }

/// What machines cost this month and today, by place, from each day's spend by place (days before this month left out);
/// their minutes likewise.
fn month_and_day(now: u64, by_day: ByDay) -> (HashMap<String, f64>, HashMap<String, f64>) {
    let (month_day, today) = (month_start_ms(now) / 86_400_000, now / 86_400_000);
    let (mut month, mut day) = (HashMap::new(), HashMap::new());
    by_day.into_iter().filter(|(d, _)| *d >= month_day).flat_map(|(d, by)| by.into_iter().map(move |(place, usd)| (d, place, usd))).for_each(|(d, place, usd)| {
        *month.entry(place.clone()).or_insert(0.0) += usd;
        if d == today { *day.entry(place).or_insert(0.0) += usd }
    });
    (month, day)
}

/// What one job adds to its hour (the hour it was queued in, counted from the epoch), as it stands at `now`.
pub fn hour_of(j: &Job, host_price: f64, now: u64) -> (u64, Hour) {
    let mut h = Hour { jobs: 1, usd: job_usd(j, now), ..Default::default() };
    if ["failed", "orphan", "swept"].contains(&j.state.as_str()) && j.started_ms.is_none() { h.not_ran = 1 }
    if let Some(start) = j.started_ms {
        let took = j.ended_ms.unwrap_or(if active(j) { now } else { start }).saturating_sub(start);
        let minutes = took.div_ceil(60_000).max(1);
        // (What the code host's runners would have charged, by its own rule: GitHub's whole minutes, GitLab's seconds.)
        let host = crate::catalog::named(if j.on_gitlab() { "gitlab" } else { "github" }).billing(crate::catalog::Meter::Unit, &crate::catalog::Ctx::default(), start);
        // (A Gitea bills no minutes: it has no runners of its own that charge.)
        let minutes = if j.on_gitea() { 0 } else { minutes };
        (h.ran, h.ms, h.billed, h.host_usd) = (1, took, minutes, host.billable_ms(took.max(1)) as f64 / 60_000.0 * host_price);
        // (One on GitHub's own machine, where a route sent it: GitHub charged what it cost. Nothing was saved there.)
        if j.there && j.cloud == "github" { h.host_usd = h.usd }
        h.wait(start.saturating_sub(j.waits_since()));
    }
    (j.at_ms / 3_600_000, h)
}

/// A provider's price for a meter at a time, in dollars for each `per` (`providers/<word>/provider.json`).
fn rate(word: &str, meter: Meter, c: &Ctx, per: Per, at_ms: u64) -> f64 { crate::catalog::usd_per(word, meter, c, per, at_ms) }
/// The same, for whatever is asked.
fn rate_all(word: &str, meter: Meter, per: Per, at_ms: u64) -> f64 { rate(word, meter, &Ctx::default(), per, at_ms) }

/// Published prices, per hour, for the machines other clouds started before jobs were sized (jobs recorded without a
/// price): a Cloudflare container of 2 vCPU, 8 GiB, 16 GB (CPU counted as fully busy, so an upper bound) and a Modal
/// sandbox of 2 CPU cores and 8 GiB (sandbox rates).
pub fn unsized_usd_per_hour(cloud: &str, at_ms: u64) -> Option<f64> {
    match cloud {
        "cloudflare" => Some(cloudflare_usd_per_hour(Size { cpu: 2, ram_gb: 8, disk_gb: 16, gpu: None }, at_ms)),
        "modal" => Some(modal_usd_per_hour(4, 8, at_ms)),
        _ => None,
    }
}

/// A Cloudflare container of this size, per hour, at most: memory and disk are billed as provisioned, CPU only while
/// used (counted here as always busy).
pub fn cloudflare_usd_per_hour(size: Size, at_ms: u64) -> f64 { size.cpu as f64 * cloudflare_cpu_usd_per_hour(at_ms) + cloudflare_waiting_usd_per_hour(size, at_ms) }
/// A Cloudflare vCPU, busy, per hour.
pub fn cloudflare_cpu_usd_per_hour(at_ms: u64) -> f64 { rate_all("cloudflare", Meter::Cpu, Per::Hour, at_ms) }
/// What Cloudflare bills for a container's measured usage (its usage analytics: CPU seconds used, memory and disk
/// byte-seconds provisioned, bytes sent), at list prices: the same numbers Cloudflare's own usage page shows.
pub fn cloudflare_measured_usd(cpu_secs: f64, memory_byte_secs: f64, disk_byte_secs: f64, tx_bytes: f64, at_ms: u64) -> f64 {
    let r = |meter, per| rate_all("cloudflare", meter, per, at_ms);
    cpu_secs * r(Meter::Cpu, Per::Second) + memory_byte_secs / 1_073_741_824.0 * r(Meter::MemoryGib, Per::Second) + disk_byte_secs / 1e9 * r(Meter::DiskGb, Per::Second) + tx_bytes / 1e9 * r(Meter::DataSentGb, Per::Each)
}

/// What Workers Paid includes each month: CPU seconds, memory and disk byte-seconds, bytes sent.
fn cloudflare_included(at_ms: u64) -> [f64; 4] {
    // (Each amount in seconds of its meter, or as it is for one counted once.)
    let r = |meter| crate::catalog::named("cloudflare").included(meter, at_ms).map_or(0.0, |(per, n)| crate::catalog::usd(n) * per.ms().map_or(1.0, |ms| ms as f64 / 1000.0));
    [r(Meter::Cpu), r(Meter::MemoryGib) * 1_073_741_824.0, r(Meter::DiskGb) * 1e9, r(Meter::DataSentGb) * 1e9]
}

/// What Cloudflare bills for a month of an account's containers, after the usage Workers Paid includes each month
/// (25 GiB-hours of memory, 375 vCPU-minutes, 200 GB-hours of disk, 1 TB sent from North America and Europe).
pub fn cloudflare_billed_usd(cpu_secs: f64, memory_byte_secs: f64, disk_byte_secs: f64, tx_bytes: f64, at_ms: u64) -> f64 {
    let over = |used: f64, included: f64| (used - included).max(0.0);
    let [cpu, memory, disk, sent] = cloudflare_included(at_ms);
    cloudflare_measured_usd(over(cpu_secs, cpu), over(memory_byte_secs, memory), over(disk_byte_secs, disk), over(tx_bytes, sent), at_ms)
}

/// What Workers Paid includes each month, at list prices: the free usage of a Cloudflare account (see
/// `cloudflare_billed_usd`), when no bill of it was read.
pub fn cloudflare_included_usd(at_ms: u64) -> f64 { let [cpu, memory, disk, _] = cloudflare_included(at_ms); cloudflare_measured_usd(cpu, memory, disk, 0.0, at_ms) }

/// Modal's monthly credits on its Starter plan: a Modal workspace's free usage when no bill of it was read.
pub fn modal_credits_usd(at_ms: u64) -> f64 {
    crate::catalog::named("modal").free(&Ctx::default(), at_ms).credit_usd()
}

/// Whether a cloud account's free usage this month is used: anything billed, when its bill was read this month
/// (`billed`); else SuperCI's own spend there (`spent`) against what the cloud gives. AWS gives nothing for this.
pub fn free_used(provider: &str, billed: Option<f64>, spent: f64, at_ms: u64) -> bool {
    match (billed, provider) {
        (Some(billed), _) => billed > 0.0,
        (None, "cloudflare") => spent >= cloudflare_included_usd(at_ms),
        (None, "modal") => spent >= modal_credits_usd(at_ms),
        (None, _) => true,
    }
}

/// A Cloudflare container's price while its runner waits: memory and disk (CPU is billed as used, and it idles).
pub fn cloudflare_waiting_usd_per_hour(size: Size, at_ms: u64) -> f64 {
    size.ram_gb as f64 * rate_all("cloudflare", Meter::MemoryGib, Per::Hour, at_ms) + size.disk_gb as f64 * rate_all("cloudflare", Meter::DiskGb, Per::Hour, at_ms)
}

/// Cloudflare runs this many jobs at once unless the dashboard says otherwise (its containers have no cap of their own,
/// so this one is SuperCI's).
pub const CLOUDFLARE_JOBS_AT_ONCE: u32 = 20;
/// Whose turn it is to be placed where a limit on jobs at once applies (see `ControlPlane::turn`): how often it is
/// looked at, and how many times.
const TURN: &str = "placing:turn";
const TURN_LOOK_MS: u64 = 100;
const TURN_TRIES: u32 = 100;
/// How soon a waiting job is looked at once another left (see `ControlPlane::next_in`).
const NEXT_IN_MS: u64 = 2_000;

/// A Modal sandbox of `cpu` CPUs (as a job sees them: so many of Modal's cores, see `modal_cores`) and `ram_gb`, per
/// hour, at Modal's sandbox rates (held to its size, it is billed exactly that).
pub fn modal_usd_per_hour(cpu: u32, ram_gb: u32, at_ms: u64) -> f64 {
    modal_product_usd_per_hour("sandbox", cpu, ram_gb, at_ms)
}
/// The same as a Modal Function (preemptible), per hour, at Modal's Function rates (a third of a sandbox's).
pub fn modal_function_usd_per_hour(cpu: u32, ram_gb: u32, at_ms: u64) -> f64 {
    modal_product_usd_per_hour("functions", cpu, ram_gb, at_ms)
}
/// A Modal sandbox's or Function's CPUs (its cores) and memory, per hour.
fn modal_product_usd_per_hour(product: &str, cpu: u32, ram_gb: u32, at_ms: u64) -> f64 {
    let c = Ctx::product(product);
    modal_cores(product, cpu, at_ms) * rate("modal", Meter::Core, &c, Per::Hour, at_ms) + ram_gb as f64 * rate("modal", Meter::MemoryGib, &c, Per::Hour, at_ms)
}

/// The cores Modal is asked for so that a job sees `cpu` CPUs, from what its provider file says a core is (measured:
/// one CPU a core; Modal bills one as two vCPUs).
pub fn modal_cores(product: &str, cpu: u32, at_ms: u64) -> f64 {
    crate::catalog::named("modal").units_for(Meter::Core, cpu, &Ctx::product(product), at_ms)
}

/// A Modal GPU's price per hour (none, or one Modal does not have: nothing).
pub fn modal_gpu_usd_per_hour(gpu: Option<&str>, at_ms: u64) -> f64 { gpu.map_or(0.0, |g| rate("modal", Meter::Gpu, &Ctx::gpu(g), Per::Hour, at_ms)) }

/// A container or sandbox as the dashboard names it: "4cpu-16gb", "2cpu-8gb-t4".
fn machine_name(size: Size) -> String { format!("{}cpu-{}gb{}", size.cpu, size.ram_gb, size.gpu.map(|g| format!("-{g}")).unwrap_or_default()) }

/// How a try ends when starting the machine failed at more than one place (followed by what each said).
const SEVERAL: &str = "no provider could start its machine: ";

/// How long a cancelled run's job has to stop before its machine is ended: its runner's grace time, and a minute more.
const CANCEL_MS: u64 = 6 * 60_000;

/// A place refusing what a job asks, as it would any job asking the same (no hiccup): no GPU machines allowed in the
/// AWS account, or a launcher refusing the request (Modal: no GPUs without a payment method).
fn refuses_alike(e: &str) -> bool { e.starts_with(NO_GPU_QUOTA) || e.contains(" launcher: 400 ") || e.starts_with("Modal refused: ") }

/// Whether a start failed because who was asked did not answer (an outage, a dropped connection, too many requests at
/// once), and not for anything about the job.
fn not_answered(e: &str) -> bool {
    let e = e.to_ascii_lowercase();
    if ["rate limit", "network connection lost", "connection refused", "connection reset", "timed out", "timeout", "serviceunavailable", "http 500", "http 502", "http 503", "http 504"].iter().any(|s| e.contains(s)) { return true }
    // ("GitHub POST /orgs/…: 502 …", "modal launcher: 503 …")
    e.match_indices(": ").any(|(i, _)| matches!(e.as_bytes().get(i + 2..i + 5), Some(b"429" | b"408")) || matches!(e.as_bytes().get(i + 2..i + 6), Some([b'5', b'0' | b'2', b'0'..=b'9', b' '])))
}
/// How long a job waits for one who does not answer before its start has failed: GitHub, an hour (it could not be told
/// of a failure either), a provider, a quarter of that.
fn patience(e: &str) -> u64 { if e.contains("GitHub ") { 3_600_000 } else { 900_000 } }

/// How a try ends when AWS has no spot machine for a job and nothing else in the order can run it (followed by what
/// each region said): the job waits, and is tried again, rather than failing.
const WAIT_FOR_SPOT: &str = "waiting: AWS has no spot machine for it now, and nothing else in the order can run it (";

/// A runner of your own computers with none of its computers with room for the job now (all busy, or the room
/// taken by another job a moment before): the job waits, as for any runner that is full.
const ROOM_TAKEN: &str = "room taken: ";
/// What a job says that waits for others of its own to end, at the account's limit.
const AT_LIMIT_WAITING: &str = "waiting: your AWS account's limit of running CPUs is in use by ";

/// How many of the jobs GitHub holds (for an environment's approval, say) a sweep asks GitHub about: it says when it lets
/// one go, so asking is for what it said and never came, and GitHub takes an App's calls only so often an hour.
const HELD_ASKED: usize = 20;

/// Noted when GitHub queues a job it held.
fn let_go_key(job_id: u64) -> String { format!("letgo:{job_id}") }

/// How many waiting jobs a sweep starts side by side (see `start_waiting`): a start is seconds of asking GitHub and a
/// cloud, and one after another, with many waiting, most of the machines allowed stood empty meanwhile. (A Cloudflare
/// Worker has six connections open at once.)
const STARTS_AT_ONCE: usize = 6;
/// A start still going after this long is not counted among those: it waits on its provider, and does nothing itself.
const TAKES_LONG_MS: u64 = 10_000;
/// How often a sweep whose starts are all begun looks whether another was asked for (see `Timer::woken`), and for how
/// long it takes that one's jobs on: the rest of what a sweep does waits for its end.
const LOOKS_AGAIN_MS: u64 = 1_000;
const LOOKS_AGAIN_FOR_MS: u64 = 120_000;

/// A waiting job's place in the line of those a sweep starts side by side.
#[derive(Default)]
struct Line {
    /// Let go once it is placed (or its try has ended), which the next one waits for: they are placed in turn, the
    /// oldest first, each knowing where those before it went.
    placed: Option<oneshot::Sender<()>>,
    /// What AWS refused it for before, it asks for again only once another that asks for just the same was answered:
    /// it is then put off, until all are done.
    puts_off: bool,
    put_off: bool,
}

/// What came of a waiting job's look: it waits on; a machine is to come for it, or something else will tell; there is
/// nothing more to do; or it is put off (see `Line`).
enum Looked { Waits, Cared, Over, PutOff }

/// A job claimed, and nothing asked for it yet: neither a runner nor a machine.
fn as_claimed(j: &Job) -> bool { j.state == "launching" && j.machine_id.is_none() && j.runner.is_none() }

/// What a job asks AWS for, for others that ask for just the same: its machine, where, and what it was refused before.
fn asked_alike(job: &Job, spec: &Spec, places: &[&str]) -> String {
    crate::io::json(&(spec, places, spec.folder.then_some(&job.repo), job.public, job.no_spot, job.spot_again, job.spot_rounds, &job.failed_at))
}

/// A cloud that is fetching the image a job's container starts from, for the first time (followed by its name): minutes
/// for a large one. The job waits for that, however long, as nothing is wrong.
pub const FETCHING: &str = "fetching its image: ";

/// A launcher's answer to a container asked for: its id.
fn started_id(v: &serde_json::Value, place: &str) -> Result<String> {
    if v["fetching"] == true { return Err(format!("{FETCHING}{}", cloud_name(place))) }
    v["id"].as_str().map(String::from).ok_or_else(|| "launcher answered without an id".to_string())
}

/// A sandbox provider whose account has as much running as it may, jobs of this control plane's among it: the job
/// waits for one to end. Noted for a moment (`full:PLACE`), so that not every job that waits asks it again.
const PLACE_FULL: &str = "full: ";
const FULL_FOR_MS: u64 = 15_000;

fn full_key(place: &str) -> String { format!("full:{place}") }

/// Where a sandbox provider's machine is kept by its runner's name: which provider's, and its id there. (Such a machine
/// stays up when its runner is over, where a container or an AWS machine goes off by itself.)
fn machine_of_key(runner: &str) -> String { format!("machine-of:{runner}") }

fn no_more(place: &str, said: &str) -> String { format!("{} runs no more at once on your plan there ({said})", cloud_name(place)) }

/// How a try ends when every place AWS was asked refused for the account's own limits of running CPUs (followed by
/// what each said): the job waits while machines of this control plane's own are using them, as it would for a place
/// that is full; with none of its own running it is tried again and then fails, saying which limits to raise.
const AT_LIMIT: &str = "at the AWS account's limits: ";
/// A job refused spot for the account's spot limit while SuperCI's own spot machines that just ended still count toward
/// it (AWS counts a machine until it has shut down): asked again every 20 seconds, for this long, before the next
/// place in the order (on-demand machines cost two to three times as much).
const SPOT_LIMIT_WAIT_MS: u64 = 120_000;
/// How long a job whose spot requests AWS refused for their rate goes on asking for spot, in longer and longer waits
/// spread by job, before the next place in the order (on-demand costs about 2.5 times spot for the whole run; AWS's
/// bucket for launches refills at 2 a second, so a burst of jobs gets through within this).
const SPOT_THROTTLE_WAIT_MS: u64 = 60_000;
const SPOT_THROTTLE_WAITING: &str = "waiting: AWS asked SuperCI to slow down its spot requests (RequestLimitExceeded); spot is asked again in a moment, the next place in the order after a minute";
const SPOT_LIMIT_WAITING: &str = "waiting: your AWS spot limit is reached while machines of SuperCI's that just ended still count toward it; spot is asked again in 20 seconds, on-demand after two minutes";

/// How a try ends for a job kept off spot machines whose on-demand machine the account's limit refused (followed by
/// what each region said): it is asked on a spot machine again (see `Job::spot_again`).
const BACK_ON_SPOT: &str = "back on spot: ";

/// As `WAIT_FOR_SPOT`, when an on-demand machine was asked for too and refused only for the account's limit.
const WAIT_FOR_SPOT_AT_LIMIT: &str = "waiting: AWS has no spot machine for it now, and your AWS account's on-demand limit does not let an on-demand one start (";

/// What a job's machine is called in AWS's console (its Name tag): the CI's name, the repository and the job, so that
/// a list of machines says whose each is. Nothing reads it: a machine is known by its `superci-plane` and
/// `superci-job` tags, and GitHub knows the runner by another name, which carries the control plane's id. So a CI
/// that is given another name later just names its next machines by it.
pub fn machine_name_in_aws(ci: &str, repo: &str, job: u64) -> String {
    let ci = name_in_names(ci);
    let repo: String = repo.rsplit('/').next().unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).take(60).collect();
    [ci.as_str(), repo.as_str(), &job.to_string()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-")
}

/// A CI's name as it stands in the names of things made for it: lowercase letters and digits, a dash for anything
/// else (Acme CI: acme-ci).
fn name_in_names(ci: &str) -> String {
    let named: String = ci.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    named.trim_matches('-').to_string()
}

/// How a runner's name begins where people read it (a job's log at GitHub says which runner took it; GitLab lists
/// its runners): the CI's name, then this control plane's id. `superci-<id>` unless the CI is named, as it was for
/// every CI before. Nothing reads a name back by how it begins (a runner is found by the whole name kept with its
/// job), so a CI given another name just names its next runners by it.
fn runner_prefix(ci: &str, plane_id: &str) -> String {
    // (Never empty: a name begins with a letter, and is SuperCI unless set.)
    format!("{}-{plane_id}", name_in_names(ci))
}

/// What a job that ran on-demand is told of spot when the account's AWS organization allows none (see `aws::refusal`).
pub const SPOT_NOT_ALLOWED: &str = "SpotNotAllowedByOrganization";

/// Where the control plane notes when its organization last refused a spot machine (see where it is read).
const SPOT_NOT_ALLOWED_KEY: &str = "spot-not-allowed";

/// How a job fails when AWS lets the account run no GPU machines (followed by the quota to raise).
const NO_GPU_QUOTA: &str = "AWS lets this account run no GPU machines yet: ask AWS for more in Service Quotas, ";

pub fn cloud_name(cloud: &str) -> &str { CLOUD_NAMES.iter().find(|(id, _)| *id == cloud).map_or(cloud, |(_, name)| *name) }

/// Each cloud a job's machine can be in, as people read it.
pub const CLOUD_NAMES: [(&str, &str); 10] = [("gaara-sandboxes", "Gaara Sandboxes"), ("aws", "AWS"), (AWS_ON_DEMAND, "AWS on-demand"), ("cloudflare", "Cloudflare"), ("modal", "Modal"), (MODAL_FUNCTIONS, "Modal Functions"), ("daytona", "Daytona"), ("e2b", "E2B"), ("freestyle", "Freestyle"), ("blaxel", "Blaxel")];

/// AWS's on-demand machines, as a place of their own in the order (`aws` there is its spot machines): when no region
/// has a spot machine for a job, the job goes to the next place in the order that can run it, which may be this one.
pub const AWS_ON_DEMAND: &str = "aws-on-demand";

/// Modal's preemptible Functions, as a place of their own in the order (`modal` there is its sandboxes): a third of a
/// sandbox's price. Never in the order by itself: put there, jobs go as the order says, and a job Modal preempted goes
/// on down it, past every Function. (A further Modal runner's: `<word>-functions`.)
pub const MODAL_FUNCTIONS: &str = "modal-functions";

/// The place in the order a job's machine counts toward (its limits and its spend).
fn place_of(j: &Job) -> &str { if j.cloud == "aws" && j.on_demand { AWS_ON_DEMAND } else { &j.cloud } }

/// A launcher in another cloud: it starts one runner per request from this control plane, which it trusts the way
/// AWS does, by this control plane's signed tokens (issuer = the control plane's URL, audience = the launcher's URL).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Launcher { pub cloud: String, pub url: String }

/// Where the control plane keeps its settings that are not secrets (where jobs run and the launchers it calls), with
/// the version each write made: written through it (`POST /settings`) as changes, each to one field (see `settings`),
/// so changes made at the same moment on different computers are all kept; read at each request in place of what its
/// cloud's own settings hold (`ROUTING`, `LAUNCHERS`, which a control plane without this record goes on reading, and
/// an older SuperCI goes on writing: see `Stored::taken`).
pub const SETTINGS: &str = "settings";

/// How much of a GitHub job's pages its log reads from the end: about a megabyte, in whole base64 groups (a page kept
/// in the store counts three bytes for each four it is written in).
const LIVE_LOG_BYTES: usize = 999_999;
/// How long a running job's log counts as read by someone after each time it is asked for (a page asks every few seconds).
const WATCHED_MS: u64 = 60_000;

/// What a job's start says before why its runner cannot be handed it (see `advance_run`).
const JOB_REFUSED: &str = "refused: ";

/// The settings record (see `SETTINGS`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Stored {
    pub version: u64,
    #[serde(default)] pub routing: Routing,
    #[serde(default)] pub launchers: Vec<Launcher>,
    /// Beside `routing` and `launchers`, which an older SuperCI writes whole: it cannot strip these.
    #[serde(flatten)] pub records: Records,
    /// Its cloud's own copy of them as taken (a fingerprint, and when: ms), the newest last. One that differs from
    /// all of these was written there by an older SuperCI, or by hand: what it changed is taken (see `copy`). One
    /// taken in the last minute is a copy an instance read before (AWS's are read every 15 seconds), not taken again.
    #[serde(default)] pub taken: Vec<(String, u64)>,
    /// The newest of those copies (`{ routing, launchers }`): a new one's fields that differ from it are taken, each
    /// over what the record has, so a field changed there by hand leaves the changes made here since be. Not known
    /// (a record from before it was kept): the copy is taken whole.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub copy: Option<serde_json::Value>,
    /// What a newer SuperCI keeps here that this one does not know (a record of a kind it has not), kept as it was
    /// through every write of this one: an update or a rollback never drops it.
    #[serde(flatten)] pub other: std::collections::BTreeMap<String, serde_json::Value>,
}

/// The settings as the changes see them (see `settings`).
#[derive(Deserialize)]
struct Document { #[serde(default)] routing: Routing, #[serde(default)] launchers: Vec<Launcher>, #[serde(flatten)] records: Records }

/// Accounts and runners beyond those every CI can have without a record: the runners `aws`, `aws-on-demand`, `cloudflare`
/// and `modal`, in the accounts `aws`, `cloudflare` and `modal`. Each has one word, for good: what the order, the limits,
/// the launchers, a job and a day's spend say.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Records {
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub accounts: Vec<Account>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub runners: Vec<RunnerRecord>,
    /// The CI's queues (see `Queue`). None kept yet: `standard`, as the order and the machine are (see `Config::queues`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub queues: Vec<Queue>,
}

/// The queue that stands for a CI's settings before it keeps any queue, and that they become.
pub const STANDARD: &str = "standard";

/// `standard` as settings make it: the order's runners, the machine, the CI's largest machine and longest job; every
/// run taken, forks' too, as they always were.
/// The most former names a queue keeps.
pub const MAX_FORMER_NAMES: usize = 8;

/// A queue renamed `to`: its name as it was is the latest of its former names (none twice; a name it takes back is
/// one of them no more).
pub fn renamed(q: &Queue, to: &str) -> Queue {
    let mut was: Vec<String> = std::iter::once(q.name.clone()).chain(q.was.iter().cloned()).filter(|w| w != to).collect();
    was.dedup();
    // (The oldest let go past the most kept: a label naming it is then no queue's.)
    was.truncate(MAX_FORMER_NAMES);
    Queue { name: to.to_string(), was, ..q.clone() }
}

/// What a queue is called now, by a name it has or had (as it was, when no queue had it).
pub fn now_named(name: &str, queues: &[Queue]) -> String {
    queues.iter().find(|q| q.name == name).or_else(|| queues.iter().find(|q| q.was.iter().any(|w| w == name))).map_or(name, |q| &q.name).to_string()
}

/// Sums kept by queue name, with what former names hold added to the name now.
pub fn by_name_now(sums: HashMap<String, f64>, queues: &[Queue]) -> HashMap<String, f64> {
    let mut now = HashMap::new();
    for (name, usd) in sums { *now.entry(now_named(&name, queues)).or_insert(0.0) += usd }
    now
}

/// What a queue's names (its own, then its former ones) add up to in a sum kept by queue name.
pub fn by_queue(sums: &HashMap<String, f64>, q: &Queue) -> f64 { std::iter::once(&q.name).chain(&q.was).filter_map(|n| sums.get(n)).sum() }

pub fn standard_queue(routing: &Routing, machine: &Spec) -> Queue {
    Queue { name: STANDARD.into(), order: routing.order.iter().filter(|p| !p.off).map(|p| p.cloud.clone()).collect(), machine: machine.clone(),
        max_cpu: routing.max_cpu, max_minutes: routing.max_minutes, allow: Allow { forks: true, ..Default::default() }, ..Default::default() }
}

/// The most runners started in an hour for a repository's jobs its queue refuses (each fails the refused job at
/// GitHub, or runs a job the queue takes).
pub const REFUSED_RUNNERS_PER_HOUR: u32 = 10;

/// GitHub's events a queue with rules never takes: they run with the base repository's secrets on code anyone can
/// open a pull request with.
pub const NEVER_IN_RULED: [&str; 3] = ["pull_request_target", "workflow_run", "issue_comment"];

/// A queue: where its jobs may run (runner words, in order: exactly these), the machine a label leaves unsaid, the
/// largest machine and longest job it allows, its limits, and who may use it. Every queue has the same parts; the CI
/// names one as its default (`Routing::default_queue`), where a label without `queue=` goes.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Queue {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub order: Vec<String>,
    #[serde(default)] pub machine: Spec,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub max_cpu: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub max_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub max_jobs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub monthly_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub daily_usd: Option<f64>,
    /// How its jobs pick among the rows its order allows: by the order (none), or `auto`, by what each would come to in
    /// money and minutes (see `estimate::in_all`), a minute at `minute_usd` dollars (none: `estimate::MINUTE_USD`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub placement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub minute_usd: Option<f64>,
    #[serde(default)] pub allow: Allow,
    /// Repositories that run in no other queue (`acme/eu-app`, `acme/*`): pinned here (and to any other queue that pins
    /// them too), so their jobs never land elsewhere, whatever their label says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub pins: Vec<String>,
    /// Its former names, the latest first (see `renamed`): the jobs and spend kept under them are its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub was: Vec<String>,
    /// What a newer SuperCI keeps on a queue that this one does not know (a rule, a limit): this one refuses the
    /// queue's jobs rather than run them without it (see `Config::queue_for`).
    #[serde(flatten)] pub other: std::collections::BTreeMap<String, serde_json::Value>,
}

impl Queue {
    /// With Auto: what a minute of waiting is worth (dollars). None: it follows the order.
    pub fn auto(&self) -> Option<f64> { (self.placement.as_deref() == Some("auto")).then(|| self.minute_usd.unwrap_or(crate::estimate::MINUTE_USD)) }
}

/// Who may use a queue: all must hold; an empty one is anyone this CI takes jobs from. Never a fork's run unless
/// `forks`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Allow {
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub repos: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub branches: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub workflows: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub forks: bool,
    #[serde(flatten)] pub other: std::collections::BTreeMap<String, serde_json::Value>,
}

/// A cloud account beyond a provider's first (which is the provider's word). `cloud_id`: what its cloud calls it (Modal:
/// the workspace), how a sign-in finds it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Account { pub name: String, pub provider: String, #[serde(default, skip_serializing_if = "Option::is_none")] pub cloud_id: Option<String> }

/// A runner beyond the four without a record, in an account. `gone`: deleted. Its record stays: what it spent goes on
/// counting toward its account's limit, its jobs keep their provider, and its word comes back only for the same account.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RunnerRecord { pub name: String, pub account: String, #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub gone: bool,
    /// AWS's on-demand machines in the account, beside its spot ones (`<word>-on-demand`, as `aws-on-demand` is `aws`'s).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub on_demand: bool,
    /// Modal's Functions in the account, beside its sandboxes (`<word>-functions`, as `modal-functions` is `modal`'s).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub function: bool }

impl Records {
    /// The account a runner spends in.
    pub fn account_of<'a>(&'a self, runner: &'a str) -> &'a str { self.runners.iter().find(|r| r.name == runner).map_or(account_of(runner), |r| r.account.as_str()) }

    /// The provider a runner is on: what its machines are, what they cost, how long they may live.
    pub fn provider_of<'a>(&'a self, runner: &'a str) -> &'a str {
        let account = self.account_of(runner);
        self.accounts.iter().find(|a| a.name == account).map_or(account, |a| a.provider.as_str())
    }

    /// Whether a runner is of the provider a label names (`provider=`).
    pub fn is_of(&self, runner: &str, provider: &str) -> bool {
        let of = self.provider_of(runner);
        of == provider || (of == crate::hosts::PROVIDER && provider == crate::spec::COMPUTERS)
    }

    /// Whether a runner is AWS's spot machines (its account's other runner being its on-demand ones).
    pub fn aws_spot(&self, runner: &str) -> bool { self.provider_of(runner) == "aws" && !self.aws_on_demand(runner) }

    /// Whether a runner is AWS's on-demand machines.
    pub fn aws_on_demand(&self, runner: &str) -> bool { runner == AWS_ON_DEMAND || self.runners.iter().any(|r| r.name == runner && r.on_demand) }

    /// Whether a runner is Modal's Functions.
    pub fn modal_function(&self, runner: &str) -> bool { runner == MODAL_FUNCTIONS || self.runners.iter().any(|r| r.name == runner && r.function) }

    /// The runner whose launcher or machines a runner uses: Modal's Functions go through its sandboxes' launcher.
    pub fn launcher_word<'a>(&self, runner: &'a str) -> &'a str { if self.modal_function(runner) { runner.strip_suffix("-functions").unwrap_or(runner) } else { runner } }

    /// What spending by runner comes to in one cloud account.
    pub fn account_spend<'a>(&self, spend: impl IntoIterator<Item = (&'a str, f64)>, account: &str) -> f64 { spend.into_iter().filter(|(c, _)| self.account_of(c) == account).map(|(_, usd)| usd).sum::<f64>() + 0.0 }
}

/// A word for an account or a runner: lowercase letters, digits and dashes, 2 to 32, a dash at neither end.
pub fn valid_word(word: &str) -> bool {
    (2..=32).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !word.starts_with('-') && !word.ends_with('-')
}

/// Why these further accounts and runners cannot be, if so.
fn records_refused(records: &Records, before: &Records) -> Option<String> {
    let (accounts, runners) = (&records.accounts, &records.runners);
    let mut words = std::collections::HashSet::new();
    for a in accounts {
        if !valid_word(&a.name) { return Some(format!("{}: {WORD_RULE}", a.name)) }
        if !crate::spec::CLOUDS.contains(&a.provider.as_str()) && a.provider != crate::hosts::PROVIDER { return Some(format!("{}: no provider called {}", a.name, a.provider)) }
        if crate::spec::CLOUDS.contains(&a.name.as_str()) && a.name != a.provider { return Some(format!("{} is that provider's first account", a.name)) }
        if !words.insert(a.name.as_str()) { return Some(format!("{} is named twice", a.name)) }
        if before.accounts.iter().any(|b| b.name == a.name && (b.provider != a.provider || b.cloud_id.is_some() && b.cloud_id != a.cloud_id)) { return Some(format!("{} stays the account it was: a word is for good", a.name)) }
    }
    if let Some(a) = before.accounts.iter().find(|b| !accounts.iter().any(|a| a.name == b.name) && before.runners.iter().any(|r| r.account == b.name)) { return Some(format!("{}: its runners' records need it", a.name)) }
    words.clear();
    for r in runners {
        if !valid_word(&r.name) { return Some(format!("{}: {WORD_RULE}", r.name)) }
        if CLOUD_NAMES.iter().any(|(word, _)| *word == r.name) { return Some(format!("{} needs no record", r.name)) }
        if !words.insert(r.name.as_str()) { return Some(format!("{} is named twice", r.name)) }
        if !crate::spec::CLOUDS.contains(&r.account.as_str()) && !accounts.iter().any(|a| a.name == r.account) { return Some(format!("{}: no account called {}", r.name, r.account)) }
        if before.runners.iter().any(|b| b.name == r.name && b.account != r.account) { return Some(format!("{} stays in the account it was in: a word is for good", r.name)) }
    }
    if let Some(r) = before.runners.iter().find(|b| !runners.iter().any(|r| r.name == b.name)) { return Some(format!("{}: a runner's record stays, marked gone", r.name)) }
    None
}

/// Why these queues cannot be, if so; and, as they are written, the default queue and the order kept the same (see
/// `keep_default`). `before`: the settings as they were; `standard`: the queue today's settings are (the first queue
/// kept is beside it, so nothing changes for the jobs that name none).
fn queues_refused(before: (&Routing, &Records), routing: &mut Routing, records: &mut Records, standard: Queue) -> Option<String> {
    let default = routing.default_queue.clone().unwrap_or_else(|| STANDARD.into());
    if records.queues.is_empty() {
        return (default != STANDARD).then(|| format!("no queue is called {default}: the default is one of the queues"))
    }
    if before.1.queues.is_empty() && !records.queues.iter().any(|q| q.name == STANDARD) && routing.default_queue.is_none() { records.queues.insert(0, standard) }
    // A runner there is: in the order, one of every CI's, or a further one not deleted. One a queue had whose runner
    // was deleted since is taken out of it (never a reason to refuse every later change); one new must be there.
    // (A runner service is one while connected: in the order.)
    let known = |w: &str| routing.order.iter().any(|p| p.cloud == w) || CLOUD_NAMES.iter().any(|(c, _)| *c == w) || records.runners.iter().any(|r| r.name == w && !r.gone);
    // (The queue as it was: by its name, or one it had, renamed.)
    let had = |queue: &Queue, w: &str| before.1.queues.iter().any(|q| (q.name == queue.name || queue.was.contains(&q.name)) && q.order.iter().any(|o| o == w));
    // (The words of runners there are: a word kept in a queue and not among them is a deleted runner's, see below.)
    let there: std::collections::HashSet<String> = records.queues.iter().flat_map(|q| q.order.iter()).filter(|w| known(w)).cloned().collect();
    let mut names = std::collections::HashSet::new();
    if let Some(why) = records.queues.iter().find_map(|q| {
        if !crate::spec::queue_name(&q.name) { return Some(format!("{}: a queue's name is 2 to 32 lowercase letters, digits and dashes, a dash at neither end, and not default", q.name)) }
        if !names.insert(q.name.as_str()) { return Some(format!("{} is named twice", q.name)) }
        // (A name it had is its own: no queue's now, nor another's former one, a name it could have.)
        if q.was.len() > MAX_FORMER_NAMES { return Some(format!("{}: it keeps {MAX_FORMER_NAMES} former names at most", q.name)) }
        if let Some(w) = q.was.iter().find(|w| !crate::spec::queue_name(w) || records.queues.iter().any(|o| o.name == **w) || !names.insert(w.as_str())) { return Some(format!("{}: {w} cannot be a name it had (a queue's now, another's before, or no queue's name)", q.name)) }
        if q.machine.queue.is_some() { return Some(format!("{}: a queue's machine names no queue", q.name)) }
        let mut rows = std::collections::HashSet::new();
        for w in &q.order {
            if !known(w) && !had(q, w) { return Some(format!("{}: no runner called {w}", q.name)) }
            if !rows.insert(w.as_str()) { return Some(format!("{}: {w} is in it twice", q.name)) }
        }
        let a = &q.allow;
        if [&a.repos, &a.branches, &a.tags, &a.events, &a.workflows, &q.pins].iter().any(|v| v.iter().any(|p| p.trim().is_empty() || p.len() > 200)) { return Some(format!("{}: a rule is empty or longer than 200 characters", q.name)) }
        // (Runs a queue with rules never takes, whatever it lists: on code anyone can open a pull request with.)
        if let Some(e) = a.events.iter().find(|e| NEVER_IN_RULED.contains(&e.as_str())) { return Some(format!("{}: {e} runs are never taken by a queue with rules (they run with this repository's secrets on code anyone can open a pull request with)", q.name)) }
        // (A pull request can change a workflow's file: which file runs says nothing without where it runs from.)
        if !a.workflows.is_empty() && a.branches.is_empty() && a.tags.is_empty() { return Some(format!("{}: workflows hold only with branches or tags (a pull request can change a workflow's file)", q.name)) }
        // Its machine: within its largest, and one at least of its runners can run it (else every job of it would fail).
        if let (Some(max), Some(cpu)) = (q.max_cpu, q.machine.cpu) { if cpu > max { return Some(format!("{}: its machine has {cpu} CPUs, more than its largest machine ({max})", q.name)) } }
        // (A vendor's row runs what it has a machine for: never its whole queue's reason to refuse.)
        // (Nor your own computers': which they are, and what each runs, is not in the settings.)
        let computers = |w: &str| records.provider_of(w) == crate::hosts::PROVIDER;
        let ours = |w: &&String| known(w) && crate::vendors::vendor(w).is_none() && !computers(w);
        // (A row of theirs beside clouds that cannot: the vendor's machine as asked, or a larger one.)
        let elsewhere = q.order.iter().any(|w| computers(w) || crate::vendors::vendor(w).is_some_and(|v| v.machine(&q.machine, true, 0).is_some()));
        let cannot: Vec<String> = q.order.iter().filter(ours).filter_map(|w| {
            let provider = records.provider_of(w);
            let capacity = if provider == "aws" { Capacity::aws() } else { capacity_of(provider) };
            capacity.fit(&q.machine).err().map(|e| format!("{} runs {e}", cloud_name(w)))
        }).collect();
        // (As it was before: no reason to refuse another change, such as taking one of those runners away.)
        let as_it_was = before.1.queues.iter().any(|b| b.name == q.name && b.order == q.order && b.machine == q.machine);
        if !as_it_was && !elsewhere && !cannot.is_empty() && cannot.len() == q.order.iter().filter(ours).count() { return Some(format!("{}: none of its runners runs its machine ({})", q.name, cannot.join("; "))) }
        None
    }) { return Some(why) }
    if !names.contains(default.as_str()) { return Some(format!("no queue is called {default}: the default is one of the queues")) }
    // (Every word left that is not a runner's was one a queue had: its runner deleted since.)
    records.queues.iter_mut().for_each(|q| q.order.retain(|w| there.contains(w)));
    keep_default(before, routing, records, &default);
    None
}

/// The default queue's rows are the order (what an older control plane, put back for a while, runs every job by):
/// the default moved to another queue, the order becomes that queue's; the order changed (its rows taken out, put
/// back, moved), the default queue follows it; else the order follows the default queue. Each row's limits stay with
/// it; a row in the order and not in the default queue is taken out of it, never dropped.
fn keep_default(before: (&Routing, &Records), routing: &mut Routing, records: &mut Records, default: &str) {
    let on = |r: &Routing| r.order.iter().filter(|p| !p.off).map(|p| p.cloud.clone()).collect::<Vec<_>>();
    let was_default = before.0.default_queue.clone().unwrap_or_else(|| STANDARD.into());
    let Some(at) = records.queues.iter().position(|q| q.name == default) else { return };
    // (The queue as kept before this change, which an older control plane put back for a while does not keep up to
    // date: it changes the order alone. Not changed by this change, it is the order's, whatever it says.)
    let kept = before.1.queues.iter().find(|q| q.name == default).map(|q| &q.order);
    if was_default == default && !before.1.queues.is_empty() && (on(routing) != on(before.0) || kept == Some(&records.queues[at].order)) {
        records.queues[at].order = on(routing);
        return
    }
    let rows = records.queues[at].order.clone();
    let mut order: Vec<Pool> = rows.iter().map(|w| Pool { off: false, ..routing.pool(w).cloned().unwrap_or_else(|| Pool::of(w)) }).collect();
    order.extend(routing.order.iter().filter(|p| !rows.contains(&p.cloud)).map(|p| Pool { off: true, ..p.clone() }));
    routing.order = order;
}

pub const WORD_RULE: &str = "a word is 2 to 32 lowercase letters, digits and dashes, a dash at neither end";

/// Where a job that ended ran, as estimates know rows: its row and CPUs when SuperCI started its machine, else the
/// runner service (GitHub's own included) its label is, at the size it has in a public repository or a private one.
pub fn estimate_place(r: &crate::history::Record, public: bool) -> Option<crate::estimate::Place> {
    if let Some(p) = &r.place { return Some(crate::estimate::Place { row: p.runner.clone(), cpu: p.cpu? }) }
    let (v, m) = r.labels.iter().find_map(|l| crate::vendors::of_label(l))?;
    let cpu = if public { m.public.map_or(m.cpu, |p| p.0) } else { m.cpu };
    Some(crate::estimate::Place { row: v.word.to_string(), cpu })
}

/// How long a read of the settings record stands for a request that need not see a write just made.
pub const SETTINGS_READ_MS: u64 = 10_000;
/// The most the settings record may hold: what the smallest store keeps in one record (a Modal Dict's value).
pub(crate) const SETTINGS_MAX_BYTES: usize = 60_000;
/// How long a cloud copy taken stands for one an instance still holds (see `Stored::taken`).
const SETTINGS_TAKEN_MS: u64 = 60_000;
/// How many writes lost to others at the same moment a write is made again over (each loss is another's success).
const SETTINGS_TRIES: usize = 8;

/// Where jobs run. A job naming a provider in its label (`superci/provider=aws`, a runner service's or a cloud's) runs only on that provider's runners;
/// the places in `order` are tried top to bottom: the first that can run the job's machine and is within its limits takes
/// it. Places connected and not in the order come after it (see `ControlPlane::place`).
///
/// AWS is two places: `aws`, its spot machines, and `AWS_ON_DEMAND`, its on-demand ones (right after `aws` unless the
/// order puts it elsewhere, or turns it off). A job goes to the next place that can run it when the one before cannot
/// start its machine: AWS has no spot machine for it, or starting it failed. With no spot machine and no other place,
/// it waits for one.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Routing {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<Pool>,
    /// Every place the order has had (the control plane keeps it): a place connected that the order never had is
    /// written into it once (see `with_connected`); one taken out of it since stays out. Jobs go only to the order's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<String>,
    /// Public repositories whose jobs may run here ("owner/repo", "owner/*" or "*"). Others' jobs are refused: on a public
    /// repository anyone can open a pull request. Even here, runs from forks and `pull_request_target` are refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_repos: Vec<String>,
    /// The most CPUs a label may ask for (default `MAX_CPU`); memory at most 8 GB per CPU of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cpu: Option<u32>,
    /// The longest a job may run, in minutes (default `MAX_JOB_MINUTES`): its machine is ended after it. Never
    /// longer than its cloud lets a machine live (`max_minutes`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_minutes: Option<u32>,
    /// The most this CI may spend on machines in a month, all its providers together (USD, estimated as on the
    /// dashboard). At it, until the month ends or the limit is raised, a job goes only where it adds nothing to it: your
    /// own computers, a runner service's free minutes. 0: free only, each provider within what it gives for free.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_usd: Option<f64>,
    /// The most a cloud account may spend on machines in a month, its providers together (by `account_of`: `aws` is
    /// AWS's spot and on-demand machines). At it, jobs go to the providers of other accounts in the order.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub account_usd: std::collections::BTreeMap<String, f64>,
    /// Cloud accounts that take jobs only within what the cloud gives for free (Cloudflare's included usage, Modal's
    /// credits), their providers together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub account_free: Vec<String>,
    /// The same two for a day (UTC): a runaway day stops that day, not at the month's limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub account_daily_usd: std::collections::BTreeMap<String, f64>,
    /// Each account's plan with its provider, where said (`providers/<word>/provider.json`'s plans): a month's bill
    /// is estimated with the plan's own fee. Read only for that: nothing is routed by it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub account_plan: std::collections::BTreeMap<String, String>,
    /// A budget in the AWS account itself for its monthly limit, made by the dashboard with its owner's sign-in (the
    /// control plane has no part in it and no permission for it): AWS emails at 80% and at 100% of the account's
    /// real bill. Kept here so the pages say it without asking AWS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_budget: Option<AwsBudget>,
    /// The cache (see `cache`): on unless turned off, and how much it keeps.
    #[serde(default, skip_serializing_if = "cache::Settings::is_default")]
    pub cache: cache::Settings,
    /// Images of this control plane's own, by the name a label gives (`image=NAME`): what a job's sandbox starts from
    /// in place of GitHub's runner image, with a repository's tools in it already.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub images: std::collections::BTreeMap<String, RunnerImage>,
    /// Repositories with the carrier (`superci repositories update`: commit `superci.yml` on participating branches), whose
    /// jobs can run on runner services' machines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carriers: Vec<String>,
    /// The queue a job whose label names none goes to (none set: `standard`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_queue: Option<String>,
    /// Your own computers that jobs of an architecture may go past, as somebody said (`computers:x64`): no page asks for
    /// that to be changed any more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arch_fine: Vec<String>,
    /// Settings a newer SuperCI keeps here that this one does not know, kept as they were through its writes (but
    /// those an older one kept and this one gave up, see `RETIRED`).
    #[serde(flatten, deserialize_with = "newer_only")]
    pub other: std::collections::BTreeMap<String, serde_json::Value>,
}

/// Routing settings older SuperCIs kept that this one gave up (0.19.21's repository rules and default place, 0.22.0's
/// jobs and repositories routed through the `SUPERCI` variable): dropped as read, never kept as a newer one's.
const RETIRED: [&str; 5] = ["rules", "default", "route_jobs", "route_repos", "route_repos_out"];

fn newer_only<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<std::collections::BTreeMap<String, serde_json::Value>, D::Error> {
    <std::collections::BTreeMap<String, serde_json::Value> as serde::Deserialize>::deserialize(d).map(|mut all| { all.retain(|k, _| !RETIRED.contains(&k.as_str())); all })
}

/// An image of a control plane's own, in a container registry (`ghcr.io/acme/ci:2026-10`, or by its digest), that a
/// job's sandbox starts from on Modal. It is made FROM `ghcr.io/actions/actions-runner` (GitHub's runner at
/// /home/runner/run.sh, which starts the job): one without the runner fails its job, saying so. Modal keeps an image
/// by its address, so one that names a tag that is pushed again is not fetched again: a new tag, or a digest, is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RunnerImage {
    /// Where it is: a registry's address, as `docker pull` takes it.
    pub reference: String,
    /// For a private registry: the name of a Secret in each Modal workspace that runs jobs (`modal`, and each
    /// further one, reads its own) with REGISTRY_USERNAME and REGISTRY_PASSWORD
    /// (Modal's names for them). Only its name is kept here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modal_secret: Option<String>,
}

/// Whether an image's address is one a registry could have (`ghcr.io/acme/ci:1`, `acme/ci@sha256:…`): letters, digits
/// and `._-/:@`, not more than 255, beginning and ending with a letter or digit, and no `//` (not a web address).
pub fn valid_image_reference(r: &str) -> bool {
    let edge = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric());
    (1..=255).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/:@".contains(&b)) && edge(r.as_bytes().first()) && edge(r.as_bytes().last()) && !r.contains("//")
}

/// Whether a word can be a Modal Secret's name (letters, digits, dashes, underscores and dots, up to 64, as Modal has them).
pub fn valid_modal_secret(name: &str) -> bool { (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) }

/// What the AWS account's own budget does beside its emails.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AwsBudget {
    /// At 100% AWS puts a rule on this control plane's role that refuses starting machines (see
    /// `aws::stop_policy_name`), and takes it off when the next month begins.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub stop: bool,
}

/// What a job is told when AWS's budget has put its rule on this control plane's role.
pub const BUDGET_STOPPED: &str = "AWS's budget for this account reached its limit and stopped new machines there";

/// Where the control plane notes when AWS last refused a machine by the budget's rule (the dashboard says so).
const BUDGET_STOPPED_KEY: &str = "aws:budget-stopped";

/// Where the control plane keeps each account's bill as a computer last read it (see `/bills`): an observation, written
/// by whoever read it, last one standing.
const BILLS: &str = "bills";
/// The most accounts one write of bills is taken for.
const BILLS_AT_ONCE: usize = 64;

/// Where the control plane keeps what a cloud said beside its answers (Modal's warning of a client release it will
/// stop taking, heard by a launcher or by a Modal control plane's own client): `[{"cloud", "said"}]`, the newest ten,
/// each once. Its status says them, so the dashboard does, before the cloud stops taking it.
pub const CLOUD_SAYS_KEY: &str = "cloud:says";

/// Where the control plane notes, by kind of image (`ubuntu26-full-x64`), that its maker has deleted the build this
/// version pins and jobs boot the oldest newer one: `{"kind", "pinned", "used", "version"}`. Its status says the ones
/// of its own version, so the dashboard asks for an update (which brings a newer pin).
const IMAGE_LEFT: &str = "image:left:";

/// Where the control plane notes a kind of image jobs asked for in a region of an AWS account that has none (its
/// maker does not publish it there, and the account has no copy), by account, region and kind (see `ImageAsked`):
/// kept a fortnight after the last ask, gone once the region has it, and said by its status. A person copies it in
/// (the dashboard, `superci images create`): the control plane makes no copies.
const IMAGE_ASKED: &str = "image:asked:";

/// A kind of image jobs asked for where a region had none: since when, and when last (noted once a minute at most).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ImageAsked { pub account: String, pub region: String, pub kind: String, pub first_ms: u64, pub last_ms: u64 }

/// Where the control plane notes a spot pool (a machine type in a zone of a region) that had no machine or took one
/// back, with when: the next jobs ask the other pools first.
fn pool_key(account: &str, region: &str, kind: &str, zone: &str) -> String { format!("{}pool:{region}:{kind}:{zone}", aws_notes(account)) }

/// The machine type and zone a pool's note is kept under (`pool_key`, `unoffered_key`: its last two parts).
fn pool_of(key: &str) -> (String, String) {
    let mut parts = key.rsplitn(3, ':').map(str::to_string);
    let zone = parts.next().unwrap_or_default();
    (parts.next().unwrap_or_default(), zone)
}

/// The cloud account one of the runners without a record spends in: AWS's on-demand machines are the same account's as
/// its spot ones, and Modal's Functions as its sandboxes. (With the further ones known: `Records::account_of`.)
pub fn account_of(cloud: &str) -> &str { match cloud { AWS_ON_DEMAND => "aws", MODAL_FUNCTIONS => "modal", _ => cloud } }

/// A limit in dollars as it is said: whole dollars without cents ($200), another amount with them ($12.50).
pub fn dollars(usd: f64) -> String { if usd.fract() == 0.0 { format!("${usd:.0}") } else { format!("${usd:.2}") } }

/// Why only what costs nothing runs, as a job's error says it: a limit on what machines may cost, reached (whose it is,
/// its amount, what was spent), or nothing to spend at all (free only: a month's limit of 0). `raise`: what changes it.
fn limit_said(whose: &str, cap: f64, spent: f64, within: Within, raise: &str) -> String {
    if cap == 0.0 { return format!("{whose} is free only: its jobs go only where they cost nothing ({raise} lets it spend)") }
    let (a, so_far, until) = match within { Within::Month => ("month", "", "next month"), Within::Day => ("day", " today", "tomorrow (UTC)") };
    format!("{whose} reached its limit of {} a {a} (${spent:.2} spent on machines{so_far}): only jobs that cost nothing start until {until}, or until the limit is raised ({raise})", dollars(cap))
}

/// What else is said after a job's reason to wait, if anything.
fn and(why: &Option<String>) -> String { why.as_ref().map(|why| format!("; {why}")).unwrap_or_default() }

/// The longest a job may run unless the dashboard sets another: six hours, as on GitHub's own runners.
pub const MAX_JOB_MINUTES: u32 = 360;
/// The largest machine a label may ask for unless the dashboard sets another: 32 CPUs.
pub const MAX_CPU: u32 = 32;
/// How many jobs a provider's runners run at once when the order sets no number for them: what the dashboard and the
/// CLI show for one left empty. None: as many as the account itself allows (AWS's CPUs at once, Modal's own limits);
/// when AWS refuses a machine, the job goes to the next runner in the order. Only Cloudflare, whose containers have no
/// limit of their own, has one of SuperCI's.
/// (And a sandbox provider's: as many as the account's plan runs, its first where it says none, so a key never starts
/// more than that unasked.)
pub fn jobs_at_once(provider: &str, plan: Option<&str>) -> Option<u32> { if provider == "cloudflare" { Some(CLOUDFLARE_JOBS_AT_ONCE) } else { crate::sandboxes::Sandboxes::of(provider).map(|s| s.at_once(plan)) } }

fn matches_repo(pattern: &str, repo: &str) -> bool {
    pattern == "*" || pattern.eq_ignore_ascii_case(repo)
        || pattern.strip_suffix("/*").is_some_and(|owner| repo.split('/').next().is_some_and(|o| o.eq_ignore_ascii_case(owner)))
}

impl Allow {
    /// Whether it says anything beyond forks: then GitHub's record of a job's run is read before it may use the queue.
    pub fn has_rules(&self) -> bool { !(self.repos.is_empty() && self.branches.is_empty() && self.tags.is_empty() && self.events.is_empty() && self.workflows.is_empty()) }

    /// Why a run may not use the queue `queue`, if so. `tag`: whether its ref is a tag, when that is known (the runner on
    /// its machine knows; before, a ref is taken as either). Every rule must hold; with any rule at all, never a
    /// `pull_request_target`, `workflow_run` or `issue_comment` run (they run with the repository's rights on code from
    /// outside it).
    pub fn refuses(&self, queue: &str, repo: &str, f: &crate::github::RunFacts, tag: Option<bool>) -> Option<String> {
        if f.fork && !self.forks { return Some(format!("{queue} takes no pull request from a fork, and this is one")) }
        if self.has_rules() && NEVER_IN_RULED.contains(&f.event.as_str()) { return Some(format!("{queue} takes no {} run", f.event)) }
        if !self.repos.is_empty() && !self.repos.iter().any(|p| repo_like(p, repo)) { return Some(format!("{queue} takes jobs of {} only, and this is {repo}", self.repos.join(", "))) }
        if !self.events.is_empty() && !self.events.contains(&f.event) { return Some(format!("{queue} takes {} runs only, and this is a {} run", self.events.join(", "), f.event)) }
        // (A merge queue's run is of its temporary branch, gh-readonly-queue/<base>/…: its base is what is matched.)
        let branch = f.branch.strip_prefix("gh-readonly-queue/").map_or(f.branch.as_str(), |rest| rest.split('/').next().unwrap_or_default());
        if !self.branches.is_empty() || !self.tags.is_empty() {
            let (as_branch, as_tag) = (self.branches.iter().any(|p| glob(p, branch)), self.tags.iter().any(|p| glob(p, &f.branch)));
            let held = match tag { Some(true) => as_tag, Some(false) => as_branch, None => as_branch || as_tag };
            if !held {
                let mut said = vec![];
                if !self.branches.is_empty() { said.push(format!("branches {}", self.branches.join(", "))) }
                if !self.tags.is_empty() { said.push(format!("tags {}", self.tags.join(", "))) }
                return Some(format!("{queue} takes {} only, and this is of {}", said.join(" and "), f.branch))
            }
        }
        if !self.workflows.is_empty() && !self.workflows.contains(&f.path) {
            // (A GitLab job has no workflow file: a queue that names workflows takes none.)
            return Some(if f.path.is_empty() { format!("{queue} takes the workflows {} only, and a GitLab job has none", self.workflows.join(", ")) } else { format!("{queue} takes {} only, and this is {}", self.workflows.join(", "), f.path) })
        }
        None
    }
}

/// Whether a repository is one a queue's pattern names (`acme/app`, `acme/*`, `acme/eu-*`), whatever the case.
pub fn repo_like(pattern: &str, repo: &str) -> bool { glob(&pattern.to_ascii_lowercase(), &repo.to_ascii_lowercase()) }

/// Whether a name matches a pattern where `*` stands for anything (`v*`, `release/*`, `*`).
fn glob(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 { return pattern == name }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    // (The end looked for after the start: an end that overlaps the start is not there.)
    if !name.starts_with(first) || !name[first.len()..].ends_with(last) { return false }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) { Some(at) => rest = &rest[at + part.len()..], None => return false }
    }
    true
}

/// A place in the order (AWS's spot machines, its on-demand ones, Cloudflare, Modal), each with the same settings:
/// jobs at once, spend this month (USD, estimated as on the dashboard), and for AWS's the regions its machines start
/// in, in order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Pool {
    pub cloud: String,
    /// Taken out of the order: it takes no jobs, and its settings are kept for when it is put back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub off: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub max_jobs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub monthly_usd: Option<f64>,
    /// Free only: it takes jobs only within what its provider gives for free (a runner service's free minutes or
    /// credit, Cloudflare's included usage, Modal's credits). None: a runner service's are, a cloud's are not (see
    /// `free_only`). With it off, `monthly_usd` is the most it may spend in a month (a runner service's past its
    /// free amount), or none.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub free: Option<bool>,
    /// AWS's: the regions its machines start in, in order (the next when one has no room). None: all of the regions
    /// the control plane is set up in (`Config::aws_regions`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub regions: Vec<String>,
}

impl Pool {
    pub fn of(cloud: &str) -> Pool { Pool { regions: vec![], off: false, cloud: cloud.to_string(), max_jobs: None, monthly_usd: None, free: None } }
    /// Whether it takes jobs only within its provider's free amount (`free`; unsaid, a runner service's do).
    pub fn free_only(&self) -> bool { self.free.unwrap_or(crate::vendors::vendor(&self.cloud).is_some()) }
}

impl Routing {
    /// The order with the places connected that it never had (`known`) written into it, at its end (AWS's on-demand
    /// machines right after its spot ones); none such: None.
    pub fn with_connected(&self, connected: &[String]) -> Option<Vec<Pool>> {
        let mut order = self.order.clone();
        let mut added = false;
        for c in connected {
            if order.iter().any(|p| p.cloud == *c) || self.known.contains(c) { continue }
            let at = (c == AWS_ON_DEMAND).then(|| order.iter().position(|p| p.cloud == "aws")).flatten();
            match at { Some(at) => order.insert(at + 1, Pool::of(c)), None => order.push(Pool::of(c)) }
            added = true;
        }
        added.then_some(order)
    }

    /// `known` with each place now in the order: one taken out later stays out.
    pub fn knowing(&mut self) { for p in &self.order { if !self.known.contains(&p.cloud) { self.known.push(p.cloud.clone()) } } }

    /// A place connected anew (it was not before) is as one the order never had, though it was in it once: it goes into
    /// it again, a runner's Functions and an account's on-demand machines with it. (One in the order already stays where it
    /// is, and what was taken out beside it stays out: a control plane that moved here brought its order.)
    pub fn met_anew(&mut self, word: &str) {
        if self.order.iter().any(|p| p.cloud == word) { return }
        let its = [word.to_string(), format!("{word}-on-demand"), format!("{word}-functions")];
        self.known.retain(|k| !its.contains(k) || self.order.iter().any(|p| p.cloud == *k));
    }

    /// A public repository allowed to run jobs here.
    pub fn allows_public(&self, repo: &str) -> bool { self.public_repos.iter().any(|p| matches_repo(p, repo)) }

    /// Why a machine is larger than allowed, if it is.
    pub fn too_large(&self, spec: &Spec) -> Option<String> {
        let max = self.max_cpu.unwrap_or(MAX_CPU);
        if spec.cpu.is_some_and(|c| c > max) { return Some(format!("it asks for {} CPUs; the most allowed is {max} (set in the dashboard)", spec.cpu.unwrap_or_default())) }
        if spec.ram_gb.is_some_and(|g| g > max * 8) { return Some(format!("it asks for {} GB of memory; the most allowed is {} GB (set in the dashboard)", spec.ram_gb.unwrap_or_default(), max * 8)) }
        None
    }

    /// The limits for a cloud, from its place in the order.
    pub fn pool(&self, cloud: &str) -> Option<&Pool> { self.order.iter().find(|p| p.cloud == cloud) }

    /// The image of this control plane's own a machine names (`image=NAME`). None: it names none, or a folder of a
    /// repository's (`Spec::folder`), which its machine reads. Or why there can be none by that name.
    pub fn image_of(&self, spec: &Spec) -> std::result::Result<Option<&RunnerImage>, String> {
        let Some(name) = spec.own_image() else { return Ok(None) };
        match (self.images.get(name), crate::job_image::meant(name)) {
            (None, Some(say)) => Err(format!("image={name} is no image: {say}")),
            (found, _) => Ok(found),
        }
    }
}

/// (A runner service's: its machine, reached by its label through the repository's carrier.)
enum Runner { Aws(AwsConnection), Launcher(Launcher), Sandbox(crate::sandboxes::Sandboxes, String), Own, Hosts(Vec<crate::hosts::Host>), Carrier(&'static crate::vendors::Vendor, crate::vendors::Machine) }

/// Where a job goes: a place now, later (every place that could run it is full, over its limit or offline), or nowhere
/// (no connected place can run its machine), each with why. A place comes with the machine it starts for the job.
/// (`Refused`: a rule over the CI keeps this job's repository from it, and not each other repository's.)
enum Placement { Run(Vec<(String, Runner, Size)>, Passed), Wait(String, Passed), Fail(String), Refused(String) }

/// What a job passed over first (one that waits: all it did): why the first computer row could not run it, and the runner
/// services before its place (`route`): why each, for a route job and for a job one sent here; else that the job names
/// SuperCI's label itself (they take a job through a route job). `routed`: its run's route job sent it here.
/// `xcode`: the one the first row's Macs have not, and that in words. `arch`: the first row of computers that lack only its
/// architecture (one that waits: that it waits for). `limit`: the limit on what machines may cost that kept it from a place.
#[derive(Default)]
struct Passed { computer: Option<String>, route: Option<String>, routed: bool, xcode: Option<(String, String)>, arch: Option<crate::archs::Lack>, limit: Option<String> }

/// How a job comes to be placed: by the route job of its run; by its label (its run and that label), which that route job
/// may have given it; or neither asked (a run from a computer, a job placed again).
enum Comes<'a> { Route, Label(u64, &'a str), Else }

/// How a job is refused where no provider is connected at all.
const NOTHING_CONNECTED: &str = "no cloud connected for jobs";

/// When a job was queued and its id, from its key in the `recent:` index (`recent:<when>:<id>`).
fn recent_of(key: &str) -> Option<(u64, String)> {
    let (at, id) = key["recent:".len()..].split_once(':')?;
    Some((at.parse().ok()?, id.to_string()))
}

/// How many a page of a list holds unless it asks (`limit=`), and at most.
pub const PAGE: (usize, usize) = (20, 100);
/// How many jobs one request for a list reads at most: a page a filter few jobs match ends there, saying where to go
/// on from (`next`), so no request reads ninety days at once.
pub const LIST_READS: usize = 2_000;
/// How many runs one request for runs reads at most (each one's jobs are a listing of the run index): a page a
/// filter few runs hold ends there too, saying where to go on from.
pub const LIST_RUNS: usize = 200;
/// The span of one part of the `recent:` index (see `ControlPlane::recent_parts`): the first five of its thirteen digits.
const RECENT_PART: u64 = 100_000_000;
/// Where it is said that every job kept is in the `runjob:` index (`index_runs`).
const RUNS_INDEXED: &str = "runs-indexed";
/// When this version last swept (see `index_runs_gap`), and where a pass over the jobs a gap left out goes on from.
const SWEPT_AT: &str = "swept-at";
const RUNS_GAP_FROM: &str = "runs-index-gap";
/// A gap in the sweeps this long or longer (they come every five minutes at most) is taken as another version's.
const SWEEP_GAP_MS: u64 = 10 * 60_000;

/// A job's place in the `runjob:` index: its run, the run's attempt, and the job (`runjob:<run>:<attempt>:<id>`), so that a
/// run's jobs are read by its id alone. A pointer to the job's record (empty), kept as long as the job.
fn run_index(j: &Job, id: &str) -> String { format!("runjob:{}:{}:{id}", j.run_id, j.attempt.unwrap_or(0)) }

/// What a list asks: its filter, read against `fields` (as of `now`), how many, and the id to go on after. A filter
/// or a limit not taken is said.
fn list_asked(url: &url::Url, fields: &[crate::filter::Field], runs: bool, now: u64) -> std::result::Result<(crate::filter::Filter, usize, Option<String>), Response> {
    let q = |n: &str| url.query_pairs().find(|(k, _)| k == n).map(|(_, v)| v.into_owned());
    let filter = crate::filter::parse(&q("filter").unwrap_or_default(), fields, now).map_err(|e| Response::text(400, &e))?;
    let limit = match q("limit") {
        None => PAGE.0,
        Some(n) => n.parse::<usize>().ok().filter(|n| (1..=PAGE.1).contains(n)).ok_or_else(|| Response::text(400, &format!("limit is 1 to {}", PAGE.1)))?,
    };
    let after = q("after").filter(|a| !a.is_empty());
    if after.as_deref().is_some_and(|a| !after_valid(a, runs)) { return Err(Response::text(400, "after is an id (as a list gives them)")) }
    Ok((filter, limit, after))
}

/// Whether `after` is what a list goes on from: an id; for runs also where reading stopped (`<when>:<job>`, as a
/// page gives it when no run was in its place yet).
pub fn after_valid(after: &str, runs: bool) -> bool {
    let id = |s: &str| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit());
    match after.split_once(':') {
        None => id(after),
        Some((at, job)) => runs && id(at) && !job.is_empty() && job.len() <= 80 && job.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'),
    }
}

/// The record a request names by `id` (a GitLab job is kept under its connection's name and its id: `gl`, the name,
/// nothing for the first). What names no job is the asker's mistake: said as that, not as the control plane's failure.
fn job_named(url: &url::Url) -> std::result::Result<String, Response> {
    let q = |n: &str| url.query_pairs().find(|(k, _)| k == n).map(|(_, v)| v.into_owned());
    let Some(id) = q("id").filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit())) else { return Err(Response::text(400, "which job?")) };
    // (A Gitea job's the same: `gt`, and `again`, which time it was queued.)
    if let Some(g) = q("gt") {
        if !(gitlab::valid_id(&g) || g.is_empty()) { return Err(Response::text(400, "which Gitea?")) }
        return Ok(format!("job:gt{}", gitea_jobs::record(&g, id.parse().unwrap_or_default(), q("again").and_then(|n| n.parse().ok()).unwrap_or(0))))
    }
    match q("gl") { Some(g) if gitlab::valid_id(&g) || g.is_empty() => Ok(format!("job:gl{}", gitlab::local(&g, id.parse().unwrap_or_default()))), Some(_) => Err(Response::text(400, "which GitLab?")), None => Ok(format!("job:{id}")) }
}

/// The day a date names (`YYYY-MM-DD`), counted from 1970-01-01 (UTC), if it is a date since then: `civil` the other
/// way (Howard Hinnant's algorithm), and only what `civil` gives back as the same date.
pub fn day_of(date: &str) -> Option<u64> {
    let parts: Vec<Option<i64>> = date.split('-').map(|p| p.parse::<u16>().ok().map(i64::from)).collect();
    let [Some(y), Some(m), Some(d)] = parts[..] else { return None };
    let (year, mp) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let (era, yoe) = (year.div_euclid(400), year.rem_euclid(400));
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + d - 1 - 719_468;
    (days >= 0 && civil(days) == (y, m as u32, d as u32)).then_some(days as u64)
}

/// The calendar date of a day counted from 1970-01-01 (UTC): year, month (1–12), day of the month (1–31), by
/// Howard Hinnant's algorithm.
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(m <= 2), m as u32, d as u32)
}

/// The start of this month (UTC), in ms.
pub fn month_start_ms(now_ms: u64) -> u64 {
    let days = now_ms / 86_400_000;
    let (_, _, d) = civil(days as i64);
    (days - u64::from(d - 1)) * 86_400_000
}

/// A job's estimated machine cost so far (USD).
/// The time of a log's last line that has one (`2026-10-17T21:18:46`, to the second).
pub fn last_time(log: &[u8]) -> Option<String> {
    String::from_utf8_lossy(log).lines().rev().map(|l| l.trim_start_matches('\u{feff}')).find(|l| { let b = l.as_bytes(); b.len() > 19 && b[4] == b'-' && b[10] == b'T' && b[..4].iter().all(u8::is_ascii_digit) }).map(|l| l[..19].to_string())
}

/// The lines of a log written after `after` (a time as `last_time` says it), with the untimed lines that go with them.
pub fn newer_lines(log: &[u8], after: &str) -> Vec<u8> {
    if after.is_empty() { return vec![] }
    let mut keep = false;
    String::from_utf8_lossy(log).lines().filter(|l| {
        let t = l.trim_start_matches('\u{feff}');
        let b = t.as_bytes();
        if b.len() > 19 && b[4] == b'-' && b[10] == b'T' && b[..4].iter().all(u8::is_ascii_digit) { keep = &t[..19] > after }
        keep
    }).map(|l| format!("{l}\n")).collect::<String>().into_bytes()
}

pub fn job_usd(j: &Job, now_ms: u64) -> f64 {
    if let Some(settled) = j.cost_usd { return settled }
    let Some(per_hour) = j.usd_per_hour else { return j.earlier_usd };
    // Paid from when the machine started, whether or not a job came: an AWS machine boots billed, a sandbox is billed
    // for what it holds, a container for its memory and disk (and CPU as used) while its runner waits.
    let from = j.launched_ms.or(j.started_ms).unwrap_or(j.at_ms);
    let end = j.ended_ms.unwrap_or(if active(j) { now_ms } else { from });
    let began = j.started_ms.unwrap_or(end).clamp(from, end.max(from));
    j.earlier_usd + (began.saturating_sub(from) as f64 * j.waiting_usd_per_hour.unwrap_or(per_hour) + end.saturating_sub(began) as f64 * per_hour) / 3_600_000.0
}

/// GitHub's price per minute for its hosted Linux runner with this many CPUs (2 and fewer: the standard runner), x64 or
/// arm64 (each job is rounded up to whole minutes), at a time.
pub fn github_usd_per_minute(cpu: u32, arm64: bool, at_ms: u64) -> f64 { github_sized("linux", if arm64 { "arm64" } else { "x64" }, cpu, at_ms) }

/// GitHub's price a minute for its runner of an OS and arch with this many CPUs, in dollars.
fn github_sized(os: &str, arch: &str, cpu: u32, at_ms: u64) -> f64 { crate::catalog::usd(crate::catalog::named("github").sized_usd(os, arch, cpu, at_ms)) }

/// GitHub's price per minute for its hosted Windows runner with this many CPUs.
pub fn github_windows_usd_per_minute(cpu: u32, at_ms: u64) -> f64 { github_sized("windows", "x64", cpu, at_ms) }

/// GitHub's 4-CPU GPU runner's price per minute.
pub fn github_gpu_usd_per_minute(at_ms: u64) -> f64 { let gh = crate::catalog::named("github"); gh.offering("gpu-linux-x64").map_or(0.0, |m| crate::catalog::usd(gh.machine_usd(m, m.cpu, at_ms))) }

/// GitLab.com's price per minute for its hosted runner of this many CPUs: compute minutes by the runner's size (one
/// a minute on the small one of 2 CPUs, two on the medium of 4, three on the large of 8, six on 16, twelve on 32, its
/// largest, which a bigger job is counted as), each $10 for 1,000 bought beyond a plan's.
pub fn gitlab_usd_per_minute(cpu: u32, at_ms: u64) -> f64 {
    crate::catalog::usd(crate::catalog::named("gitlab").by_cpu_usd(cpu, at_ms))
}

/// The periods usage is told for: a day (by the hour), a week and 30 days (by the day).
pub const USAGE_PERIODS: [(&str, u64, usize); 3] = [("day", 3_600_000, 24), ("week", 86_400_000, 7), ("month", 86_400_000, 30)];

/// A run's mark, once one of its jobs is counted: its code host (and connection), repository, run and attempt.
fn run_mark(j: &Job) -> String { format!("counted-run:{}:{}:{}:{}:{}", j.provider, if j.on_gitea() { &j.gitea } else { &j.gitlab }, j.repo, j.run_id, j.attempt.unwrap_or(0)) }

/// What jobs used in a period up to now, and what the code host's own runners would have charged for them: how many
/// were queued, ran and did not run, their machines' minutes and the billed minutes (each job rounded up to a whole
/// minute, as GitHub and GitLab bill), what they cost and what the code host would have, how long they waited for a
/// machine; and the same for each hour or day of it, the oldest first. From each hour's totals (by the hour since
/// the epoch, see `hour_of`).
pub fn usage_of(hours: &std::collections::BTreeMap<u64, Hour>, now: u64, step_ms: u64, steps: usize) -> serde_json::Value {
    let (first, last) = ((now.saturating_sub(step_ms * steps as u64)) / 3_600_000 + 1, now / 3_600_000);
    let mut buckets = vec![Hour::default(); steps];
    let mut all = Hour::default();
    for (hour, h) in hours.range(first..=last) {
        let i = ((hour - first) * 3_600_000 / step_ms) as usize;
        buckets[i.min(steps - 1)].add(h);
        all.add(h);
    }
    serde_json::json!({
        "since_ms": first * 3_600_000, "step_ms": step_ms, "runs": all.runs, "jobs": all.jobs, "ran": all.ran, "not_ran": all.not_ran,
        "machine_minutes": (all.ms as f64 / 60_000.0 * 10.0).round() / 10.0, "billed_minutes": all.billed, "usd": all.usd, "host_usd": all.host_usd,
        "wait_median_ms": all.wait_median_ms(), "wait_fastest_ms": all.wait_fastest_ms, "wait_slowest_ms": all.wait_slowest_ms,
        "steps": buckets.iter().map(|h| serde_json::json!({ "runs": h.runs, "ran": h.ran, "not_ran": h.not_ran, "minutes": (h.ms as f64 / 60_000.0 * 10.0).round() / 10.0, "usd": h.usd, "host_usd": h.host_usd, "wait_median_ms": h.wait_median_ms() })).collect::<Vec<_>>(),
    })
}


/// What a cloud's containers can be (Cloudflare's, or Modal's sandboxes): started by this control plane itself, or
/// by a launcher.
/// A Modal machine of this size, per hour: as a Function (`MODAL_FUNCTIONS`) or a sandbox, with its GPU.
fn modal_price(size: Size, function: bool, at_ms: u64) -> f64 {
    (if function { modal_function_usd_per_hour(size.cpu, size.ram_gb, at_ms) } else { modal_usd_per_hour(size.cpu, size.ram_gb, at_ms) }) + modal_gpu_usd_per_hour(size.gpu, at_ms)
}

/// What a job's runner that was lost is said as, by its cloud: AWS took its spot machine back, or Modal preempted its
/// Function; and what runs it again (`no_spot`: AWS's on-demand machines, Modal's sandboxes).
fn lost_said(provider: &str) -> (&'static str, &'static str) {
    match provider {
        "modal" => ("Modal preempted its Function", "further down the order"),
        crate::hosts::PROVIDER => ("its computer stopped answering", "where the order says"),
        _ => ("AWS took back its spot machine", "off spot machines"),
    }
}

fn capacity_of(cloud: &str) -> Capacity { match crate::sandboxes::Sandboxes::of(cloud) { Some(s) => s.capacity(), None if cloud == "cloudflare" => Capacity::cloudflare(), None => Capacity::modal() } }

/// A sandbox provider's machine for a job of `size`, per hour: the CPUs and memory of the machine it starts (Blaxel
/// prices its memory alone, by the GB, its CPUs with it).
pub fn sandbox_usd_per_hour(of: crate::sandboxes::Sandboxes, size: Size, at_ms: u64) -> f64 {
    let size = of.sized(size);
    // (Its sandboxes' prices, where it has others; by the CPU and the GB, or for the whole machine.)
    let c = Ctx { cpu: Some(size.cpu), product: Some("sandbox"), ..Ctx::default() };
    let rate = |meter| rate(of.word(), meter, &c, Per::Hour, at_ms);
    rate(Meter::Machine) + size.cpu as f64 * rate(Meter::Cpu) + size.ram_gb as f64 * (rate(Meter::MemoryGib) + rate(Meter::MemoryGb))
}

/// A job's workflow as GitHub's events name it: what its estimates are kept under.
fn workflow_of(j: &Job) -> &str { j.workflow_name.as_deref().unwrap_or(&j.workflow) }

/// How many of these jobs a place has at once: with a machine there, or about to be.
fn at_place<'a>(jobs: impl Iterator<Item = &'a Job>, place: &str) -> u32 { jobs.filter(|j| place_of(j) == place && active(j)).count() as u32 }

/// How long the machine of a job cancelled before any runner took it is kept for the next job. A newer push cancels a
/// run and queues its own within a second or two, just as the runner would be taken back: GitHub had then given the new
/// job to that runner, let it be deleted all the same, and gave the job out again only a minute later (about one time in
/// ten, whichever the provider). Left there, the runner takes the job at once; with none, it is taken back after this.
const IDLE_KEPT_MS: u64 = 20_000;
/// How long a machine at AWS has to come up before it is asked after.
const AWS_UP_MS: u64 = 90_000;

/// How long a job has run before GitHub is asked whether it still does, and how often; and of how many at a time (see
/// `over_untold`).
const OVER_ASKED_MS: u64 = 5 * 60_000;
const OVER_ASKED: usize = 20;

/// How long a job's machine is over, the job itself still waiting as far as GitHub told, before it is asked about and
/// given another (see `left_without`): what says that it began elsewhere may be on its way.
const LEFT_MS: u64 = 45_000;

fn active(j: &Job) -> bool { ["launching", "launched", "running"].contains(&j.state.as_str()) }

/// A run from a computer's jobs a name stands for: the job of that name (each combination of its matrix), or all the
/// jobs of the workflow a job of that name calls.
fn of_job<'a>(jobs: &'a [serde_json::Value], n: &str) -> Vec<&'a serde_json::Value> { jobs.iter().filter(|j| j["key"] == n || j["call"] == n).collect() }

/// A run from a computer's jobs: each job named, each combination of its matrix, in the order of the file. A call of
/// another workflow of the repository (`called`, by path) stands for that workflow's jobs, each a job of the run
/// (`caller / job`) after the jobs the caller needs, with the inputs and secrets the caller gives (see `advance_run`).
/// What cannot be run from a computer is refused, saying why.
fn run_jobs<'a>(wf: &crate::workflow::Node, path: &str, names: impl Iterator<Item = &'a String>, called: &std::collections::BTreeMap<String, String>) -> std::result::Result<Vec<serde_json::Value>, String> {
    // (Its steps as its runner is handed them, made now: a step that cannot be refuses the run, saying which, before
    // anything starts. Made only when the job starts, it was never started, and the run never ended.)
    // (A matrix's `max-parallel` written as a number: one that is none refuses the run. An expression is read as the
    // job starts; one that comes to no number then sets no limit.)
    let most_at_once = |job: &crate::workflow::Node, said: &str| match job.get("strategy").and_then(|s| s.get("max-parallel")).and_then(|n| n.text()) {
        Some(t) if !t.contains("${{") && !t.trim().parse::<f64>().is_ok_and(|m| m >= 1.0) => Err(format!("the job {said}'s max-parallel is not a number of jobs")),
        _ => Ok(()),
    };
    let steps = |w: &crate::workflow::Node, path: &str, key: &str, said: &str| crate::workflow::job_parts(w, path, key, &mut String::new).map(|_| ()).map_err(|e| if e.starts_with("line ") { format!("the job {said}: {e}") } else { e });
    let lists = names.map(|name| {
        let job = wf.get("jobs").and_then(|j| j.get(name)).cloned().unwrap_or(crate::workflow::Node::Scalar { text: String::new(), plain: true, line: 0, col: 0 });
        let Some(uses) = job.get("uses").and_then(|u| u.text()) else {
            steps(wf, path, name, name)?;
            most_at_once(&job, name)?;
            let (later, combos) = combinations(&job).map_err(|e| format!("the job {name}: {e}"))?;
            let total = combos.len();
            return Ok(combos.into_iter().enumerate().map(|(index, matrix)| serde_json::json!({ "key": name, "index": index, "total": total, "matrix": matrix, "needs": crate::workflow::needs(&job), "state": "pending", "matrix_later": later })).collect())
        };
        let path = uses.strip_prefix("./").filter(|p| !p.contains('@'))
            .ok_or_else(|| format!("the job {name} calls {uses}: a workflow of another repository is not run from a computer yet (one of this repository, ./.github/workflows/…, is)"))?;
        let text = called.get(path).ok_or_else(|| format!("the job {name} calls {uses}, which was not sent with the run (update SuperCI on this computer)"))?;
        let workflow = crate::workflow::parse(text).map_err(|e| format!("{path}: {e}"))?;
        if !crate::workflow::callable(&workflow) { return Err(format!("the job {name} calls {path}, which is not a workflow that may be called (on: workflow_call)")) }
        if job.get("strategy").and_then(|s| s.get("matrix")).is_some() { return Err(format!("the job {name} calls a workflow with a matrix: not run from a computer yet")) }
        let theirs = workflow.get("jobs").map(|j| j.pairs().to_vec()).unwrap_or_default().into_iter().map(|(ck, cj)| {
            let cname = ck.text().unwrap_or_default().to_string();
            if cj.get("uses").is_some() { return Err(format!("{path}'s job {cname} calls a workflow in turn: not run from a computer yet")) }
            steps(&workflow, path, &cname, &format!("{name} / {cname}"))?;
            most_at_once(&cj, &format!("{name} / {cname}"))?;
            let internal: Vec<String> = crate::workflow::needs(&cj).iter().map(|n| format!("{name}/{n}")).collect();
            let (later, combos) = combinations(&cj).map_err(|e| format!("{path}'s job {cname}: {e}"))?;
            let total = combos.len();
            Ok(combos.into_iter().enumerate().map(|(index, matrix)| serde_json::json!({ "key": format!("{name}/{cname}"), "job_key": cname, "source": path, "call": name, "index": index, "total": total,
                "matrix": matrix, "needs": internal, "wait": crate::workflow::needs(&job), "state": "pending", "matrix_later": later })).collect::<Vec<_>>())
        });
        Ok(theirs.collect::<std::result::Result<Vec<_>, String>>()?.concat())
    });
    Ok(lists.collect::<std::result::Result<Vec<Vec<_>>, String>>()?.concat())
}

/// A job's combinations of its matrix (one, null, without a matrix), and whether its matrix is made by an expression,
/// read once the jobs it needs have ended (one, null, until then).
fn combinations(job: &crate::workflow::Node) -> std::result::Result<(bool, Vec<serde_json::Value>), String> {
    if crate::workflow::matrix_later(job) { return Ok((true, vec![serde_json::Value::Null])) }
    Ok((false, crate::workflow::matrix(job)?.map_or_else(|| vec![serde_json::Value::Null], |c| c.into_iter().map(serde_json::Value::Object).collect())))
}

/// The workflows a run's jobs call, read.
fn called_workflows(run: &serde_json::Value) -> std::result::Result<std::collections::BTreeMap<String, crate::workflow::Node>, String> {
    run["called"].as_object().into_iter().flatten().map(|(p, t)| Ok((p.clone(), crate::workflow::parse(t.as_str().unwrap_or_default()).map_err(|e| format!("{p}: {e}"))?))).collect()
}

/// A text of a workflow read with contexts: a whole `${{ }}` its value, else the text with each replaced.
fn read_text(text: &str, c: &crate::expression::Contexts) -> std::result::Result<serde_json::Value, String> {
    let t = text.trim();
    match t.strip_prefix("${{").and_then(|x| x.strip_suffix("}}")).filter(|x| !x.contains("${{")) {
        Some(inner) => crate::expression::evaluate(inner.trim(), c),
        None => crate::expression::interpolate(text, c).map(serde_json::Value::String),
    }
}

/// What the jobs a job needs say (`needs.<name>.result`, `.outputs`), how they went together, and whether all went
/// well. A call stands for its jobs, and gives the outputs its workflow's `on.workflow_call.outputs` make of
/// theirs; within a called workflow (`call`), its own jobs are named as there.
fn needs_said(jobs: &[serde_json::Value], needed: &[String], call: Option<&str>, called: &std::collections::BTreeMap<String, crate::workflow::Node>)
    -> (serde_json::Map<String, serde_json::Value>, crate::expression::Status, bool) {
    let mut needs = serde_json::Map::new();
    let (mut status, mut all_good) = (crate::expression::Status::Success, true);
    for n in needed {
        let of = of_job(jobs, n);
        let results: Vec<&str> = of.iter().map(|j| j["result"].as_str().unwrap_or("skipped")).collect();
        let result = if results.contains(&"failure") { "failure" } else if results.contains(&"cancelled") { "cancelled" } else if results.iter().all(|r| *r == "skipped") { "skipped" } else { "success" };
        if result == "failure" { status = crate::expression::Status::Failure }
        if result == "cancelled" && status == crate::expression::Status::Success { status = crate::expression::Status::Cancelled }
        all_good &= result == "success";
        let mut outputs = serde_json::Map::new();
        if let Some(source) = of.iter().find(|j| j["call"] == n.as_str()).and_then(|j| j["source"].as_str()) {
            // Its workflow's outputs, from its jobs' (`jobs.<name>.outputs.<output>`).
            let theirs = of.iter().fold(serde_json::Map::new(), |mut theirs, j| {
                let k = j["job_key"].as_str().unwrap_or_default();
                let entry = theirs.entry(k.to_string()).or_insert_with(|| serde_json::json!({ "result": j["result"], "outputs": {} }));
                if j["result"] == "failure" { entry["result"] = "failure".into() }
                for (o, v) in j["outputs"].as_object().into_iter().flatten() { entry["outputs"][o] = v.clone(); }
                theirs
            });
            let values: serde_json::Map<String, serde_json::Value> = [("jobs".to_string(), serde_json::Value::Object(theirs))].into_iter().collect();
            let c = crate::expression::Contexts { values: &values, status: crate::expression::Status::Success };
            for (o, def) in called.get(source).and_then(crate::workflow::call_part).and_then(|p| p.get("outputs")).map(|o| o.pairs().to_vec()).unwrap_or_default() {
                let (Some(name), Some(value)) = (o.text(), def.get("value").and_then(|v| v.text())) else { continue };
                outputs.insert(name.to_string(), crate::expression::text(&read_text(value, &c).unwrap_or_default()).into());
            }
        } else {
            for j in &of { for (k, v) in j["outputs"].as_object().into_iter().flatten() { outputs.insert(k.clone(), v.clone()); } }
        }
        let name = call.and_then(|c| n.strip_prefix(&format!("{c}/"))).unwrap_or(n);
        needs.insert(name.to_string(), serde_json::json!({ "result": result, "outputs": outputs }));
    }
    (needs, status, all_good)
}

/// A run from a computer's event payload and inputs, at most (bytes).
pub const RUN_EVENT_BYTES: usize = 64 * 1024;

/// A run's event with its inputs, in KB, when it is more than a run takes (`RUN_EVENT_BYTES`); none when it fits.
pub fn event_over(event: &serde_json::Value, inputs: &serde_json::Value) -> Option<usize> {
    let bytes = event.to_string().len() + inputs.to_string().len();
    (bytes > RUN_EVENT_BYTES).then(|| bytes.div_ceil(1024))
}

/// A run from a computer's event, in its `github` context: its payload (`github.event`), and for a pull request its
/// branches (`head_ref`, `base_ref`), as GitHub gives them.
fn run_event(github: &mut serde_json::Value, run: &serde_json::Value) {
    // (Its record has one always, an object: see `create_run`.)
    github["event"] = run["event"].clone();
    if run["event_name"] == "pull_request" {
        github["head_ref"] = run["event"]["pull_request"]["head"]["ref"].as_str().unwrap_or_default().into();
        github["base_ref"] = run["event"]["pull_request"]["base"]["ref"].as_str().unwrap_or_default().into();
    }
}

/// A called workflow's inputs: each one's default, then what the caller gives (`with:`), read with the caller's
/// contexts, as the input's type says (boolean, number, string). One required and not given is refused.
fn call_inputs(part: Option<&crate::workflow::Node>, with: Option<&crate::workflow::Node>, c: &crate::expression::Contexts) -> std::result::Result<serde_json::Value, String> {
    // (Each input by its name: a key that is no name, a list or a map, names none.)
    let defs: Vec<(&str, &crate::workflow::Node)> = part.and_then(|p| p.get("inputs")).map(|d| d.pairs()).unwrap_or_default().iter().filter_map(|(k, d)| Some((k.text()?, d))).collect();
    let kind = |name: &str| defs.iter().find(|(n, _)| *n == name).and_then(|(_, d)| d.get("type")).and_then(|t| t.text()).unwrap_or("string").to_string();
    let typed = |v: serde_json::Value, kind: &str| match (kind, &v) {
        ("boolean", serde_json::Value::String(s)) => serde_json::Value::Bool(s == "true"),
        ("number", serde_json::Value::String(s)) => s.trim().parse::<f64>().map(|f| serde_json::json!(f)).unwrap_or(v),
        ("string", v2) if !v2.is_string() => crate::expression::text(v2).into(),
        _ => v,
    };
    let mut inputs = serde_json::Map::new();
    for (name, d) in &defs {
        if let Some(def) = d.get("default").and_then(|n| n.text()) { inputs.insert(name.to_string(), typed(read_text(def, c)?, &kind(name))); }
    }
    for (k, v) in with.map(|w| w.pairs().to_vec()).unwrap_or_default() {
        let (Some(name), Some(text)) = (k.text(), v.text()) else { continue };
        inputs.insert(name.to_string(), typed(read_text(text, c)?, &kind(name)));
    }
    for (name, d) in &defs {
        if d.get("required").and_then(|r| r.text()) == Some("true") && !inputs.contains_key(*name) { return Err(format!("the called workflow's input {name} is required, and not given")) }
    }
    Ok(serde_json::Value::Object(inputs))
}

#[derive(Clone, Copy)]
pub struct ControlPlane<'a> {
    pub store: &'a dyn Store,
    pub http: &'a dyn Http,
    pub clock: &'a dyn Clock,
    pub timer: &'a dyn Timer,
    pub config: &'a Config,
    pub cache: &'a Cache,
    /// The runtime's own containers, when it has them.
    pub containers: Option<&'a dyn Containers>,
}

/// A key that only reads, from the name and value it is stored under (`READ_KEY_<expires, unix seconds>_<NAME>`, the
/// key's SHA-256): when it expires (ms), its name, the hash. A removed one (emptied, where a store keeps names) is none.
/// A key that may also start runs from a computer says so after the hash, `<hash>:runs` (see `RunKey`), and is kept
/// whole.
pub fn read_key(name: &str, value: &str) -> Option<(u64, String, String)> {
    let (until, key_name) = name.strip_prefix("READ_KEY_")?.split_once('_')?;
    let (hash, more) = value.split_once(':').unwrap_or((value, ""));
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) { return None }
    if !more.is_empty() && RunKey::of(more).is_none() { return None }
    Some((until.parse::<u64>().ok()? * 1000, key_name.to_string(), value.to_ascii_lowercase()))
}

/// A run key: a read key that may also start runs from a computer. It has no limits of its own: its jobs are any
/// job of this control plane's, within its limits (the largest machine, what may be spent in a month and a day).
#[derive(Clone, Debug, PartialEq)]
pub struct RunKey { pub name: String }

impl RunKey {
    /// From what is kept after the key's hash: `runs`.
    fn of(more: &str) -> Option<RunKey> { (more == "runs").then(|| RunKey { name: String::new() }) }
}

/// A run's job with its secrets taken out of what is kept of its message (its variables marked secret, its masks):
/// once it has ended, nothing of them is kept.
fn forget_secrets(handed: &mut crate::runner_service::HandedJob) {
    // (Its variables are an object, as `job_message` makes them.)
    let vars: serde_json::Map<String, serde_json::Value> = serde_json::from_value(handed.message["variables"].take()).unwrap_or_default();
    handed.message["variables"] = vars.into_iter().filter(|(_, v)| v["isSecret"] != true).collect();
    handed.message["mask"] = serde_json::json!([]);
}

/// The job message in a runner's own log (`_diag/Worker_*.log`: "Job message:", then the message as JSON).
pub fn worker_message(log: &[u8]) -> Option<serde_json::Value> {
    let at = log.windows(12).position(|w| w == b"Job message:")?;
    let from = at + log[at..].iter().position(|b| *b == b'{')?;
    // (From a `{` there is always something to read: a value, or why it is none.)
    serde_json::Deserializer::from_slice(&log[from..]).into_iter::<serde_json::Value>().next().and_then(std::result::Result::ok)
}

/// Each step's shape in a job message, in its order: its id, whether it runs in the background, its parallel group,
/// and for a step that waits for or cancels others, which (`wait`, `wait-all`, `cancel`; a parallel group's own step
/// is a `wait` with the group's id).
pub fn step_shape(message: &serde_json::Value) -> Vec<serde_json::Value> {
    message["steps"].as_array().into_iter().flatten().map(|s| {
        let control = (s["type"] == "backgroundStepControl").then(|| s["controlType"].clone());
        serde_json::json!({ "id": s["contextName"].as_str().or(s["name"].as_str()), "bg": s["background"] == true, "group": s["parallelGroupId"], "control": control, "targets": s["stepIds"] })
    }).collect()
}

/// What a request with a key this control plane does not take is answered: the key expired or was replaced, or the
/// SuperCI that sent it is of another version than the control plane (which may read its keys by other names).
pub const KEY_REFUSED: &str = "This control plane does not take this key: it has expired or was replaced, or this SuperCI is of another version than the control plane. Update SuperCI on your computer (npx @superci/cli@latest), or sign in again to hand it a new key";

fn nothing_here() -> Response {
    Response::text(404, "SuperCI plane: nothing here (set up and changed from the SuperCI dashboard on your machine)")
}

fn origin(url: &str) -> String {
    url::Url::parse(url).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
}

/// How a GitLab job ended, in the words GitHub's jobs say it (`success`, `failure`, `cancelled`).
fn gitlab_conclusion(status: &str) -> &'static str { match status { "success" => "success", "canceled" => "cancelled", _ => "failure" } }

/// The role the dashboard makes in an AWS account for a control plane (`connect_runners`).
pub fn role_arn(account_id: &str, plane_id: &str) -> String {
    format!("arn:aws:iam::{account_id}:role/superci-plane-{plane_id}")
}

impl<'a> ControlPlane<'a> {
    /// Its own address, as machines, GitHub and AWS reach it: as set (`Config::public_url`), else the host this request
    /// came to.
    pub(crate) fn address(&self, url: &str) -> String { self.config.public_url.as_deref().map_or_else(|| origin(url), |u| u.trim_end_matches('/').to_string()) }

    /// The control plane's signing key: made once, kept in its storage; only the public half is ever served.
    async fn identity(&self) -> Result<Identity> {
        if let Some(i) = get_json::<Identity>(self.store, "identity").await? { return Ok(i); }
        let i = Identity { signing: SigningKeyStore::generate() };
        put_json(self.store, "identity", &i).await?;
        Ok(i)
    }

    pub async fn handle(&self, req: Request) -> Response {
        // (Each request reads the live jobs afresh: see `Cache::live`.)
        // (Those of a store that others write too. Moved in or out, it is written past them.)
        let anew = !self.cache.alone.get() || req.url.contains("/move/");
        if anew { *self.cache.live.borrow_mut() = None }
        // (The status and a write of settings see one just made; the rest a read of the last ten seconds.)
        let fresh = url::Url::parse(&req.url).is_ok_and(|u| ["/status", "/settings"].contains(&u.path()));
        let answered = match self.settled(fresh).await {
            Ok(Some(config)) => ControlPlane { config: &config, ..*self }.route(req).await,
            Ok(None) => self.route(req).await,
            Err(e) => Err(e),
        };
        if anew { *self.cache.live.borrow_mut() = None }
        match answered {
            Ok(r) => r,
            Err(e) => Response::text(500, &e.chars().take(300).collect::<String>()),
        }
    }

    /// Its settings as the control plane keeps them (see `SETTINGS`): its configuration with them, or none where it
    /// keeps none yet (its cloud's own settings stand). Read again after ten seconds, or now when `fresh`. A cloud copy
    /// an older SuperCI wrote is taken first (see `Stored::taken`).
    async fn settled(&self, fresh: bool) -> Result<Option<Config>> {
        let now = self.clock.now_ms();
        let kept = self.cache.settings.borrow().clone().filter(|(at, _)| !fresh && now.saturating_sub(*at) < SETTINGS_READ_MS);
        let stored = match kept {
            Some((_, stored)) => stored,
            None => {
                let raw = self.store.get(SETTINGS).await?;
                let stored = match raw { Some(raw) => Some(self.take_cloud_copy(raw).await?), None => None };
                *self.cache.settings.borrow_mut() = Some((now, stored.clone()));
                stored
            }
        };
        let Some(stored) = stored else { return Ok(None) };
        Ok(Some(Config { routing: stored.routing, launchers: stored.launchers, records: stored.records, ..self.config.clone() }))
    }

    /// The queue today's settings are, before any queue is kept (see `Config::queues`).
    fn standard_of(&self, stored: &Stored) -> Queue { standard_queue(&stored.routing, &self.config.machine) }

    /// Its cloud's own copy of the settings (as this instance read it): a fingerprint.
    fn cloud_copy(&self) -> String { crate::crypto::sha256_hex(crate::io::json(&(&self.config.routing, &self.config.launchers)).as_bytes()) }

    /// Its cloud's own copy of the settings, as the changes see them (see `Stored::copy`).
    fn cloud_doc(&self) -> serde_json::Value { serde_json::json!({ "routing": self.config.routing, "launchers": self.config.launchers }) }

    /// The record, with its cloud's copy taken over it when an older SuperCI wrote that copy (one not taken before,
    /// nor in the last minute: see `Stored::taken`). Lost to another write at the same moment: the record as it was
    /// read, for the ten seconds until it is read again.
    async fn take_cloud_copy(&self, raw: String) -> Result<Stored> {
        let read: Stored = serde_json::from_str(&raw).map_err(|e| format!("{SETTINGS}: {e}"))?;
        let mut stored = read.clone();
        let (copy, now) = (self.cloud_copy(), self.clock.now_ms());
        let newest = stored.taken.last().is_some_and(|(f, _)| *f == copy);
        if newest || stored.taken.iter().any(|(f, at)| *f == copy && now.saturating_sub(*at) < SETTINGS_TAKEN_MS) {
            // (A record from before it kept the copy: the one it took last, kept now, for the next to be taken by its changes.)
            if !(newest && stored.copy.is_none()) { return Ok(read) }
            stored.copy = Some(self.cloud_doc());
            return Ok(if self.store.swap(SETTINGS, Some(&raw), crate::io::json(&stored)).await? { stored } else { read })
        }
        stored.version += 1;
        // What changed in the copy since the one taken last, over what the record has; whole where that is not known.
        let doc = self.cloud_doc();
        let mine = serde_json::json!({ "routing": stored.routing, "launchers": stored.launchers });
        let changed = stored.copy.as_ref().and_then(|before| crate::settings::apply(&mine, &crate::settings::diff(before, &doc, false)).ok()).and_then(|d| serde_json::from_value::<Document>(d).ok());
        let before = (stored.routing.clone(), stored.records.clone());
        (stored.routing, stored.launchers) = match changed { Some(d) => (d.routing, d.launchers), None => (self.config.routing.clone(), self.config.launchers.clone()) };
        // (An older SuperCI changes the order alone: the default queue follows it. Its copy knows no default queue.)
        if stored.routing.default_queue.is_none() { stored.routing.default_queue = before.0.default_queue.clone() }
        let default = stored.routing.default_queue.clone().unwrap_or_else(|| STANDARD.into());
        keep_default((&before.0, &before.1), &mut stored.routing, &mut stored.records, &default);
        stored.copy = Some(doc);
        stored.taken.push((copy, now));
        let n = stored.taken.len();
        stored.taken.drain(..n.saturating_sub(5));
        Ok(if self.store.swap(SETTINGS, Some(&raw), crate::io::json(&stored)).await? { stored } else { read })
    }

    /// The settings as they stand (kept, or its cloud's own where none are kept yet), their version (0: none kept),
    /// and the record as read. (One that is not settings was refused just before this: see `settled`.)
    async fn settings_now(&self) -> Result<(Stored, Option<String>)> {
        let raw = self.store.get(SETTINGS).await?;
        let stored = raw.as_deref().and_then(|r| serde_json::from_str(r).ok()).unwrap_or_else(|| Stored { version: 0, routing: self.config.routing.clone(), launchers: self.config.launchers.clone(), records: Records::default(), taken: vec![(self.cloud_copy(), self.clock.now_ms())], copy: Some(self.cloud_doc()), other: Default::default() });
        Ok((stored, raw))
    }

    /// A write of the settings (`POST /settings`, a computer's): `{ "changes": [...] }` (see `settings::Change`),
    /// applied to them as they are now. One whose field changed since it was shown is refused, with the others (409,
    /// each such field with what it holds now); a write lost to another at the same moment is made again over it.
    async fn write_settings(&self, req: &Request) -> Result<Response> {
        #[derive(Deserialize)]
        struct Asked { changes: Vec<crate::settings::Change> }
        let Ok(asked) = serde_json::from_slice::<Asked>(&req.body) else { return Ok(Response::text(400, "settings are written as { changes: [...] }")) };
        let connected = self.connected_places().await?;
        let mut tries = 0;
        loop {
            tries += 1;
            if tries > SETTINGS_TRIES { return Ok(Response::text(503, "the settings were being changed by others all along: try again")) }
            let (now, raw) = self.settings_now().await?;
            let doc = serde_json::json!({ "routing": now.routing, "launchers": now.launchers, "accounts": now.records.accounts, "runners": now.records.runners, "queues": now.records.queues });
            let changed = match crate::settings::apply(&doc, &asked.changes) {
                Ok(changed) => changed,
                Err(conflicts) => return Ok(Response::json(&serde_json::json!({ "error": "changed meanwhile", "conflicts": conflicts, "version": now.version })).with_status(409)),
            };
            let Ok(mut next) = serde_json::from_value::<Document>(changed) else { return Ok(Response::text(400, "those changes do not make settings SuperCI takes")) };
            if let Some(why) = records_refused(&next.records, &now.records) { return Ok(Response::text(400, &why)) }
            let standard = self.standard_of(&now);
            if let Some(why) = queues_refused((&now.routing, &now.records), &mut next.routing, &mut next.records, standard) { return Ok(Response::text(400, &why)) }
            // (A place the order had stays known, so one this change takes out stays out; an order set whole is the whole
            // order: a place connected that it leaves out is out.)
            let mut known = now.routing.clone();
            known.knowing();
            for k in known.known { if !next.routing.known.contains(&k) { next.routing.known.push(k) } }
            if asked.changes.iter().any(|c| matches!(c, crate::settings::Change::Set { path, .. } if path == &["routing", "order"] || path == &["routing"])) {
                for c in &connected { if !next.routing.known.contains(c) { next.routing.known.push(c.clone()) } }
            }
            // (A runner connected by this change, unless it says the order too: a CI brought here whole has its own.)
            if !asked.changes.iter().any(|c| matches!(c, crate::settings::Change::Set { path, .. } if path.first().is_some_and(|p| p == "routing"))) {
                let anew: Vec<String> = next.launchers.iter().map(|l| l.cloud.clone()).filter(|w| !now.launchers.iter().any(|b| b.cloud == *w)).collect();
                // (One the order had once is back in it at once, as its launcher is there; others as they are met, see
                // `save_connected`.)
                let again: Vec<String> = anew.iter().filter(|w| now.routing.known.contains(w)).cloned().collect();
                for w in &anew { next.routing.met_anew(w) }
                if let Some(order) = next.routing.with_connected(&again) {
                    next.routing.order = order;
                    let default = next.routing.default_queue.clone().unwrap_or_else(|| STANDARD.into());
                    keep_default((&now.routing, &now.records), &mut next.routing, &mut next.records, &default);
                }
                for r in next.records.runners.iter().filter(|r| !r.gone && !now.records.runners.iter().any(|b| b.name == r.name && !b.gone)) { next.routing.met_anew(&r.name) }
            }
            let next = Stored { version: now.version + 1, routing: next.routing, launchers: next.launchers, records: next.records, taken: now.taken, copy: now.copy, other: now.other };
            let written = crate::io::json(&next);
            if written.len() >= SETTINGS_MAX_BYTES { return Ok(Response::json(&serde_json::json!({ "error": "a setting longer than 60 kB" })).with_status(413)) }
            if self.store.swap(SETTINGS, raw.as_deref(), written.clone()).await? {
                let version = next.version;
                *self.cache.settings.borrow_mut() = Some((self.clock.now_ms(), Some(next)));
                return Ok(Response::json(&serde_json::json!({ "version": version })))
            }
        }
    }

    async fn route(&self, req: Request) -> Result<Response> {
        let url = url::Url::parse(&req.url).map_err(|e| e.to_string())?;
        let plane_url = self.address(&req.url);
        if self.cache.plane_url.borrow().as_deref() != Some(plane_url.as_str()) {
            if get_json::<String>(self.store, "plane_url").await?.as_deref() != Some(plane_url.as_str()) { put_json(self.store, "plane_url", &plane_url).await? }
            *self.cache.plane_url.borrow_mut() = Some(plane_url.clone());
        }
        // A device key in use: noted (ten minutes apart at most), for whoever looks after the CI to see.
        if let Some(name) = self.device_key_name(&req) { let _ = self.note_key(&name, None).await; }
        // Who asks, and whether they may (see `people`): decided here for every route there is, and for one there is not.
        let who = match people::need(&req.method, url.path()) {
            None => return Ok(self.not_taken(&req)),
            Some(Need::Nobody) => Asker::nobody(),
            Some(need) => match self.asker(&req).await? {
                Ok(who) if who.may(need) => who,
                Ok(who) if who.key.is_none() && matches!(who.by, By::Read | By::Run) => return Ok(self.not_taken(&req)),
                Ok(who) => return Ok(Response::json(&serde_json::json!({ "error": who.refused(need) })).with_status(403)),
                Err(said) => return Ok(said),
            },
        };
        let now = self.clock.now_ms();
        match (req.method.as_str(), url.path()) {
            ("GET", "/.well-known/openid-configuration") => Ok(Response::json(&serde_json::json!({
                "issuer": plane_url, "jwks_uri": format!("{plane_url}/.well-known/jwks.json"), "response_types_supported": ["id_token"],
                "subject_types_supported": ["public"], "id_token_signing_alg_values_supported": ["ES256"], "claims_supported": ["sub", "aud", "iss", "exp", "iat"] }))),
            ("GET", "/.well-known/jwks.json") => Ok(Response::json(&serde_json::json!({ "keys": [self.identity().await?.signing.public_jwk()?] }))),
            ("GET", "/health") => {
                let aws = self.aws_connection().await?.is_some_and(|a| a.connected);
                // (Runners: a cloud's, your own computers' or a runner service's row in an order: each can take a job.)
                let runners = aws || !self.config.launchers.is_empty() || !self.config.sandbox_keys.is_empty() || self.own_containers() || !self.computer_runners().is_empty() || self.label_rows_on();
                let moved_to = get_json::<String>(self.store, "moved_to").await?;
                let mut health = serde_json::json!({ "plane": self.config.plane_id, "label": self.config.label, "version": self.config.version, "build": BUILD, "github": self.config.app.is_some(), "gitlab": self.config.gitlabs().next().is_some(), "gitea": self.config.giteas().next().is_some(), "installed": self.installed().await, "aws": aws, "runners": runners });
                // Moved: another control plane took over (the dashboard shows it as not in use). Standby: taking over,
                // not yet in use.
                if let Some(to) = moved_to { health["moved_to"] = to.into() }
                if self.store.get("standby").await?.is_some() { health["standby"] = true.into() }
                Ok(Response::json(&health))
            }
            ("GET", "/status") => self.status(&req, &who).await,
            ("GET", "/update") => Ok(Response::json(&crate::updates::stands(self.config))),
            ("POST", "/update") => Ok(crate::updates::begins(self.config, &req.body)),
            // The devices that look after this CI, each with its key (which says what it is called once).
            ("POST", "/settings") => self.write_settings(&req).await,
            ("POST", "/keys/hello") => {
                let device: String = serde_json::from_slice::<serde_json::Value>(&req.body).ok().and_then(|b| b["device"].as_str().map(str::to_string)).unwrap_or_default()
                    .chars().filter(|c| !c.is_control()).take(64).collect();
                let Some(name) = self.device_key_name(&req) else { return Ok(nothing_here()) };
                self.note_key(&name, Some(device.trim())).await?;
                // (In JSON, as every change asked with a device's key is answered: what the dashboard reads.)
                Ok(Response::json(&serde_json::json!({ "ok": true })))
            }
            ("GET", "/keys") => self.keys(&who).await,
            // The CI's people (see `people`): who they are, who comes in by themselves, their keys and computers, and what
            // was changed by whom.
            ("GET", "/me") => Ok(Response::json(&people::me(&who, &self.called(&who).await))),
            ("GET", "/people") => Ok(Response::json(&serde_json::json!({ "people": people::listed(self.store).await?.iter().map(people::shown).collect::<Vec<_>>(), "access": people::access(self.store).await?, "where": people::WHERE, "now_ms": now }))),
            ("POST", "/people/seen") => people::seen(self.store, now, &req.body).await,
            ("POST", "/people/access") => people::set_access(self.store, now, &req.body, &who).await,
            ("POST", "/people") => people::set(self.store, now, &req.body, &who).await,
            ("DELETE", p) if p.starts_with("/people/") => people::remove(self.store, now, &p["/people/".len()..], &who).await,
            ("POST", "/keys") => people::make_key(self.store, now, &req.body, &who).await,
            ("DELETE", p) if p.starts_with("/keys/") => people::end_key(self.store, &p["/keys/".len()..], &who).await,
            ("POST", "/join") => people::join(self.store, now, &req.body, &req.network(), req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default(), crate::keeps::nobody_yet(self.config)).await,
            ("GET", "/signin") => Ok(crate::signin::ways(self.config)),
            ("GET", crate::signin::DONE) => crate::signin::done(self.config, self.store, self.http, now, &plane_url, &url.query_pairs().into_owned().collect(), req.header("cookie").unwrap_or_default()).await,
            ("GET", p) if p.starts_with("/signin/") => crate::signin::goes(self.config, self.store, now, &plane_url, &p["/signin/".len()..], &url.query_pairs().into_owned().collect(), &req.network()).await,
            ("POST", "/signin/key") => crate::signin::key(self.config, self.store, now, &req.body).await,
            ("POST", "/join/poll") => people::poll(self.store, now, &req.body).await,
            ("POST", "/join/approve") => people::approve(self.store, now, &req.body, &who).await,
            // Your own computers: joined by a code a person approves, then asking with their host keys.
            ("POST", "/hosts/join") => crate::hosts::join(self.store, self.clock.now_ms(), &req.body, &req.network()).await,
            ("POST", "/hosts/join/poll") => crate::hosts::poll(self.store, self.clock.now_ms(), &req.body).await,
            ("POST", "/hosts/approve") => crate::hosts::approve(self.store, now, &req.body, who.word(), &self.computer_runners()).await,
            ("POST", "/hosts/leave") => crate::hosts::leave(self.store, self.clock.now_ms(), req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default()).await,
            ("POST", "/hosts/hello") => self.host_hello(&req).await,
            // Its own stopped jobs, run again from the Mac that has their Xcode now.
            ("POST", "/hosts/xcodes/again") => match crate::hosts::of_key(self.store, req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default()).await? {
                Some(h) => self.xcode_again(&req, Some(&h.id)).await,
                None => Ok(Response::json(&serde_json::json!({ "error": "This key is not one of this CI's computers" })).with_status(401)),
            },
            // The jobs stopped for want of an Xcode, run again (which those are: `/images`).
            ("POST", "/xcodes/again") => self.xcode_again(&req, None).await,
            ("GET", "/hosts") => {
                let live: Vec<Job> = self.live_jobs().await?.into_iter().map(|(_, j)| j).collect();
                let waits = crate::hosts::waiting_for_off(live.iter().filter_map(|j| j.error.clone()));
                let skips = self.skips(&crate::hosts::all(self.store).await?, &live).await.unwrap_or_default();
                crate::hosts::list(self.store, self.clock.now_ms(), waits, skips).await
            }
            // (`/hosts/ID/clear`: no other route is left under it, see `people::need`.)
            ("POST", p) if p.starts_with("/hosts/") => crate::hosts::clear(self.store, now, p["/hosts/".len()..].trim_end_matches("/clear"), who.word()).await,
            ("DELETE", p) if p.starts_with("/hosts/") => crate::hosts::delete(self.store, now, &p["/hosts/".len()..], who.word()).await,
            ("GET", "/secrets") => self.secrets().await,
            // The settings it keeps itself, where it does, and the first computer there is (see `keeps`).
            ("GET", "/config") => crate::keeps::names(self.config).await,
            ("POST", "/config") => crate::keeps::change(self.config, now, &req.body, &who).await,
            ("POST", "/join/code") => crate::keeps::join(self.config, self.store, now, &req.body).await,
            // Moved: events that still arrive here (sent just before the switch) go on to the new control plane.
            ("POST", "/webhook") => match self.forward(&req, "/webhook").await? { Some(r) => Ok(r), None => self.webhook(&req, &plane_url).await },
            ("POST", "/gitlab/webhook") => match self.forward(&req, "/gitlab/webhook").await? { Some(r) => Ok(r), None => self.gitlab_webhook(&req, &plane_url).await },
            ("POST", "/gitea/webhook") => match self.forward(&req, "/gitea/webhook").await? { Some(r) => Ok(r), None => self.gitea_webhook(&req, &plane_url).await },
            ("POST", "/gitea/check") => self.gitea_check(&url).await,
            ("GET", "/gitea/repos") => self.gitea_repos_listed(&url, &plane_url).await,
            ("POST", "/gitea/repos") => self.gitea_repos_set(&req, &plane_url).await,
            ("POST", "/aws/callback") => self.aws_callback(&req, &plane_url).await,
            // A spot machine saying AWS is taking it back, or a Modal Function started again after Modal preempted it
            // (only it has its job's link).
            ("POST", "/interrupted") => {
                let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
                // The job its machine is on now: a GitHub runner may have taken another than the one it was started
                // for (found by the runner's name); a GitLab machine's record is its own.
                let found = match q.get("gl") {
                    Some(id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') => get_json::<Job>(self.store, &format!("job:gl{id}")).await?,
                    Some(_) => None,
                    None if q.contains_key("gt") => self.gitea_machine(&q).await?,
                    None => self.by_runner(q.get("runner").map(String::as_str)).await?,
                };
                let Some(mut j) = found else { return Ok(nothing_here()) };
                if !j.notice.as_deref().is_some_and(|n| n.len() >= 16 && q.get("t").is_some_and(|t| safe_eq(t.as_bytes(), n.as_bytes()))) { return Ok(nothing_here()) }
                if !j.interrupted && active(&j) {
                    j.interrupted = true;
                    self.keep(&job_key(&j), &j).await?;
                    // The pool that took it back is asked last for a while (it is short of machines now), and said
                    // with the note of it, by its account, which `spot_out` goes by.
                    let mut pool = String::new();
                    if let (Some(region), Some(kind), Some(zone)) = (&j.region, &j.machine_type, &j.zone) {
                        let account = self.config.records.account_of(&j.cloud);
                        let _ = self.store.put(&pool_key(account, region, kind, zone), self.clock.now_ms().to_string()).await;
                        pool = format!(":{account}:{region}:{kind}:{zone}");
                    }
                    // One record each (two machines may say so at once), read by `spot_out`; Modal's apart (kept for
                    // the month's count, see `preempted`), so they never keep jobs off AWS's spot machines.
                    let now = self.clock.now_ms();
                    let note = if self.config.records.provider_of(&j.cloud) == "modal" { PREEMPTED } else { "spot:interrupted:" };
                    put_json(self.store, &format!("{note}{now}:{}{pool}", j.job_id), &now).await?;
                    // A preempted Function's runner is gone and says nothing more; GitHub notices by itself, but a
                    // run from a computer has only this control plane to: over now, and started again by its run.
                    if note == PREEMPTED && j.provider == "local" {
                        let (lost, again) = lost_said("modal");
                        j.state = "failed".into();
                        j.error = Some(format!("{lost}; SuperCI starts the job again by itself, {again}"));
                        j.ended_ms.get_or_insert(now);
                        self.keep(&job_key(&j), &j).await?;
                        self.timer.wake_in(1_000).await?;
                    }
                }
                // What the machine runs with this answer: the reason, in the job's own log on GitHub, where it is
                // otherwise only "The runner has received a shutdown signal" (a GitHub job: GitLab's says its own).
                let said = if !j.gitlab.is_empty() || q.contains_key("gl") || j.on_gitea() || self.config.records.provider_of(&j.cloud) == "modal" { String::new() } else {
                    let again = self.again_said(&j).await;
                    aws::reclaim_said(&if j.provider == "local" { format!("SuperCI starts the job again by itself at once, {again}.") } else { format!("SuperCI runs the job again by itself, {again}, once its run has finished.") })
                };
                Ok(Response::new(200, "text/x-shellscript", said))
            }
            // A machine saying how its own start went (see `MachineStart`): with its link, and only what it may say.
            ("POST", "/hello") => {
                let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
                let found = match q.get("gl") {
                    Some(id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') => get_json::<Job>(self.store, &format!("job:gl{id}")).await?,
                    Some(_) => None,
                    None if q.contains_key("gt") => self.gitea_machine(&q).await?,
                    None => self.by_runner(q.get("runner").map(String::as_str)).await?,
                };
                let Some(j) = found else { return Ok(nothing_here()) };
                if !j.hello.as_deref().is_some_and(|n| n.len() >= 16 && q.get("t").is_some_and(|t| safe_eq(t.as_bytes(), n.as_bytes()))) { return Ok(nothing_here()) }
                // (Times near now only: a machine's clock is set by AWS before its script runs.)
                let now = self.clock.now_ms();
                let ms = |k: &str| q.get(k).and_then(|v| v.parse::<u64>().ok()).filter(|t| t.abs_diff(now) < 3_600_000);
                // What its runner wrote of a step so far (a page of its log, from `at` on), kept for its page here.
                if let Some(file) = q.get("live").filter(|f| f.len() <= 120 && f.ends_with(".log") && f.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))) {
                    let at = q.get("at").and_then(|a| a.parse::<u64>().ok()).unwrap_or(0);
                    let id = job_key(&j).trim_start_matches("job:").to_string();
                    if !req.body.is_empty() && req.body.len() <= 4_000_000 { self.keep_live(&id, file, at, &req.body, &plane_url, now).await? }
                    // (Its machine sends every two seconds while someone reads it, else every ten: see `aws::with_hello`.)
                    return Ok(Response::text(200, if self.is_watched(&j, &id, now).await { "watched" } else { "ok" }))
                }
                // The job message its runner was handed (the start of the runner's own log has it): its steps' shape.
                if q.get("worker").is_some() {
                    if let Some(shape) = worker_message(&req.body).map(|m| step_shape(&m)).filter(|s| !s.is_empty()) {
                        self.store.put_until(&format!("shape:{}", job_key(&j).trim_start_matches("job:")), crate::io::json(&shape), now + JOB_KEPT_MS).await?;
                    }
                    return Ok(Response::text(200, "ok"))
                }
                let key = format!("hello:{}", job_key(&j).trim_start_matches("job:"));
                let mut said = get_json::<MachineStart>(self.store, &key).await?.unwrap_or_default();
                if let Some(script) = ms("script") { said.script_ms = script; said.boot_s = q.get("boot").and_then(|b| b.parse::<f64>().ok()).filter(|b| (0.0..3600.0).contains(b)).unwrap_or_default() }
                said.read_ms = ms("read").or(said.read_ms);
                said.ready_ms = ms("ready").or(said.ready_ms);
                said.listening_ms = ms("listening").or(said.listening_ms);
                said.github_wait_s = q.get("gh").and_then(|v| v.parse::<u64>().ok()).filter(|s| (1..=60).contains(s)).or(said.github_wait_s);
                // (Text only, and so much of it: lines of a log, each cut where a page would cut it.)
                if q.get("log").is_some_and(|l| l == "runner") && !req.body.is_empty() {
                    let text: String = String::from_utf8_lossy(&req.body).chars().filter(|c| *c == '\n' || (!c.is_control() && *c != '\u{fffd}')).take(16_000).collect();
                    said.log = Some(text.lines().map(|l| l.chars().take(300).collect::<String>()).collect::<Vec<_>>().join("\n")).filter(|t| !t.trim().is_empty());
                }
                self.store.put_until(&key, crate::io::json(&said), now + JOB_KEPT_MS).await?;
                Ok(Response::text(200, "ok"))
            }
            // GitLab's projects, for the dashboard: which send their jobs here; switching one on or off; after the
            // connection changes, every webhook here gets the new secret.
            ("GET", "/job/log") => self.job_log(&url).await,
            // One job or run by its id, and pages of jobs and runs by a filter: those no longer among the newest too,
            // which the status holds.
            ("GET", "/job") => self.job_kept(&url).await,
            ("GET", "/jobs") => self.jobs_listed(&url).await,
            ("GET", "/runs") => self.runs_listed(&url).await,
            ("GET", "/workflows") => self.workflows_listed().await,
            ("GET", "/workflows/past") => self.past_jobs(&url).await,
            ("GET", "/labels/check") => self.labels_checked(&url).await,
            ("POST", "/labels/ignore") => self.ignore_label(&req).await,
            ("GET", "/run") => self.run_kept(&url).await,
            // What GitHub says of the events it sent here lately, for whoever may read: whether each arrived, and (one
            // by its id) where it was sent and what was answered. To see why a job never got a machine.
            ("GET", "/github/deliveries") => {
                let id = url.query_pairs().find(|(k, _)| k == "id").and_then(|(_, v)| v.parse::<u64>().ok());
                let mut out = vec![];
                for app in self.config.apps() { out.push(serde_json::json!({ "app": app.slug, "deliveries": github::deliveries(self.http, app, id, self.clock.now_ms()).await.unwrap_or_else(|e| serde_json::json!({ "error": e })) })) }
                Ok(Response::json(&serde_json::Value::Array(out)))
            }
            ("GET", "/gitlab/projects") => {
                // Of one connection (`g`: its name; nothing: the first).
                let which = url.query_pairs().find(|(k, _)| k == "g").map(|(_, v)| v.into_owned()).unwrap_or_default();
                let Some(gl) = self.gitlab_by(&which) else { return Ok(Response::text(409, "GitLab is not connected")) };
                let list = gitlab::projects(self.http, gl, &format!("{plane_url}/gitlab/webhook")).await?;
                // The last GitLab event that arrived, so the dashboard can say whether webhooks reach here.
                let last = get_json::<u64>(self.store, &last_event_key(&gl.id)).await?;
                Ok(Response::json(&serde_json::json!({ "projects": list, "last_event_ms": last })))
            }
            ("POST", "/gitlab/projects") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
                let Some(gl) = self.gitlab_by(body["gitlab"].as_str().unwrap_or_default()) else { return Ok(Response::text(409, "GitLab is not connected")) };
                let hook = format!("{plane_url}/gitlab/webhook");
                let ids: Vec<(u64, bool)> = if body["refresh"] == true {
                    gitlab::sending(self.http, gl, &hook).await?.into_iter().map(|p| (p.id, true)).collect()
                } else if body["all_off"] == true {
                    gitlab::sending(self.http, gl, &hook).await?.into_iter().map(|p| (p.id, false)).collect()
                } else if body["all_on"] == true {
                    gitlab::projects(self.http, gl, &hook).await?.into_iter().filter(|p| !p.enabled).map(|p| (p.id, true)).collect()
                } else { vec![(body["id"].as_u64().ok_or("which project?")?, body["enabled"] == true)] };
                for (id, on) in &ids { gitlab::set_project(self.http, gl, *id, &hook, *on).await? }
                Ok(Response::json(&serde_json::json!({ "changed": ids.len() })))
            }
            // Moving to another control plane (see `move_out`, `move_in`, `claim`).
            ("POST", "/move/export") => self.move_out(&req).await,
            ("POST", "/move/import") => self.move_in(&req, &who).await,
            ("POST", "/move/claim") => self.claim(&req, &plane_url).await,
            ("POST", "/leave") => self.leave(&plane_url).await,
            ("POST", "/move/away") => {
                let to = serde_json::from_slice::<serde_json::Value>(&req.body).unwrap_or_default()["to"].as_str().unwrap_or_default().to_string();
                // (One on this computer too, in a debug build: the tests'.)
                if !(to.starts_with("https://") || crate::io::local_test_address(&to)) { return Ok(Response::text(400, "where to?")) }
                put_json(self.store, "moved_to", &to).await?;
                Ok(Response::json(&serde_json::json!({ "moved_to": to })))
            }
            // The public repositories the App is installed on, for the dashboard to allow them one by one, and its
            // private ones (with the public, where a runner service's carrier goes) (read again after five minutes).
            // `newest`: all of them but archived ones, the last pushed to first.
            ("GET", "/github/public-repos") => {
                if let Some((said, until)) = self.cache.public_repos.borrow().clone() { if before(now, until) { return Ok(Response::json(&said)) } }
                // (With no App yet there are none, which is an answer as any other: pages that show them are looked at before
                // GitHub is there. Not kept, as an App may come any moment.)
                // Each App by itself: one that GitHub no longer answers for (deleted there) does not hide the others'.
                let (mut repos, mut private, mut newest, mut failed) = (vec![], vec![], vec![], vec![]);
                for app in self.config.apps() {
                    let of_app: Result<Vec<serde_json::Value>> = async {
                        let mut out = vec![];
                        for i in github::installations(self.http, app, now).await? {
                            let token = self.installation_token(app, i.id).await?;
                            out.extend(github::pages(self.http, &app.api(), &token, "/installation/repositories?per_page=100", Some("repositories")).await?);
                        }
                        Ok(out)
                    }.await;
                    match of_app { Ok(r) => for x in r {
                        let (name, hidden) = (x["full_name"].as_str().unwrap_or_default().to_string(), x["private"] == true);
                        if x["archived"] != true { newest.push((x["pushed_at"].as_str().unwrap_or_default().to_string(), name.clone())) }
                        if hidden { private.push(name) } else { repos.push(name) }
                    }, Err(e) => failed.push(format!("{}: {}", app.owner, e.chars().take(200).collect::<String>())) }
                }
                if !failed.is_empty() && repos.len() + private.len() == 0 { return Err(failed.join("; ")) }
                repos.sort();
                private.sort();
                newest.sort_by(|a, b| b.0.cmp(&a.0));
                let newest: Vec<String> = newest.into_iter().map(|(_, r)| r).collect();
                let said = serde_json::json!({ "repos": repos, "private": private, "newest": newest, "failed": failed });
                if failed.is_empty() && self.config.app.is_some() { *self.cache.public_repos.borrow_mut() = Some((said.clone(), now + 300_000)) }
                Ok(Response::json(&said))
            }
            // The dashboard gave a cloud the permissions this version asks for: what it refused before is forgotten.
            // An organization removed: its App (one of the further ones) is uninstalled where it is installed. The
            // dashboard then drops its secret; the App itself is deleted on GitHub.
            ("POST", "/github/uninstall") => {
                let id = serde_json::from_slice::<serde_json::Value>(&req.body).unwrap_or_default()["app"].as_u64();
                let Some(app) = self.config.more_apps.iter().find(|a| Some(a.id) == id) else { return Ok(Response::text(404, "no such App here")) };
                // An App already deleted on GitHub has nothing left to uninstall: said, not an error (the dashboard
                // drops its secret either way).
                let (mut installations, mut error) = (0, None);
                match github::installations(self.http, app, now).await {
                    Ok(list) => for i in list { match github::delete_installation(self.http, app, i.id, now).await { Ok(()) => installations += 1, Err(e) => error = Some(e) } },
                    Err(e) => error = Some(e),
                }
                Ok(Response::json(&serde_json::json!({ "github_installations": installations, "error": error })))
            }
            // AWS runners removed (the dashboard deletes the role and network with the account's sign-in): the connection
            // is forgotten, so no job goes there; adding AWS again connects anew.
            // A further AWS account connected, with the role the dashboard made there with its sign-in.
            ("POST", "/aws/accounts") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
                let text = |k: &str| body[k].as_str().unwrap_or_default().to_string();
                let (name, account_id, region) = (text("name"), text("accountId"), text("region"));
                let regions: Vec<String> = body["regions"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_string)).collect();
                if !valid_word(&name) || name == "aws" || account_id.len() != 12 || !account_id.bytes().all(|b| b.is_ascii_digit()) || region.is_empty() { return Ok(Response::text(400, "unexpected account, word or region")) }
                let a = self.verify_aws(&plane_url, AwsConnection { role_arn: role_arn(&account_id, &self.config.plane_id), account_id, region, connected: false, error: None, name, regions }).await?;
                Ok(Response::json(&serde_json::json!({ "connected": a.connected, "error": a.error })))
            }
            ("POST", "/aws/forget") => {
                // (A further account's, by its word.)
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
                match body["account"].as_str().filter(|a| *a != "aws") {
                    Some(account) => self.store.delete(&format!("aws:connection:{account}")).await?,
                    None => self.store.delete("aws").await?,
                }
                self.cache.creds.borrow_mut().clear();
                self.cache.network.borrow_mut().clear();
                self.cache.image.borrow_mut().clear();
                Ok(Response::json(&serde_json::json!({ "aws": false })))
            }
            // A sandbox provider's key is about to go: this control plane's machines there are deleted while it still can
            // (after, nothing could: each would be billed until its time). One it could not delete is said.
            ("POST", "/sandboxes/stop") => {
                let word = serde_json::from_slice::<serde_json::Value>(&req.body).unwrap_or_default()["provider"].as_str().unwrap_or_default().to_string();
                let Some((s, k)) = self.config.sandbox_key(&word) else { return Ok(Response::text(404, "no key of that provider is kept here")) };
                let mine = format!("-{}-", self.config.plane_id);
                let machines = match s.machines(self.http, k).await { Ok(m) => m, Err(e) => return Ok(Response::json(&serde_json::json!({ "error": e })).with_status(502)) };
                let (mut stopped, mut left) = (0, 0);
                for m in machines.iter().filter(|m| m.name.as_deref().is_some_and(|n| n.contains(&mine))) {
                    if s.stop(self.http, k, &m.id).await.is_ok() { stopped += 1 } else { left += 1 }
                }
                // (And what its machines started from: another control plane with a key of the same account starts without.)
                if s == crate::sandboxes::Sandboxes::Gaara { let _ = crate::sandboxes::gaara_forgotten(self.http, k).await; }
                Ok(Response::json(&serde_json::json!({ "stopped": stopped, "left": left })))
            }
            ("POST", "/permissions/given") => {
                let cloud = serde_json::from_slice::<serde_json::Value>(&req.body).unwrap_or_default()["cloud"].as_str().unwrap_or_default().to_string();
                let mut cleared = 0;
                for (k, _) in self.store.list(&format!("denied:{cloud}:")).await? { self.store.delete(&k).await?; cleared += 1 }
                Ok(Response::json(&serde_json::json!({ "cleared": cleared })))
            }
            // Not now to what an App asks an account for anew (see `app_asks`).
            ("POST", "/permissions/later") => self.accept_later(&req.body).await,
            // Costs the dashboard read from a cloud's own metering (Cloudflare's usage analytics), kept with the jobs.
            // A cloud's bill for an account, read by a computer signed in there: only the figures come here, each with
            // when and from which device, for every computer of this CI to show.
            ("POST", "/bills") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
                let device = match self.device_key_name(&req) {
                    Some(name) => get_json::<serde_json::Value>(self.store, &format!("dkey:{name}")).await?.and_then(|k| k["device"].as_str().map(str::to_string)).unwrap_or_default(),
                    None => String::new(),
                };
                let mut bills: serde_json::Map<String, serde_json::Value> = get_json(self.store, BILLS).await?.unwrap_or_default();
                for (account, bill) in body["bills"].as_object().into_iter().flatten().filter(|(a, _)| valid_word(a)).take(BILLS_AT_ONCE) {
                    let figure = |name: &str| bill[name].as_f64().filter(|n| (0.0..1e9).contains(n));
                    let (Some(metered), Some(billed)) = (figure("metered"), figure("billed")) else { continue };
                    let mut kept = serde_json::json!({ "metered": metered, "billed": billed, "at_ms": self.clock.now_ms(), "device": device });
                    if let Some(superci) = figure("superci") { kept["superci"] = superci.into() }
                    bills.insert(account.clone(), kept);
                }
                put_json(self.store, BILLS, &bills).await?;
                Ok(Response::json(&serde_json::json!({ "ok": true })))
            }
            ("POST", "/costs") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
                let mut kept = 0;
                for (key, usd) in body["measured"].as_object().into_iter().flatten() {
                    let Some(usd) = usd.as_f64().filter(|u| (0.0..1000.0).contains(u)) else { continue };
                    if !key.starts_with("job:") { continue }
                    let Some(mut j) = get_json::<Job>(self.store, key).await? else { continue };
                    if self.config.records.provider_of(&j.cloud) != "cloudflare" || active(&j) { continue }
                    j.cost_usd = Some(usd);
                    j.cost_from = Some("measured".into());
                    self.keep(key, &j).await?;
                    kept += 1;
                }
                Ok(Response::json(&serde_json::json!({ "kept": kept })))
            }
            // Runs from a computer: the working tree in parts, a run, how it goes; and its runner's calls.
            ("POST", "/runs/tree") => self.tree_part(&url, &req, &plane_url).await,
            // A carrier's job on a vendor's machine, with GitHub's token for it: the runner configuration it carries.
            ("POST", "/carrier") => self.carrier_config(&req).await,
            ("GET", "/github/default-branch") => self.default_branch(&url).await,
            ("POST", "/runs") => self.create_run(&req, &plane_url, &who).await,
            // (`/runs/ID/cancel`, all that is left under it. A run key stops the runs a computer started, never a code host's.)
            ("POST", p) if p.starts_with("/runs/") => {
                self.cancel_run(p, &plane_url, who.by != By::Run).await
            }
            ("GET", p) if p.starts_with("/runs/") && p.ends_with("/artifacts") => self.run_artifacts(p, &url, &plane_url).await,
            ("GET", p) if p.starts_with("/runs/") && p.ends_with("/log") => self.run_log(p, &url).await,
            ("GET", p) if p.starts_with("/runs/") => self.run_status(p, &url).await,
            ("POST", "/runner-check") => self.runner_check(&req, &url).await,
            (_, p) if p.starts_with("/runner/") => self.for_runner(&req, &plane_url, &url).await,
            // A machine's `superci-cache` (with the link only it has), for a job's cache.
            ("POST", p) if p.starts_with("/cache/") && (p.ends_with("/layers-links") || p.ends_with("/layers-propose") || p.ends_with("/layers-uploaded") || p.ends_with("/layers-kept")) => self.layers_route(&plane_url, p, Some(&req)).await,
            // Its `superci-job`, for a job with an image of its own (see `image_route`).
            ("POST", p) if p.starts_with("/cache/") && p.rsplit('/').next().is_some_and(|w| w == "image" || w.starts_with("image-")) => self.image_route(&plane_url, p, Some(&req)).await,
            ("GET", p) if p.starts_with("/cache/") && p.ends_with("/image-program") => self.image_route(&plane_url, p, None).await,
            ("POST", p) if p.starts_with("/cache/") && p.ends_with("/ref") => self.ref_said(&req, p).await,
            ("POST", p) if p.starts_with("/cache/") => self.cache_route(&req, &plane_url, p).await,
            ("GET", p) if p.starts_with("/cache/") && p.ends_with("/program") => self.cache_program(&plane_url, p).await,
            // The cache's part of a Linux machine's start (its start-up script fetches it: AWS takes 16 KB of that); of a
            // macOS job's, its `hook` alone (see `aws::ref_hook`).
            ("GET", p) if p.starts_with("/cache/") && (p.ends_with("/cache") || p.ends_with("/hook")) => {
                let (token, what) = p.trim_start_matches("/cache/").split_once('/').unwrap_or_default();
                let Some(m) = cache::machine(self.store, token, self.clock.now_ms()).await? else { return Ok(nothing_here()) };
                // (A computer's job reaches its control plane through the computer's cache node.)
                let link = format!("{}/cache/{token}", if crate::hosts::is_cache_region(&m.region) { crate::hosts::CACHE_NODE } else { plane_url.as_str() });
                let (start, dir) = if what == "cache" { (aws::cache_script(&link), "/home/runner") } else { (String::new(), "/Users/runner/actions-runner") };
                // (The cache goes without it when it cannot be made.)
                let hook = self.ref_hook(&m, token, &link, dir).await.unwrap_or_default();
                Ok(Response::new(200, "text/x-shellscript", start + &hook))
            }
            // Its `superci-layers`: the script that switches Docker to it, the program, the index (and its links again).
            ("GET", p) if p.starts_with("/cache/") && (p.ends_with("/layers") || p.ends_with("/layers-program") || p.ends_with("/layers.json")) => self.layers_route(&plane_url, p, None).await,
            // The cache's entries (by repository, or one repository's), and taking some out.
            ("GET", "/caches") => self.caches(&url).await,
            ("GET", "/images") => {
                let hosts = crate::hosts::all(self.store).await?;
                let all = crate::all_images::all(self.store, &hosts).await?;
                let xcodes: std::collections::BTreeSet<&String> = hosts.iter().flat_map(|h| &h.room.xcodes).collect();
                // (The Macs that make images, each with its Xcodes; and those jobs ask for that one lacks, with what each holds up.)
                let macs: Vec<serde_json::Value> = hosts.iter().filter(|h| h.room.own_images.iter().any(|o| o.starts_with("macos-")))
                    .map(|h| serde_json::json!({ "id": h.id, "name": h.machine.name, "runner": h.runner, "on": h.on(self.clock.now_ms()), "xcodes": h.room.xcodes })).collect();
                Ok(Response::json(&serde_json::json!({ "images": crate::all_images::shown(&all), "xcodes": xcodes, "macs": macs, "wanted": self.xcodes_wanted(&hosts, None).await?, "behind": crate::hosts::behind(&hosts, self.clock.now_ms()), "now_ms": self.clock.now_ms() })))
            }
            ("POST", "/images/forget") => self.images_forget(&req, &plane_url).await,
            ("POST", "/caches/delete") => self.caches_delete(&req, &plane_url).await,
            _ => Ok(self.not_taken(&req)),
        }
    }

    /// Who asks (see `people`), or the answer to a request that says nobody this control plane takes.
    async fn asker(&self, req: &Request) -> Result<std::result::Result<Asker, Response>> {
        const OVER: &str = "This computer's key is not taken any more: it ended, or its person is no longer in this CI. To join again: superci join and the address of your team's dashboard";
        if let Some(who) = &self.config.asker { return Ok(Ok(who.clone())) }
        if self.dashboard(req) { return self.asks_for(req, Asker::device(&self.device_key_name(req).unwrap_or_default())).await }
        if self.reader(req) {
            let (runs, name) = match self.run_key(req) { Some(k) => (true, k.name), None => (false, String::new()) };
            return Ok(Ok(Asker { id: name.clone(), name, role: Role::Viewer, by: if runs { By::Run } else { By::Read }, key: None }))
        }
        let given = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default();
        let now = self.clock.now_ms();
        let Some((who, hash)) = people::with_key(self.store, now, given).await? else {
            return Ok(Err(if given.starts_with(people::DEVICE_KEY) { Response::text(401, OVER) } else { self.not_taken(req) }))
        };
        if self.a_while_since(&hash) { let _ = self.store.put_until(&format!("pseen:{hash}"), now.to_string(), now + 400 * 86_400_000).await; }
        if who.by == By::Device { return self.asks_for(req, who).await }
        if who.by == By::Person { self.is_here(&who.id).await }
        Ok(Ok(who))
    }

    /// Whether something is noted again, that a key was used or somebody was here: ten minutes apart at most.
    fn a_while_since(&self, what: &str) -> bool {
        let now = self.clock.now_ms();
        let due = self.cache.key_seen.borrow().get(what).is_none_or(|at| now.saturating_sub(*at) >= 600_000);
        if due { self.cache.key_seen.borrow_mut().insert(what.to_string(), now); }
        due
    }

    async fn is_here(&self, id: &str) { if self.a_while_since(id) { let _ = people::here(self.store, self.clock.now_ms(), id).await; } }

    /// Whom a computer signed in to the CI's cloud, or the team's dashboard, asks for: a person (`people::AS`), else itself.
    async fn asks_for(&self, req: &Request, itself: Asker) -> Result<std::result::Result<Asker, Response>> {
        let Some(id) = req.header(people::AS) else { return Ok(Ok(itself)) };
        let known = people::person(self.store, id).await?.and_then(|p| p.role.map(|role| Asker::person(&p, role)));
        if known.is_some() { self.is_here(id).await }
        Ok(known.ok_or_else(|| Response::json(&serde_json::json!({ "error": "They are not one of this CI's people." })).with_status(403)))
    }

    /// What whoever asks is called where others read it: a person's name, or what a computer signed in to the CI's cloud
    /// calls itself.
    async fn called(&self, who: &Asker) -> String {
        if !who.name.is_empty() { return who.name.clone() }
        let device = get_json::<serde_json::Value>(self.store, &format!("dkey:{}", who.id)).await.ok().flatten().and_then(|v| v["device"].as_str().map(str::to_string));
        device.filter(|d| !d.is_empty()).unwrap_or_else(|| "A computer signed in to its cloud".into())
    }

    /// What is not answered for the key a request came with: a key this control plane does not take, said as that (a
    /// SuperCI older or newer than it, or a key replaced since), never as nothing being here; a read or run key it
    /// takes, asking for what only a device's key may, said as that; with no key, nothing here.
    fn not_taken(&self, req: &Request) -> Response {
        // (A computer signed in to the CI's cloud may all there is: this there is not.)
        if self.dashboard(req) { return nothing_here() }
        // (A run key is a read key too: `reader` takes it.)
        if self.reader(req) { return Response::text(403, "This key reads (a run key also starts runs from a computer): what was asked needs a device's key, from the SuperCI dashboard's computer") }
        if req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|k| k.len() >= 16) {
            // (On a server of somebody's own no cloud's sign-in hands it another: a code printed there does.)
            let why = if self.config.keeps.is_some() { format!("This control plane does not take this computer's key: it ended, or was taken away. On its server, `{}` prints a code, which lets this computer in again: superci join {} --code=CODE", crate::keeps::CODE, self.address(&req.url)) } else { KEY_REFUSED.to_string() };
            return Response::text(401, &format!("{why} (SuperCI {VERSION})"))
        }
        nothing_here()
    }

    /// An event for the control plane this one moved to, passed on as it came (its signature still holds there); none
    /// when this one has not moved.
    async fn forward(&self, req: &Request, path: &str) -> Result<Option<Response>> {
        let Some(to) = get_json::<String>(self.store, "moved_to").await? else { return Ok(None) };
        // Only events that really come from GitHub or GitLab (as here before the move).
        let genuine = if path == "/webhook" { self.config.apps().any(|a| verify_hub_signature(&a.webhook_secret, &req.body, req.header("x-hub-signature-256"))) }
            else if path == "/gitea/webhook" { self.gitea_signed(req).is_some() } else { self.gitlab_signed(req).is_some() };
        if !genuine { return Ok(Some(Response::text(401, "bad signature"))) }
        let out = req.headers.iter().filter(|(k, _)| k.starts_with("x-hub-") || k.starts_with("x-github-") || k.starts_with("x-gitlab-") || k.starts_with("x-gitea-") || k == "content-type" || k == "user-agent")
            .fold(Request::new("POST", &format!("{to}{path}")).with_body(req.body.clone()), |out, (k, v)| out.with_header(k, v));
        let r = self.http.send(out).await?;
        Ok(Some(Response::text(r.status, &r.body_text())))
    }

    /// Stopping SuperCI: GitLab's projects stop sending jobs here (their webhooks go) and the project runners it
    /// made are removed; GitHub's App is removed from where it is installed. What it did, for the dashboard.
    async fn leave(&self, plane_url: &str) -> Result<Response> {
        let now = self.clock.now_ms();
        let (mut projects, mut runners, mut installations) = (0, 0, 0);
        for gl in self.config.gitlabs() {
            let hook = format!("{plane_url}/gitlab/webhook");
            for p in gitlab::sending(self.http, gl, &hook).await? {
                gitlab::set_project(self.http, gl, p.id, &hook, false).await?;
                projects += 1;
            }
            // Its runners (each record says whose it is; ones from before there could be several: the first's).
            for (k, v) in self.store.list("glrunner:").await? {
                let v = serde_json::from_str::<serde_json::Value>(&v).unwrap_or_default();
                if v["gitlab"].as_str().unwrap_or_default() != gl.id { continue }
                if let Some(id) = v["id"].as_u64() { gitlab::delete_runner(self.http, gl, id).await?; runners += 1 }
                self.store.delete(&k).await?;
            }
        }
        let (gitea_repos, gitea_runners) = self.leave_gitea(plane_url).await?;
        // Each App by itself (one deleted on GitHub already does not keep the others installed); the SUPERCI variables
        // 0.22.0 wrote first, while it can (one it could not delete said, and the App let go of all the same).
        let (mut failed, mut variables) = (vec![], 0);
        for app in self.config.apps() {
            match github::installations(self.http, app, now).await {
                Ok(list) => for i in list {
                    match self.forget_label_maps(app, i.id).await { Ok(n) => variables += n, Err(e) => failed.push(format!("{}'s SUPERCI variables: {e}", app.owner)) }
                    match github::delete_installation(self.http, app, i.id, now).await { Ok(()) => installations += 1, Err(e) => failed.push(format!("{}: {e}", app.owner)) }
                },
                Err(e) => failed.push(format!("{}: {e}", app.owner)),
            }
        }
        Ok(Response::json(&serde_json::json!({ "gitlab_projects": projects, "gitlab_runners": runners, "gitea_repos": gitea_repos, "gitea_runners": gitea_runners, "github_installations": installations, "github_variables": variables, "github_failed": failed })))
    }

    /// Whether a request carries this control plane's one-time move token (set through the cloud's API), unused.
    async fn move_token_ok(&self, req: &Request) -> Result<bool> {
        let (Some(want), Some(given)) = (&self.config.move_token, req.header("x-move-token")) else { return Ok(false) };
        if want.len() < 16 || !safe_eq(given.as_bytes(), want.as_bytes()) { return Ok(false) }
        // Each token is taken once.
        self.store.put_if_absent(&format!("move_token_used:{}", sha256_hex(want.as_bytes())), "1".into()).await
    }

    /// Moving away, step one: everything another control plane needs to take over, for the dashboard to hand it there
    /// (the App with its key, GitLab, the order and the default machine; GitLab's project runners and history). Only
    /// with the one-time move token.
    async fn move_out(&self, req: &Request) -> Result<Response> {
        if !self.move_token_ok(req).await? { return Ok(Response::text(403, "no move token, or one used already")) }
        let records = |prefix: &'static str| async move { self.store.list(prefix).await };
        Ok(Response::json(&serde_json::json!({
            "app": self.config.app, "more_apps": self.config.more_apps, "gitlab": self.config.gitlab, "more_gitlabs": self.config.more_gitlabs, "giteas": self.config.giteas, "sandbox_keys": self.config.sandbox_keys.iter().map(|(s, k)| (s.secret(), k.clone())).collect::<BTreeMap<_, _>>(), "routing": self.config.routing, "machine": self.config.machine,
            // The secrets it keeps, as kept (the new control plane keeps them in its own cloud).
            "secrets": self.config.secrets.iter().map(|(n, s)| (n.clone(), serde_json::to_string(s).unwrap_or_default())).collect::<Vec<_>>(),
            // GitLab's project runners, the CI's people, and jobs that have finished (ones still running finish here).
            "state": records("glrunner:").await?.into_iter()
                .chain(records(gitea_jobs::RUNNERS).await?).chain(records(gitea_jobs::REPOS).await?)
                .chain(people::carried(self.store).await?)
                .chain(records("job:").await?.into_iter().filter(|(_, v)| serde_json::from_str::<Job>(v).is_ok_and(|j| ["done", "failed", "cancelled", "swept", "orphan"].contains(&j.state.as_str()))))
                .collect::<Vec<_>>(),
        })))
    }

    /// Moving here: the GitLab project runners and history of the control plane before (what is here already stays).
    /// (One that keeps its settings itself has no cloud whose owner a token could come from: a computer that looks after it
    /// says everything there is to say here, and this adds no more.)
    async fn move_in(&self, req: &Request, who: &Asker) -> Result<Response> {
        let looks_after = self.config.keeps.is_some() && who.by == By::Device;
        if !looks_after && !self.move_token_ok(req).await? { return Ok(Response::text(403, "no move token, or one used already")) }
        let body: serde_json::Value = serde_json::from_slice(&req.body).map_err(|e| e.to_string())?;
        let mut taken = 0;
        for pair in body["state"].as_array().into_iter().flatten() {
            let (Some(k), Some(v)) = (pair[0].as_str(), pair[1].as_str()) else { continue };
            if let Some(until) = people::carried_until(k, v) {
                // (Who is an Admin here already stays as they are here.)
                if until.is_none_or(|end| self.clock.now_ms() < end) && self.store.swap_until(k, None, v.to_string(), until).await? { taken += 1 }
                continue
            }
            if !(k.starts_with("glrunner:") || k.starts_with(gitea_jobs::RUNNERS) || k.starts_with(gitea_jobs::REPOS) || k.starts_with("job:")) { continue }
            // A job comes with its indexes and counted in its day's totals here (its count there is not this one's).
            let job = k.starts_with("job:").then(|| serde_json::from_str::<Job>(v).ok()).flatten();
            let Some(mut j) = job else { if self.store.put_if_absent(k, v.to_string()).await? { taken += 1 } continue };
            (j.counted_usd, j.counted_minutes) = (None, false);
            let add = self.counting(&mut j);
            if self.store.swap_until(k, None, crate::io::json(&j), Self::job_end(&j, self.clock.now_ms())).await? {
                self.indexes(k, &j, true, add).await?;
                taken += 1;
            }
        }
        // Not in use until the switch (`claim`).
        self.store.put("standby", "1".into()).await?;
        Ok(Response::json(&serde_json::json!({ "taken": taken })))
    }

    /// Moving here, the switch: GitHub's App sends its jobs here, and GitLab projects that sent theirs to the control
    /// plane before (`from`) send them here instead.
    async fn claim(&self, req: &Request, plane_url: &str) -> Result<Response> {
        let from = serde_json::from_slice::<serde_json::Value>(&req.body).unwrap_or_default()["from"].as_str().unwrap_or_default().trim_end_matches('/').to_string();
        let now = self.clock.now_ms();
        // Every App's webhook, each by itself; one that would not move is said (its organization's jobs still go to
        // the control plane before, which passes them on).
        let mut failed = vec![];
        for app in self.config.apps() {
            if let Err(e) = github::set_webhook_url(self.http, app, &format!("{plane_url}/webhook"), now).await { failed.push(format!("{}: {}", app.owner, e.chars().take(200).collect::<String>())) }
        }
        if !failed.is_empty() && failed.len() == self.config.apps().count() { return Err(failed.join("; ")) }
        let mut projects = 0;
        for gl in self.config.gitlabs().filter(|_| from.starts_with("https://")) {
            let (old, new) = (format!("{from}/gitlab/webhook"), format!("{plane_url}/gitlab/webhook"));
            for p in gitlab::sending(self.http, gl, &old).await? {
                gitlab::set_project(self.http, gl, p.id, &new, true).await?;
                gitlab::set_project(self.http, gl, p.id, &old, false).await?;
                projects += 1;
            }
        }
        let gitea_repos = if from.starts_with("https://") { self.claim_gitea(&from, plane_url).await? } else { 0 };
        // In use (again, when moving back to a control plane moved away from before).
        self.store.delete("moved_to").await?;
        self.store.delete("standby").await?;
        // GitHub can lose an event made in the seconds its App's address changes (seen: a job queued four seconds
        // after, never sent anywhere): for a while, jobs it did not tell of are looked for more often (`untold`).
        put_json(self.store, "claimed_at", &now).await?;
        self.timer.wake_in(60_000).await?;
        Ok(Response::json(&serde_json::json!({ "github": self.config.app.is_some(), "github_apps": self.config.apps().count(), "github_failed": failed, "gitlab_projects": projects, "gitea_repos": gitea_repos })))
    }

    /// The CI's runners of people's own computers (not deleted), by word.
    fn computer_runners(&self) -> Vec<String> {
        self.config.records.runners.iter().filter(|r| !r.gone && self.config.records.provider_of(&r.name) == crate::hosts::PROVIDER).map(|r| r.name.clone()).collect()
    }

    /// Whether a request carries a dashboard session's key that has not expired.
    /// The name of the dashboard key a request came with (`DEVICE_KEY_<expires>_<random>`), if it is one.
    fn device_key_name(&self, req: &Request) -> Option<String> {
        let given = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).filter(|g| g.len() >= 16)?;
        if !self.dashboard(req) { return None }
        self.config.device_key_names.iter().find(|(_, v)| safe_eq(given.as_bytes(), v.as_bytes())).map(|(n, _)| n.clone())
    }

    /// A device key's use, noted as its record (`dkey:<name>`: the device it is on, when it was first and last
    /// used), kept until a day after the key ends; at most every ten minutes, unless it says what its device is called.
    async fn note_key(&self, name: &str, device: Option<&str>) -> Result<()> {
        let now = self.clock.now_ms();
        if device.is_none() && self.cache.key_seen.borrow().get(name).is_some_and(|at| now.saturating_sub(*at) < 600_000) { return Ok(()) }
        self.cache.key_seen.borrow_mut().insert(name.to_string(), now);
        let at = format!("dkey:{name}");
        let mut v = get_json::<serde_json::Value>(self.store, &at).await?.unwrap_or_else(|| serde_json::json!({ "first_ms": now }));
        v["last_ms"] = now.into();
        if let Some(c) = device.filter(|c| !c.is_empty()) { v["device"] = c.into() }
        let until = name.strip_prefix("DEVICE_KEY_").and_then(|r| r.split('_').next()).and_then(|t| t.parse::<u64>().ok()).map(|t| t * 1000 + 86_400_000).unwrap_or(now + 31 * 86_400_000);
        self.store.put_until(&at, v.to_string(), until).await
    }

    /// Every key this CI takes: each device key (its dashboard: the device it is on, when it was made and last
    /// used, until when it lasts) and those that only read or start runs (read and run keys, made for coding agents and
    /// scripts), for an Admin; and people's own (`people`): everyone's for an Admin, else those of whoever asks.
    async fn keys(&self, who: &Asker) -> Result<Response> {
        let theirs = people::keys_of(self.store, self.clock.now_ms(), who).await?;
        if who.role < Role::Admin { return Ok(Response::json(&serde_json::json!({ "devices": [], "read": [], "people": theirs }))) }
        let mut devices = vec![];
        for (name, _) in &self.config.device_key_names {
            let until = name.strip_prefix("DEVICE_KEY_").and_then(|r| r.split('_').next()).and_then(|t| t.parse::<u64>().ok()).map(|t| t * 1000);
            let seen = get_json::<serde_json::Value>(self.store, &format!("dkey:{name}")).await?.unwrap_or_default();
            devices.push(serde_json::json!({ "name": name, "until_ms": until, "device": seen["device"], "first_ms": seen["first_ms"], "last_ms": seen["last_ms"] }));
        }
        let read: Vec<serde_json::Value> = self.config.read_keys.iter().map(|(until, name, kept)| serde_json::json!({ "name": name, "until_ms": until, "runs": kept.split_once(':').and_then(|(_, more)| RunKey::of(more)).is_some() })).collect();
        Ok(Response::json(&serde_json::json!({ "devices": devices, "read": read, "people": theirs })))
    }

    /// The secrets this CI keeps (see `secrets`), for whoever looks after it: each one's name, scope, when it was set
    /// and last given to a run (which, and who started it); never a value.
    async fn secrets(&self) -> Result<Response> {
        let mut out = vec![];
        for (setting, s) in &self.config.secrets {
            let used = get_json::<serde_json::Value>(self.store, &format!("sused:{setting}")).await?;
            out.push(serde_json::json!({ "setting": setting, "name": s.name, "scope": s.scope, "said": s.scope.said(), "updated_ms": s.updated_ms, "used": used }));
        }
        out.sort_by(|a, b| (a["name"].as_str(), a["said"].as_str()).cmp(&(b["name"].as_str(), b["said"].as_str())));
        Ok(Response::json(&serde_json::json!({ "secrets": out, "now_ms": self.clock.now_ms() })))
    }

    fn dashboard(&self, req: &Request) -> bool {
        let given = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
        let now = self.clock.now_ms();
        self.config.device_keys.iter().any(|(until, key)| before(now, *until) && key.len() >= 16 && safe_eq(given.as_bytes(), key.as_bytes()))
    }

    /// How long a job's machine lives in a cloud, in minutes: the longest a job may run as set (six hours unless set),
    /// and never more than that cloud lets a machine live. Enforced by the machine itself or its cloud, so it holds
    /// with the control plane gone; a job's own time limit (`timeout-minutes`) ends it sooner.
    /// The longest a job of `queue` may run on `runner` (a queue there is none of: the CI's longest).
    fn machine_minutes(&self, runner: &str, queue: &str) -> u32 {
        let set = self.config.queue_for(Some(queue)).ok().and_then(|q| q.max_minutes).or(self.config.routing.max_minutes);
        self.minutes_there(set, runner)
    }

    /// The plan `runner`'s account is said to have with its provider.
    fn plan_of(&self, runner: &str) -> Option<&str> { self.config.routing.account_plan.get(self.config.records.account_of(runner)).map(String::as_str) }

    /// `job_minutes` on `runner`, as its account's plan has it where the plan says how long a machine lives (E2B's).
    fn minutes_there(&self, set: Option<u32>, runner: &str) -> u32 {
        let provider = self.config.records.provider_of(runner);
        match crate::sandboxes::Sandboxes::of(provider) {
            Some(s) => set.unwrap_or(MAX_JOB_MINUTES).clamp(1, s.longest_minutes(self.plan_of(runner))),
            None => job_minutes(set, provider),
        }
    }

    /// The longest any job may run on `runner`, whatever its queue (what a token for any of them must last).
    fn longest_minutes(&self, runner: &str) -> u32 {
        self.config.queues().iter().map(|q| self.machine_minutes(runner, &q.name)).chain([self.minutes_there(self.config.routing.max_minutes, runner)]).max().unwrap_or_default()
    }


    /// Whether a request comes with a key that only reads (a run key is one too) and has not expired.
    fn reader(&self, req: &Request) -> bool {
        let given = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
        if given.len() < 16 { return false }
        let (hash, now) = (sha256_hex(given.as_bytes()), self.clock.now_ms());
        self.config.read_keys.iter().any(|(until, _, kept)| before(now, *until) && safe_eq(hash.as_bytes(), kept.split(':').next().unwrap_or_default().as_bytes()))
    }

    /// A run key the request comes with, one that may start runs from a computer (see `RunKey`), and
    /// has not expired. (Of a request that may read: see `reader`.)
    fn run_key(&self, req: &Request) -> Option<RunKey> {
        let given = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
        let (hash, now) = (sha256_hex(given.as_bytes()), self.clock.now_ms());
        self.config.read_keys.iter().filter(|(until, _, _)| before(now, *until)).find_map(|(_, name, kept)| {
            let (h, more) = kept.split_once(':')?;
            if !safe_eq(hash.as_bytes(), h.as_bytes()) { return None }
            RunKey::of(more).map(|_| RunKey { name: name.clone() })
        })
    }

    /// Jobs as the status shows them: each without its machine's own link, and with what its machine said of its own
    /// start, where one did (kept apart: see `MachineStart`).
    async fn shown(&self, jobs: &[Job]) -> Vec<serde_json::Value> {
        let hello_keys: Vec<String> = jobs.iter().map(|j| format!("hello:{}", job_key(j).trim_start_matches("job:"))).collect();
        let hellos: Vec<Option<serde_json::Value>> = self.store.get_many(&hello_keys).await.unwrap_or_default().into_iter().map(|v| v.and_then(|v| serde_json::from_str(&v).ok())).collect();
        jobs.iter().enumerate().map(|(i, j)| {
            // (Its link is the machine's alone.)
            let mut v = serde_json::to_value(Job { hello: None, ..j.clone() }).unwrap_or_default();
            if let Some(Some(m)) = hellos.get(i) { v["machine"] = m.clone() }
            v
        }).collect()
    }

    /// `GET /job?id=`: one job as the status shows the newest (`job`: null when none such is kept), for one no longer
    /// among those. A job's record is kept `JOB_KEPT_MS`; the status holds the newest fifty.
    async fn job_kept(&self, url: &url::Url) -> Result<Response> {
        let key = match job_named(url) { Ok(key) => key, Err(said) => return Ok(said) };
        let kept: Vec<Job> = get_json::<Job>(self.store, &key).await?.into_iter().collect();
        Ok(Response::json(&serde_json::json!({ "job": self.shown(&kept).await.pop() })))
    }

    /// The parts of the `recent:` index a span covers, the newest first (`None`: before the indexes are built, every
    /// job at once). A part is `RECENT_PART` milliseconds: `recent:<when>:<id>`, when in thirteen digits, about a day
    /// of them beginning with the same five, so the ninety days kept are some eighty listings at most (each one a
    /// query on DynamoDB), and the newest part, read first, holds a day of jobs.
    async fn recent_parts(&self, from: u64, to: u64) -> Vec<Option<u64>> {
        if !self.indexed().await { return vec![None] }
        (from / RECENT_PART..=to.saturating_sub(1) / RECENT_PART).rev().map(Some).collect()
    }

    /// One part's jobs (see `recent_parts`) between two times (`from` inclusive, `to` exclusive) and below a job's
    /// (its time and id), the newest first: each one's time and id.
    async fn recent_part(&self, part: Option<u64>, from: u64, to: u64, below: &Option<(u64, String)>) -> Result<Vec<(u64, String)>> {
        let mut keys: Vec<(u64, String)> = match part {
            Some(part) => self.store.list(&format!("recent:{part:05}")).await?.iter().filter_map(|(k, _)| recent_of(k)).collect(),
            None => self.store.list("job:").await?.into_iter().filter_map(|(k, v)| Some((serde_json::from_str::<Job>(&v).ok()?.at_ms, k.trim_start_matches("job:").to_string()))).collect(),
        };
        keys.retain(|(at, id)| (from..to).contains(at) && below.as_ref().is_none_or(|(b_at, b_id)| (*at, id.as_str()) < (*b_at, b_id.as_str())));
        keys.sort_by(|a, b| b.cmp(a));
        Ok(keys)
    }

    /// The same, each with its place in the index (its time there and its id), for those still kept.
    async fn recent_jobs_keyed(&self, keys: &[(u64, String)]) -> Result<Vec<((u64, String), serde_json::Value)>> {
        let names: Vec<String> = keys.iter().map(|(_, id)| format!("job:{id}")).collect();
        let (kept, jobs): (Vec<(u64, String)>, Vec<Job>) = keys.iter().cloned().zip(self.store.get_many(&names).await?).filter_map(|(k, v)| Some((k, serde_json::from_str::<Job>(&v?).ok()?))).unzip();
        Ok(kept.into_iter().zip(self.shown(&jobs).await).collect())
    }

    /// Jobs by their ids in the `recent:` index, as the status shows them.
    async fn recent_jobs(&self, keys: &[(u64, String)]) -> Result<Vec<serde_json::Value>> {
        let names: Vec<String> = keys.iter().map(|(_, id)| format!("job:{id}")).collect();
        let jobs: Vec<Job> = self.store.get_many(&names).await?.into_iter().flatten().filter_map(|v| serde_json::from_str(&v).ok()).collect();
        // GitHub may have assigned another job to this runner. Resolve before filtering
        // or slicing the page, while retaining the machine's own timing and provider.
        // A counterpart may have been on the previous page. Read those in one batch.
        let mut rows = self.shown(&jobs).await;
        if jobs.iter().all(|j| j.ran.is_none() && j.ran_by.is_none()) { return Ok(rows) }
        let mut peers: HashMap<_, _> = jobs.iter().filter(|j| !j.on_gitlab() && !j.on_gitea()).map(|j| (j.job_id, j)).collect();
        let missing: Vec<_> = jobs.iter().flat_map(|j| [j.ran, j.ran_by]).flatten().filter(|id| !peers.contains_key(id)).map(|id| format!("job:{id}")).collect();
        let extra: Vec<Job> = if missing.is_empty() { vec![] } else {
            self.store.get_many(&missing).await?.into_iter().flatten().filter_map(|v| serde_json::from_str(&v).ok()).collect()
        };
        peers.extend(extra.iter().map(|j| (j.job_id, j)));
        // A job another's machine ran, whose own machine ran nothing else: that machine's row lists it, not this one.
        // (Only while that record still says so.)
        let listed_there = |job: &Job| job.ran_by.and_then(|id| peers.get(&id)).is_some_and(|by| by.ran == Some(job.job_id));
        let hidden: Vec<bool> = jobs.iter().map(|j| j.ran.is_none() && listed_there(j)).collect();
        let alone: Vec<bool> = jobs.iter().map(|j| j.ran.is_some_and(|r| peers.contains_key(&r)) && !listed_there(j)).collect();
        // (Never empty: some job ran another's, above.)
        let mut each = rows.iter_mut().zip(&jobs);
        loop {
            let Some((row, job)) = each.next() else { break };
            if let Some(peer) = job.ran.and_then(|id| peers.get(&id)) {
                let peer = serde_json::to_value(peer).unwrap_or_default();
                row["started_for"] = job.job_id.into();
                for key in ["job_id", "name", "workflow", "run_id", "branch", "attempt", "repo", "conclusion"] {
                    row[key] = peer[key].clone();
                }
                // Older clients also resolve `ran` locally. Never swap twice.
                row.as_object_mut().unwrap().remove("ran");
            }
        }
        // A job whose machine ran another's, and that no other machine's row lists (cancelled before any runner took
        // it, run on a runner of none of these, or on a machine its record has since given up for one of its own):
        // listed too, as it ended, with no machine.
        // (Its record's machine runs another's job, so its record is never waiting: until it ends, it is starting.)
        let by_itself = |job: &Job| serde_json::to_value(Job { state: if job.conclusion.is_some() { "done" } else { "launching" }.into(), machine_id: None, machine_type: None, runner: None, runner_id: None,
            cloud: String::new(), ran: None, hello: None, usd_per_hour: None, waiting_usd_per_hour: None, cost_usd: None, launched_ms: None, started_ms: None, ..job.clone() }).unwrap_or_default();
        Ok(rows.into_iter().zip(&jobs).zip(hidden).zip(alone)
            .flat_map(|(((row, job), hide), alone)| [(!hide).then_some(row), alone.then(|| by_itself(job))].into_iter().flatten())
            .collect())
    }

    /// The span a list reads: from a time (else as far back as jobs are kept) to one (else now).
    fn list_span(&self, from: Option<u64>, to: Option<u64>) -> (u64, u64) {
        let now = self.clock.now_ms();
        (from.unwrap_or(now.saturating_sub(JOB_KEPT_MS + 86_400_000)), to.unwrap_or(u64::MAX).min(now + 86_400_000))
    }

    /// A job by its id as lists give it (a GitLab job's record is kept under its connection's name too: looked for
    /// among those when no other has the id).
    async fn job_by_id(&self, id: &str) -> Result<Option<Job>> {
        if let Some(j) = get_json::<Job>(self.store, &format!("job:{id}")).await? { return Ok(Some(j)) }
        let of = async |kind: &'static str| Ok::<_, String>(self.store.list(kind).await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Job>(&v).ok()).filter(|j| j.job_id.to_string() == id).max_by_key(|j| j.gitea_again));
        // (A Gitea job's too: of the last time it was queued.)
        match of("job:gl").await? { Some(j) => Ok(Some(j)), None if self.config.giteas().next().is_some() => of("job:gt").await, None => Ok(None) }
    }

    /// `GET /jobs?filter=&limit=&after=`: the jobs a filter holds (see `records::JOB_FIELDS`), the newest first (by
    /// when each was queued), a page of them as the status shows jobs; `has_more` and `next` (the id to go on after)
    /// when there are more, or when `LIST_READS` jobs were read first.
    async fn jobs_listed(&self, url: &url::Url) -> Result<Response> {
        let now = self.clock.now_ms();
        let (filter, limit, after) = match list_asked(url, crate::records::JOB_FIELDS, false, now) { Ok(asked) => asked, Err(said) => return Ok(said) };
        let below = match after {
            None => None,
            Some(id) => match self.job_by_id(&id).await? { Some(j) => Some((j.at_ms, job_key(&j).trim_start_matches("job:").to_string())), None => return Ok(Response::text(404, "no such job kept")) },
        };
        let (from, to) = self.list_span(filter.between("created_at").0, filter.between("created_at").1);
        let (mut found, mut read, mut last) = (vec![], 0usize, serde_json::Value::Null);
        'parts: for part in self.recent_parts(from, to).await {
            for keys in self.recent_part(part, from, to, &below).await?.chunks(100) {
                for j in self.recent_jobs(keys).await? {
                    read += 1;
                    last = j.get("started_for").unwrap_or(&j["job_id"]).clone();
                    if filter.matches(&crate::records::job(&j, now)) { found.push(j) }
                    if found.len() > limit || read >= LIST_READS { break 'parts }
                }
            }
        }
        let more = found.len() > limit || read >= LIST_READS;
        found.truncate(limit);
        let next = if !more { serde_json::Value::Null } else if found.len() == limit {
            let row = &found[limit - 1];
            row.get("started_for").unwrap_or(&row["job_id"]).clone()
        } else { last };
        Ok(Response::json(&serde_json::json!({ "jobs": found, "has_more": more, "next": next })))
    }

    /// Every job kept, by its run, for reading runs before the `runjob:` index is complete (`index_runs`); None once it is.
    async fn runs_unindexed(&self) -> Result<Option<HashMap<u64, Vec<Job>>>> {
        if self.store.get(RUNS_INDEXED).await?.is_some() { return Ok(None) }
        let mut by: HashMap<u64, Vec<Job>> = HashMap::new();
        self.store.list("job:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Job>(&v).ok()).for_each(|j| by.entry(j.run_id).or_default().push(j));
        Ok(Some(by))
    }

    /// A run's jobs, every attempt's, every one kept, as the status shows jobs (`unindexed`: see `runs_unindexed`).
    async fn run_jobs(&self, run: u64, unindexed: &Option<HashMap<u64, Vec<Job>>>) -> Result<Vec<serde_json::Value>> {
        let jobs: Vec<Job> = match unindexed {
            Some(by) => by.get(&run).cloned().unwrap_or_default(),
            None => {
                let names: Vec<String> = self.store.list(&format!("runjob:{run}:")).await?.iter().filter_map(|(k, _)| k.splitn(4, ':').nth(3).map(|id| format!("job:{id}"))).collect();
                self.store.get_many(&names).await?.into_iter().flatten().filter_map(|v| serde_json::from_str(&v).ok()).collect()
            }
        };
        Ok(self.shown(&jobs).await)
    }

    /// `GET /run?id=`: a run kept, every attempt of it, its jobs as the status shows them (`jobs` empty when none).
    async fn run_kept(&self, url: &url::Url) -> Result<Response> {
        let Some(id) = url.query_pairs().find(|(k, _)| k == "id").and_then(|(_, v)| v.parse::<u64>().ok()).filter(|r| *r > 0) else { return Ok(Response::text(400, "which run?")) };
        let unindexed = self.runs_unindexed().await?;
        let mut jobs = self.run_jobs(id, &unindexed).await?;
        self.numbered(&mut jobs, true).await;
        Ok(Response::json(&serde_json::json!({ "jobs": jobs })))
    }

    /// GitHub runs' numbers (#N) on their jobs, as `run_number`: each asked of GitHub once, with its App's token for
    /// its repository, and kept as long as its jobs; a few a listing (`RUN_NUMBERS_ASKED`), the others on the next. GitLab's, a computer's and one GitHub does not answer for: none, and the jobs are as they were.
    /// `ask`: GitHub asked for the ones not kept yet (Runs and a run's page); without, only those kept are read (the
    /// status, which a page reads every few seconds: one question to the store, however many jobs it lists).
    async fn numbered(&self, jobs: &mut [serde_json::Value], ask: bool) {
        // (A run by its repository and id: a GitLab pipeline's id may be a GitHub run's.)
        let github = |j: &serde_json::Value| j["provider"].as_str().unwrap_or_default().is_empty();
        // (Each a job as `shown` gives it: its repository always said, and read back as a job.)
        let run_of = |j: &serde_json::Value| Some((j["repo"].as_str().unwrap_or_default().to_string(), j["run_id"].as_u64().filter(|r| *r > 0)?)).filter(|_| github(j));
        let mut runs: Vec<((String, u64), Job)> = vec![];
        for j in jobs.iter() {
            let Some(run) = run_of(j) else { continue };
            if runs.iter().any(|(r, _)| *r == run) { continue }
            if let Some(job) = serde_json::from_value::<Job>(j.clone()).ok().filter(|job| job.installation_id > 0) { runs.push((run, job)) }
        }
        if runs.is_empty() { return }
        let key = |(repo, run): &(String, u64)| format!("runnum:{repo}:{run}");
        let kept = self.store.get_many(&runs.iter().map(|(r, _)| key(r)).collect::<Vec<_>>()).await.unwrap_or_default();
        let mut known: std::collections::HashMap<(String, u64), u64> = runs.iter().zip(kept).filter_map(|((r, _), n)| Some((r.clone(), n?.parse().ok()?))).collect();
        let now = self.clock.now_ms();
        let waiting = ask && self.store.get("runnum-wait").await.ok().flatten().and_then(|t| t.parse::<u64>().ok()).is_some_and(|until| now < until);
        let asked: Vec<&((String, u64), Job)> = if waiting || !ask { vec![] } else { runs.iter().filter(|(r, _)| !known.contains_key(r)).take(RUN_NUMBERS_ASKED).collect() };
        // (The first alone: its App's token is then there for the others, asked side by side.)
        let (first, others) = asked.split_at(asked.len().min(1));
        for some in [first, others] {
            let got = futures::future::join_all(some.iter().map(async |(run, job)| {
                // (A job whose App is gone from here: none, as for a run GitHub no longer has.)
                let Some(app) = self.app_of(job) else { return Ok(None) };
                let token = self.installation_token(app, job.installation_id).await?;
                match github::run_number(self.http, &app.api(), &token, &run.0, run.1).await {
                    Ok(n) => { let _ = self.store.put_until(&key(run), n.to_string(), job.at_ms + JOB_KEPT_MS).await; Ok(Some((run.clone(), n))) }
                    Err(e) if e.contains(": 404 ") => Ok(None),
                    Err(e) => Err::<_, String>(e),
                }
            })).await;
            // (A run GitHub no longer has: none, the others asked for. GitHub not answering, or its App's token not
            // given: the rest wait, a minute, see `RUN_NUMBERS_WAIT_MS`.)
            let refused = got.iter().any(|n| n.is_err());
            known.extend(got.into_iter().flatten().flatten());
            if refused { let _ = self.store.put("runnum-wait", (now + RUN_NUMBERS_WAIT_MS).to_string()).await; break }
        }
        jobs.iter_mut().for_each(|j| if let Some(n) = run_of(j).and_then(|r| known.get(&r).copied()) { j["run_number"] = n.into() });
    }

    /// `GET /workflows`: the workflow files of the GitHub repositories the newest jobs came from (`WORKFLOW_REPOS` at
    /// most, the latest first), each `{ repo, path, name }` as GitHub lists them on its default branch: each
    /// repository's asked with its App's token for it and kept an hour. One GitHub does not answer for is in `unread`.
    async fn workflows_listed(&self) -> Result<Response> {
        let now = self.clock.now_ms();
        let mut repos: Vec<Job> = vec![];
        for j in self.newest_jobs(NEWEST_KEPT).await? {
            if j.provider.is_empty() && j.installation_id > 0 && !repos.iter().any(|r| r.repo == j.repo) { repos.push(j) }
        }
        repos.truncate(WORKFLOW_REPOS);
        let (mut listed, mut unread) = (vec![], vec![]);
        for j in &repos {
            let key = format!("workflows:{}", j.repo);
            // (Kept with when it was asked: a store may drop what has ended only later.)
            let kept = self.store.get(&key).await.ok().flatten().and_then(|k| serde_json::from_str::<(u64, Vec<(String, String)>)>(&k).ok())
                .filter(|(at, _)| now.saturating_sub(*at) < WORKFLOWS_KEPT_MS).map(|(_, files)| files);
            let files = match kept {
                Some(files) => files,
                None => {
                    let got = match self.github_for(j).await { Some((app, token)) => github::workflows(self.http, &app.api(), &token, &j.repo).await.ok(), None => None };
                    let Some(files) = got else { unread.push(j.repo.clone()); continue };
                    let _ = self.store.put_until(&key, serde_json::to_string(&(now, &files)).unwrap_or_default(), now + WORKFLOWS_KEPT_MS).await;
                    files
                }
            };
            listed.extend(files.into_iter().map(|(path, name)| serde_json::json!({ "repo": j.repo, "path": path, "name": name })));
        }
        Ok(Response::json(&serde_json::json!({ "workflows": listed, "unread": unread })))
    }

    /// `GET /runs?filter=&limit=&after=`: the runs a filter holds (see `records::RUN_FIELDS`: each attempt a run of
    /// its own), the newest first by when each run's first job was ever queued (its attempts together), a page of
    /// them: their jobs, every one kept, as the status shows jobs. `next` is the run to go on after, or, when a page
    /// ended with no run in its place yet, where its reading stopped (`<when>:<job>`), which `after` takes as well.
    ///
    /// Read from the newest jobs back. Each run met is made whole from the `runjob:` index, and is in its place once
    /// the jobs read are older than its first: no run not met yet can come before it.
    async fn runs_listed(&self, url: &url::Url) -> Result<Response> {
        let now = self.clock.now_ms();
        let (filter, limit, after) = match list_asked(url, crate::records::RUN_FIELDS, true, now) { Ok(asked) => asked, Err(said) => return Ok(said) };
        // (A run: its first job's time ever, its id, the records of its attempts that the filter holds, its jobs.)
        type Met = (u64, u64, usize, Vec<serde_json::Value>);
        let first_ever = |jobs: &[serde_json::Value]| jobs.iter().filter_map(|j| j["at_ms"].as_u64()).min();
        let unindexed = self.runs_unindexed().await?;
        // Where to go on from: after a run (its first job's time and its id), or below where a page's reading stopped.
        let (mut below, mut stopped): (Option<(u64, u64)>, Option<(u64, String)>) = (None, None);
        match after.as_deref().map(|a| a.split_once(':')) {
            None => {}
            Some(Some((at, job))) => stopped = Some((at.parse().unwrap_or_default(), job.to_string())),
            Some(None) => {
                let run = after.as_deref().unwrap_or_default().parse::<u64>().unwrap_or_default();
                match first_ever(&self.run_jobs(run, &unindexed).await?) { Some(at) => below = Some((at, run)), None => return Ok(Response::text(404, "no such run kept")) }
            }
        }
        // (A run that began before `to` may have jobs after it, but its first is before it: reading jobs up to `to`
        // meets every run there is to list.)
        let (from, to) = filter.between("created_at");
        let upper = match (to, below.map(|(at, _)| at + 1).or(stopped.as_ref().map(|(at, _)| at + 1))) { (Some(t), Some(b)) => Some(t.min(b)), (t, b) => t.or(b) };
        let (from, to) = self.list_span(from, upper);
        let (mut met, mut seen, mut read, mut position) = (Vec::<Met>::new(), std::collections::HashSet::new(), 0usize, u64::MAX);
        // (In its place: older jobs read than its first; holding to the filter and coming after `below`.)
        let placed = |m: &Met, position: u64| m.0 > position && below.is_none_or(|b| (m.0, m.1) < b) && m.2 > 0;
        let mut capped = false;
        let mut last = String::new();
        'parts: for part in self.recent_parts(from, to).await {
            for keys in self.recent_part(part, from, to, &stopped).await?.chunks(100) {
                for (key, j) in self.recent_jobs_keyed(keys).await? {
                    read += 1;
                    (position, last) = key;
                    let run = j["run_id"].as_u64().unwrap_or_default();
                    if run > 0 && seen.insert(run) {
                        let jobs = self.run_jobs(run, &unindexed).await?;
                        let holding = crate::records::runs(&jobs, now).iter().filter(|r| filter.matches(r)).count();
                        met.push((first_ever(&jobs).unwrap_or(position), run, holding, jobs));
                    }
                    if met.iter().filter(|m| placed(m, position)).count() > limit { break 'parts }
                    if read >= LIST_READS || met.len() >= LIST_RUNS { capped = true; break 'parts }
                }
            }
        }
        // (Every job read: every run met is in its place.)
        if !capped && met.iter().filter(|m| placed(m, position)).count() <= limit { position = 0 }
        let mut placed_runs: Vec<&Met> = met.iter().filter(|m| placed(m, position)).collect();
        placed_runs.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        let more = placed_runs.len() > limit || capped;
        placed_runs.truncate(limit);
        // (Where to go on from: the last run given, or with none to give the oldest run met in its place, so that
        // the next page reads on from there.)
        // With none in its place yet (every run met began before the jobs read), where reading stopped: every run not
        // given yet began there or before, and the next page reads on below it.
        let next = if !more { serde_json::Value::Null } else if placed_runs.len() == limit { placed_runs.last().map(|m| m.1).into() }
            else { match met.iter().filter(|m| m.0 > position && below.is_none_or(|b| (m.0, m.1) < b)).min_by_key(|m| (m.0, m.1)) { Some(m) => m.1.into(), None => format!("{position}:{last}").into() } };
        let mut jobs: Vec<serde_json::Value> = placed_runs.iter().flat_map(|m| m.3.iter().cloned()).collect();
        self.numbered(&mut jobs, true).await;
        Ok(Response::json(&serde_json::json!({ "jobs": jobs, "runs": placed_runs.iter().map(|m| m.1).collect::<Vec<_>>(), "has_more": more, "next": next })))
    }

    /// A job's log, for whoever may read: GitHub's for the job (with the App's token for its repository), or GitLab's
    /// trace. Its end (`bytes`: how much, a megabyte at most), since the end says why a job failed.
    async fn job_log(&self, url: &url::Url) -> Result<Response> {
        let q = |n: &str| url.query_pairs().find(|(k, _)| k == n).map(|(_, v)| v.into_owned());
        let key = match job_named(url) { Ok(key) => key, Err(said) => return Ok(said) };
        let Some(j) = get_json::<Job>(self.store, &key).await? else { return Ok(Response::json(&serde_json::json!({ "error": "This control plane has no such job (it keeps the latest ones)." }))) };
        // With `link`: where GitHub keeps a job's whole log, for it to be fetched from there whatever its size.
        // (`link=steps`: its run's logs, each step's apart, for steps run side by side.)
        if q("link").is_some() && j.provider.is_empty() {
            let steps = q("link").as_deref() == Some("steps");
            let link = match self.github_for(&j).await {
                Some((app, token)) if steps => github::run_logs_link(self.http, &app.api(), &token, &j.repo, j.run_id, j.attempt).await,
                Some((app, token)) => github::job_log_link(self.http, &app.api(), &token, &j.repo, j.job_id).await,
                _ => Err("GitHub gave no token for its repository".into()),
            };
            return Ok(Response::json(&match link { Ok(url) => serde_json::json!({ "url": url }), Err(e) => serde_json::json!({ "error": e }) }))
        }
        // A run from a computer's: links to each piece of each step's whole log in the bucket, in order (whatever
        // its size, nothing through here); none when a piece is kept in the store instead.
        if q("link").is_some() && j.provider == "local" {
            return Ok(Response::json(&match self.log_links(j.local.as_deref().unwrap_or_default()).await? { Some(urls) => serde_json::json!({ "urls": urls }), None => serde_json::json!({ "urls": null }) }))
        }
        // With `steps`: the job's steps too (GitHub's as it has them now, with their times; a run from a computer's with
        // each one's log, or its lines so far while it runs). GitLab's are in its log, marked as sections.
        // (A run from a computer's steps are read once: its log is made of them.)
        let local = if j.provider == "local" { self.local_steps(j.local.as_deref().unwrap_or_default()).await? } else { vec![] };
        let steps = if q("steps").is_none() { serde_json::Value::Null } else if j.provider == "local" {
            serde_json::Value::Array(local.clone())
        } else if j.provider.is_empty() {
            match self.github_for(&j).await { Some((app, token)) => github::job_steps(self.http, &app.api(), &token, &j.repo, j.job_id).await.map(serde_json::Value::Array).unwrap_or_default(), _ => serde_json::Value::Null }
        } else { serde_json::Value::Null };
        // A run from a computer: each step's whole log as its runner sent it here, else the lines it sent as it went.
        let mut source = if j.on_gitlab() { "GitLab's" } else if j.on_gitea() { "Gitea's" } else { "its runner's" };
        let fetched = if j.provider == "local" {
            let token = j.local.clone().unwrap_or_default();
            self.local_log(&token, &local).await
        } else if j.on_gitea() {
            match self.gitea_of(&j) { Some(g) => crate::gitea::job_log(self.http, g, &j.repo, j.job_id).await, None => Err("its Gitea is no longer connected".into()) }
        } else if j.on_gitlab() {
            match (self.gitlab_of(&j), j.project_id) { (Some(gl), Some(project)) => gitlab::job_trace(self.http, gl, project, j.job_id).await, _ => Err("its GitLab is no longer connected".into()) }
        } else {
            let from_github = match self.github_for(&j).await { Some((app, token)) => github::job_log(self.http, &app.api(), &token, &j.repo, j.job_id).await, _ => Err("GitHub gave no token for its repository (is the App still installed there?)".into()) };
            // A job still running: GitHub has its log only as far as its runner has sent it in blocks (minutes behind,
            // at times), then what its machine sent after that. Not yet from GitHub: what its machine sent alone.
            if active(&j) && j.hello.is_some() { self.watch(key.trim_start_matches("job:")).await }
            let live = if active(&j) || !matches!(&from_github, Ok(l) if !l.is_empty()) { self.live_log(key.trim_start_matches("job:"), LIVE_LOG_BYTES).await.unwrap_or_default() } else { vec![] };
            match from_github {
                Ok(l) if !l.is_empty() => {
                    let after = newer_lines(&live, last_time(&l).as_deref().unwrap_or_default());
                    if after.is_empty() { source = "GitHub's" } else { source = "GitHub's, then what its machine sent after it" }
                    Ok([l, after].concat())
                }
                other => if live.is_empty() { other } else { source = "what its machine sent"; Ok(live) },
            }
        };
        // A job in an image of its own has no log until its image is there (nor ever, where that could not be made): what
        // its machine says of the making. (Said of no image: why its computer stopped it, after what its machine sent.)
        let made = match &fetched { Ok(l) if !l.is_empty() && source != "what its machine sent" => None, _ => get_json::<serde_json::Value>(self.store, &image_said_at(&key)).await? };
        let (made, stopped) = match made { Some(m) if m["image"] == "" => (None, m["log"].as_str().map(str::to_string)), m => (m.filter(|_| !matches!(&fetched, Ok(l) if !l.is_empty())), None) };
        let fetched = match stopped { Some(why) => { source = "its computer's"; Ok([fetched.unwrap_or_default(), why.into_bytes()].concat()) } None => fetched };
        let fetched = match &made { Some(m) => { source = "the making of its image"; Ok(m["log"].as_str().unwrap_or_default().as_bytes().to_vec()) } None => fetched };
        let made = made.map(without_log);
        // Where its time went, once it has ended (a GitHub job's), and what its `superci-cache` moved (see `history`).
        let (record, moved) = if j.on_gitlab() || j.on_gitea() { (None, None) } else { crate::history::of_job(self.store, j.job_id).await? };
        // (What it would take on each row of its queue, and the computers it went past: shown only. `null`, not an empty
        // list, where they could not be read.)
        let (estimates, skipped) = (self.estimates(&j).await.ok(), self.skipped(&j).await.ok());
        let log = match fetched { Ok(l) => l, Err(e) => return Ok(Response::json(&serde_json::json!({ "error": e, "steps": steps, "record": record, "moved": moved, "estimates": estimates, "skipped": skipped }))) };
        // (Four MB at most: what the runtimes answer with, written as JSON, stays within their six.)
        let want = q("bytes").and_then(|b| b.parse::<usize>().ok()).unwrap_or(200_000).clamp(1_000, 4_000_000);
        // Its steps' shape (which run in the background, in a parallel group, wait for which), as its runner was
        // handed them: a run from a computer's from the message made here, a GitHub job's as its machine said.
        let shape = if q("steps").is_none() { None } else if j.provider == "local" {
            get_json::<crate::runner_service::HandedJob>(self.store, &format!("rjob:{}", j.local.as_deref().unwrap_or_default())).await?.map(|h| step_shape(&h.message))
        } else { get_json::<Vec<serde_json::Value>>(self.store, &format!("shape:{}", key.trim_start_matches("job:"))).await? };
        // The last `want` bytes of its log, and of its steps' own logs (a run from a computer's: each one's text, the
        // newest kept first). Less, if that written as JSON would be over what an answer may be (escaped, a log's
        // colours take six times their bytes).
        let mut budget = want;
        loop {
            let from = tail_from(&log, budget);
            let (mut steps, mut left, mut cut) = (steps.clone(), budget, false);
            for s in steps.as_array_mut().into_iter().flatten().rev() {
                let Some(text) = s["text"].as_str().map(str::as_bytes) else { continue };
                let at = tail_from(text, left);
                left = left.saturating_sub(text.len() - at);
                if at > 0 { cut = true; s["text"] = String::from_utf8_lossy(&text[at..]).into_owned().into() }
            }
            let body = serde_json::json!({ "log": String::from_utf8_lossy(&log[from..]), "bytes": log.len(), "truncated": from > 0 || cut, "steps": steps, "shape": shape,
                "source": source, "last_line_at": last_time(&log), "running": active(&j), "record": record, "moved": moved, "estimates": estimates, "skipped": skipped, "image": made }).to_string();
            if body.len() <= ANSWER_MAX || budget <= 1_000 { return Ok(Response::new(200, "application/json", body)) }
            budget /= 2;
        }
    }

    /// What the dashboard shows, for a key a dashboard session set and that has not expired (or one that only reads):
    /// the App and where it is installed, the AWS connection, and recent jobs. Without a key it is like any unknown path.
    async fn status(&self, req: &Request, who: &Asker) -> Result<Response> {
        // `light`: asked only to see a setting take (after each change): without what GitHub has to be asked for.
        let light = url::Url::parse(&req.url).is_ok_and(|u| u.query_pairs().any(|(k, v)| k == "light" && v == "1"));
        // (Each App installed somewhere, or nowhere; of one GitHub does not say, neither.)
        let (mut installed, mut told) = (vec![], BTreeMap::new());
        for app in self.config.apps().filter(|_| !light) {
            if let Ok(on) = github::installations(self.http, app, self.clock.now_ms()).await {
                told.insert(app.id, !on.is_empty());
                installed.extend(on.into_iter().map(|i| (app.id, i)));
            }
        }
        // (What is kept as one record each, read together: a store may be a tenth of a second away, every time.)
        let keys: Vec<String> = [BILLS.to_string(), BUDGET_STOPPED_KEY.to_string(), CLOUD_SAYS_KEY.to_string(), format!("autowould:{}", label_rows::month_of(self.clock.now_ms())), beside::BESIDE.to_string(), MINUTES_COUNTED.to_string(), gone_labels::KNOWN.to_string()].into_iter()
            .chain(installed.iter().map(|(_, i)| app_asks::later(i.id))).collect();
        let mut kept = self.store.get_many(&keys).await?.into_iter();
        let [bills, budget_stopped, cloud_says, auto_would, beside, minutes_counted, labels_known] = std::array::from_fn(|_| kept.next().flatten());
        let read = |kept: Option<String>| kept.and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok());
        self.keep_new_label(labels_known.as_deref()).await;
        let installations: Vec<serde_json::Value> = installed.into_iter().zip(kept).map(|((app, i), later)| serde_json::json!({ "account": i.account, "repositories": i.selection, "id": i.id, "permissions": i.permissions, "app": app, "later": read(later).unwrap_or_else(|| serde_json::json!([])) })).collect();
        // Each App (one per organization), with what it asks GitHub for.
        let mut apps = vec![];
        for app in self.config.apps() {
            let permissions = self.app_permissions(app).await;
            apps.push(serde_json::json!({ "id": app.id, "slug": self.app_slug(app), "owner": app.owner, "org": app.owner_is_org, "host": app.host, "permissions": permissions, "installed": told.get(&app.id) }));
        }
        let mut gitlabs = vec![];
        for gl in self.config.gitlabs() {
            let (scopes, token) = self.gitlab_token(gl).await;
            gitlabs.push(serde_json::json!({ "id": gl.id, "url": gl.url, "scopes": scopes, "token": token }));
        }
        // The newest fifty jobs; the ones still going; what this month and today cost.
        let jobs = self.newest_jobs(50).await?;
        // (The jobs still going and the days' totals read once: thirty-one days hold this month's.)
        // (With those going at providers with runners of their own, never among the live ones: the newest of them. Their
        // day counts them once they end; until then as they stand, as the list has them.)
        let going: Vec<(String, Job)> = self.live_jobs().await?.into_iter().chain(jobs.iter().filter(|j| j.there && !over(j)).map(|j| (job_key(j), j.clone()))).collect();
        let Totals { hours, spend, queues: by_queue_day, minutes } = self.totals_with(31, &going).await?;
        let live: Vec<Job> = going.into_iter().map(|(_, j)| j).collect();
        // Each queue's jobs running and waiting now.
        // (Under the name each queue has now: a job sent before a rename is still its own.)
        let queues = self.config.queues();
        let mut queue_jobs = serde_json::Map::new();
        for j in live.iter().filter(|j| !j.queue.is_empty()) {
            let at = queue_jobs.entry(now_named(&j.queue, &queues)).or_insert_with(|| serde_json::json!({ "running": 0, "waiting": 0 }));
            let k = if active(j) { "running" } else if j.state == "waiting" { "waiting" } else { continue };
            at[k] = (at[k].as_u64().unwrap_or(0) + 1).into();
        }
        let now = self.clock.now_ms();
        let (month_spend, day_spend) = month_and_day(now, spend);
        let minutes: BTreeMap<String, u64> = month_and_day(now, minutes).0.into_iter().map(|(place, n)| (place, n as u64)).collect();
        let minutes_all = hours.range(month_start_ms(now) / 3_600_000..).map(|(_, h)| h.billed).sum::<u64>() == minutes.values().sum::<u64>();
        let (queue_month, queue_today) = month_and_day(now, by_queue_day);
        let (queue_month, queue_today) = (by_name_now(queue_month, &queues), by_name_now(queue_today, &queues));
        // What jobs used over a day, a week and 30 days, beside what the code host's runners would have charged.
        let usage: serde_json::Map<String, serde_json::Value> = USAGE_PERIODS.iter().map(|(name, step, steps)| (name.to_string(), usage_of(&hours, now, *step, *steps))).collect();
        let mut with_machines = self.shown(&jobs).await;
        // (Each GitHub run's number, #N: kept once known, so asked of GitHub once a run.)
        self.numbered(&mut with_machines, false).await;
        let aws = self.aws_connection().await?;
        Ok(Response::json(&serde_json::json!({
            // (Somebody with a key of theirs: who that is here, and what they may do now.)
            "you": (who.by == By::Person).then(|| serde_json::json!({ "id": who.id, "name": who.name, "role": who.role })),
            "sign_ins": self.config.keeps.is_some().then(|| self.config.sign_ins.iter().map(|a| serde_json::json!({ "with": a.with.word(), "at": a.at, "slug": a.slug })).collect::<Vec<_>>()),
            "updates": self.config.updates.as_ref().map(|u| u.stands()),
            "plane": self.config.plane_id, "label": self.config.label, "labels": self.config.labels(), "name": self.config.name(),
            "app": self.config.app.as_ref().map(|a| serde_json::json!({ "id": a.id, "slug": self.app_slug(a), "owner": a.owner, "org": a.owner_is_org, "host": a.host })),
            "apps": apps,
            // (None told of, and not because there is none: not known.)
            "installations": if installations.is_empty() && told.len() < self.config.apps().count() { serde_json::Value::Null } else { installations.into() },
            "aws": aws,
            "aws_regions": aws.as_ref().map(|a| self.aws_regions(a)).unwrap_or_default(),
            "aws_further": self.further_aws().await?,
            "aws_networks": self.config.aws_networks,
            "cloudflare_location": self.config.cloudflare_location,
            "cloudflare_image": self.config.cloudflare_image,
            "launchers": self.config.launchers,
            // (The sandbox providers it has a key of: their words, never a key. None said: one from before them.)
            "sandboxes": self.config.sandbox_keys.iter().map(|(s, _)| s.word()).collect::<Vec<_>>(),
            // (Where a key's API is, for one with an address of its own.)
            "sandbox_addresses": self.config.sandbox_keys.iter().filter_map(|(s, k)| Some((s.word(), s.address(k)?))).collect::<BTreeMap<_, _>>(),
            "accounts": self.config.records.accounts,
            "runners": self.config.records.runners,
            // The CI's queues (`standard` from the order and the machine before any is kept: `queues_kept` false), the
            // default one first.
            "queues": self.config.queues_default_first(),
            "queues_kept": !self.config.records.queues.is_empty(),
            "queue_jobs": queue_jobs,
            "containers": self.own_containers(),
            "own_cloud": self.config.own_cloud,
            "gitlab": self.config.gitlab.as_ref().map(|g| serde_json::json!({ "url": g.url })),
            // Every GitLab connection (the first, then each further one, by its name), with its token's scopes.
            // (The first's scopes are the permissions' below, as read here: GitLab asked once.)
            "gitlabs": gitlabs.clone(),
            "giteas": self.config.giteas().map(|g| serde_json::json!({ "id": g.id, "url": g.url })).collect::<Vec<_>>(),
            "routing": self.config.routing,
            "read_keys": if who.may(Need::Admin) { serde_json::json!(self.config.read_keys.iter().map(|(until, name, kept)| {
                let mut k = serde_json::json!({ "name": name, "until_ms": until });
                if kept.split_once(':').and_then(|(_, more)| RunKey::of(more)).is_some() { k["runs"] = true.into() }
                k
            }).collect::<Vec<_>>()) } else { serde_json::Value::Null },
            "machine": self.config.machine,
            // (Computers that asked to join and wait for an approval: said to who may give it.)
            "asking": if who.may(Need::Admin) { crate::hosts::asking(self.store, now).await? } else { vec![] },
            "spend": month_spend,
            // This month's minutes by place, each job rounded up. (Null, after an update, until the days before it have
            // theirs: see `minutes_by_place`.)
            "minutes": (minutes_all || minutes_counted.is_some()).then_some(minutes),
            // (Each account's bill as a signed-in computer read it this month.)
            "bills": read(bills).unwrap_or_default().as_object().cloned().unwrap_or_default().into_iter().filter(|(_, b)| b["at_ms"].as_u64().is_some_and(|at| at >= month_start_ms(now))).collect::<serde_json::Map<_, _>>(),
            // (It keeps the CI's and a cloud account's limit for the month: one from before would drop them unsaid.)
            "account_limits": true,
            // (And for a day; and what the AWS account's own budget does.)
            "daily_limits": true,
            // (And free only, for a runner and a cloud account, and a runner service's spend past its free amount.)
            "spend_choices": true,
            // (And at the CI's or a queue's limit, what costs nothing still starts; a month's limit of 0 is free only.)
            "free_at_limit": true,
            // (It keeps an account's plan.)
            "account_plans": true,
            // (And its settings kept and written through it, with their version: see `SETTINGS`.)
            "settings": true,
            "settings_version": self.settings_now().await.map(|(s, _)| s.version).unwrap_or(0),
            // (And images of its own, `Routing::images`; and Modal's Functions, `MODAL_FUNCTIONS`.)
            "runner_images": true,
            "function_mode": true,
            // (And a machine held to one AWS region, `region=`: one from before drops it from the default machine
            // unsaid, and jobs then start in any region.)
            "region_label": true,
            "spend_today": day_spend,
            // The same by queue (what each queue's limits are held to).
            "queue_spend": queue_month,
            // (What Auto would have done with each queue's jobs this month, where it is not on.)
            "auto_would": read(auto_would).unwrap_or_default(),
            "queue_spend_today": queue_today,
            // Modal Functions preempted this month (UTC), and jobs run again for it (see `MODAL_FUNCTIONS`).
            "preempted": self.preempted(now).await,
            "aws_budget_stopped_ms": budget_stopped.and_then(|at| at.parse::<u64>().ok()),
            // (What a cloud said beside its answers: a client release it will stop taking.)
            "cloud_says": read(cloud_says).unwrap_or_else(|| serde_json::json!([])),
            // Kinds of image whose pinned build its maker deleted, with the one jobs boot instead (see `IMAGE_LEFT`).
            "images_left": self.store.list(IMAGE_LEFT).await.unwrap_or_default().into_iter().filter_map(|(_, v)| serde_json::from_str::<serde_json::Value>(&v).ok())
                .filter(|v| v["version"] == VERSION).collect::<Vec<_>>(),
            // Kinds of image jobs asked for where a region had none (see `ImageAsked`).
            "images_asked": self.store.list(IMAGE_ASKED).await.unwrap_or_default().into_iter().filter_map(|(_, v)| serde_json::from_str::<ImageAsked>(&v).ok())
                .map(|a| serde_json::json!({ "account": a.account, "region": a.region, "kind": a.kind, "first_ms": a.first_ms, "last_ms": a.last_ms })).collect::<Vec<_>>(),
            // Machines up now in each cloud, over every job (`jobs` is the newest fifty).
            "active": live.iter().filter(|j| active(j) && !j.cloud.is_empty()).fold(HashMap::<String, u32>::new(), |mut m, j| { *m.entry(place_of(j).to_string()).or_default() += 1; m }),
            // What the clouds and code hosts allow it (see permissions.rs): what the App asks for (each installation's
            // accepted permissions are in `installations`), the GitLab token's scopes, and permissions refused lately.
            "permissions": {
                "github_app": match &self.config.app { Some(app) => self.app_permissions(app).await, None => None },
                "gitlab_scopes": if self.config.gitlab.is_some() { gitlabs[0]["scopes"].clone() } else { serde_json::Value::Null },
                "denied": self.store.list("denied:").await?.into_iter().filter_map(|(k, v)| Some((k.strip_prefix("denied:")?.to_string(), serde_json::from_str::<serde_json::Value>(&v).ok()?))).collect::<serde_json::Map<_, _>>(),
            },
            // Label rows: each owner's plan, variable and vendors' free minutes (see `label_rows`).
            "label_rows": self.label_rows_status(light).await,
            // Organizations with a public repository allowed whose runner group refuses public repositories.
            "public_blocked": self.public_blocked().await,
            // Route jobs GitHub gave to no runner, still queued there: their runs wait, and no job of theirs is known here.
            "routes_waiting": self.routes_waiting().await?,
            // Jobs that wait for a label this CI answers to no more (see `gone_labels`).
            "labels_gone": self.labels_gone().await?,
            "labels_removed": self.labels_removed(labels_known),
            // Another SuperCI whose machines take jobs labelled for this one.
            "beside": self.beside(beside),
            "jobs": with_machines,
            "usage": usage,
            // Where spot machines are passed over now, for those AWS took back lately (see `spot_out`).
            "spot_passed_over": self.spot_out(self.clock.now_ms()).await.said(),
            // How its store stands: whether the jobs' indexes are built, and nothing is left in an earlier layout.
            "store": { "indexed": self.indexed().await, "moved": self.store.migrate(0).await.unwrap_or(false) },
        })))
    }

    /// What the code host's own runner of a job's size charges a minute: GitLab.com's for a GitLab job, else GitHub's
    /// (Linux x64 or arm64, Windows; with a GPU, GitHub's 4-core GPU runner).
    fn host_price(&self, j: &Job) -> f64 {
        let spec = self.config.parse_taken(&j.label).and_then(|s| s.ok()).map(|s| self.config.machine_for(&s)).unwrap_or_else(|| self.config.machine.clone());
        let (cpu, at) = (j.cpu.or(spec.cpu).unwrap_or(2), j.started_ms.unwrap_or(j.at_ms));
        if j.on_gitlab() { return gitlab_usd_per_minute(cpu, at) }
        // (Gitea has no runners of its own that charge.)
        if j.on_gitea() { return 0.0 }
        if spec.gpu.is_some() { return github_gpu_usd_per_minute(at) }
        if spec.os() == "windows" { return github_windows_usd_per_minute(cpu, at) }
        github_usd_per_minute(cpu, spec.arch.as_deref() == Some("arm64"), at)
    }

    /// What the App asks of an account it is on (asked of GitHub again after ten minutes).
    async fn app_permissions(&self, app: &App) -> Option<serde_json::Value> {
        let now = self.clock.now_ms();
        if let Some((p, until)) = self.cache.app_permissions.borrow().get(&app.id).cloned() { if before(now, until) { return Some(p) } }
        let said = github::app_now(self.http, app, now).await.ok()?;
        let p = crate::permissions::of_an_account(said["permissions"].clone());
        self.cache.app_permissions.borrow_mut().insert(app.id, (p.clone(), now + 600_000));
        if let Some(slug) = said["slug"].as_str().filter(|s| !s.is_empty()) { self.cache.app_slugs.borrow_mut().insert(app.id, slug.to_string()); }
        Some(p)
    }

    /// The App's address on GitHub: as GitHub last said it (see `app_permissions`), else as it was when the App was
    /// made. An App renamed on GitHub has another address, and the links the pages make to it follow.
    fn app_slug(&self, app: &App) -> String { self.cache.app_slugs.borrow().get(&app.id).cloned().unwrap_or_else(|| app.slug.clone()) }

    /// The GitLab token's scopes, and what the status says of it: its last day (`ends`), that GitLab refuses it (`dead`:
    /// it ended, or was revoked), or why it could not be asked (`note`). GitLab's answer kept ten minutes; none kept
    /// while GitLab cannot answer.
    async fn gitlab_token(&self, gl: &GitLab) -> (Option<Vec<String>>, serde_json::Value) {
        let now = self.clock.now_ms();
        if let Some((s, said, until)) = self.cache.gitlab_tokens.borrow().get(&gl.id).cloned() { if before(now, until) { return (s, said) } }
        let (scopes, said) = match gitlab::token_self(self.http, gl).await {
            Ok((200, v)) => (Some(v["scopes"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect()),
                serde_json::json!({ "ends": v["expires_at"].as_str().and_then(|d| d.get(..10)).filter(|d| day_of(d).is_some()), "dead": false })),
            Ok((401, _)) => (None, serde_json::json!({ "dead": true })),
            Ok((s, _)) => return (None, serde_json::json!({ "note": format!("GitLab answered {s} when asked of its token") })),
            Err(e) => return (None, serde_json::json!({ "note": format!("GitLab could not be reached ({e})") })),
        };
        self.cache.gitlab_tokens.borrow_mut().insert(gl.id.clone(), (scopes.clone(), said.clone(), now + 600_000));
        (scopes, said)
    }

    /// A GitLab connection by its name (nothing: the first), and the one a job came through.
    fn gitlab_by(&self, id: &str) -> Option<&GitLab> { self.config.gitlabs().find(|g| g.id == id) }
    fn gitlab_of(&self, j: &Job) -> Option<&GitLab> { self.gitlab_by(&j.gitlab) }

    /// The connection whose webhook secret a request carries (each has its own).
    fn gitlab_signed(&self, req: &Request) -> Option<&GitLab> {
        let given = req.header("x-gitlab-token")?;
        self.config.gitlabs().find(|g| g.hook_secret.len() >= 16 && safe_eq(given.as_bytes(), g.hook_secret.as_bytes()))
    }

    /// Notes whether a cloud refused one of its permissions (`permissions.rs`) for a call just made: refused, it is kept
    /// (when, and what the cloud said) for the dashboard; allowed again, it is cleared.
    async fn note_permission<T>(&self, cloud: &str, id: &str, result: &Result<T>) {
        let key = format!("denied:{cloud}:{id}");
        match result {
            // (A refusal by the account's organization is no permission this control plane's role lacks: giving the
            // role more would change nothing.)
            Err(e) if aws::refusal(e).is_some_and(|r| matches!(r.by, aws::By::Organization | aws::By::OrganizationResources)) => {}
            Err(e) if ["AccessDenied", "UnauthorizedOperation", "not authorized", "Resource not accessible by integration"].iter().any(|d| e.contains(d)) => {
                let _ = put_json(self.store, &key, &serde_json::json!({ "at_ms": self.clock.now_ms(), "error": e.chars().take(300).collect::<String>() })).await;
            }
            Ok(_) => { if self.store.get(&key).await.ok().flatten().is_some() { let _ = self.store.delete(&key).await; } }
            Err(_) => {}
        }
    }

    /// A job whose machine never began it: its runner registration is withdrawn and it is placed again (elsewhere, or
    /// waiting for room).
    async fn again(&self, plane_url: &str, key: &str, j: &mut Job, why: &str) -> Result<()> {
        if self.unplace(key, j, why).await? { self.start(plane_url, j).await } else { Ok(()) }
    }

    /// A job taken off its machine (ended already) to wait for another, saying why: its runner withdrawn, and what the
    /// machine cost kept in its cost. Whether it was: not once its record holds another machine (see `keep_of_machine`).
    async fn unplace(&self, key: &str, j: &mut Job, why: &str) -> Result<bool> {
        let its = j.machine_id.clone();
        // What its machine cost until now stays in the job's cost (the next machine's is counted from its own start).
        if j.machine_id.is_some() {
            let now = self.clock.now_ms();
            let mut until_now = j.clone();
            until_now.ended_ms = Some(now);
            until_now.earlier_usd = 0.0;
            j.earlier_usd += job_usd(&until_now, now);
            // (The last twenty: a job GitHub holds for a day has a machine every quarter of an hour.)
            j.earlier.drain(..j.earlier.len().saturating_sub(19));
            j.earlier.push(Earlier { from_ms: j.launched_ms.unwrap_or(j.at_ms), to_ms: now, why: why.trim_end_matches("; trying again").to_string() });
            // Its rate and start go with it (the next machine sets its own): a job with none is charged what its
            // machines cost, `earlier_usd`, and nothing for its wait.
            (j.usd_per_hour, j.waiting_usd_per_hour, j.launched_ms) = (None, None, None);
        }
        self.withdraw_runner(j).await;
        if let (Some(id), Some(runner)) = (&j.machine_id, &j.runner) { let _ = self.store.delete(&format!("assign:{id}:{runner}")).await; }
        j.runner = None;
        j.runner_id = None;
        j.carrier_run_id = None;
        j.machine_id = None;
        j.machine_type = None;
        j.computer = None;
        // What its machine said (a spot machine taken back before it began anything) goes with the machine.
        (j.notice, j.interrupted) = (None, false);
        j.cloud = String::new();
        j.state = "waiting".into();
        j.error = Some(format!("waiting: {why}"));
        // (As `keep_own`, for what another request wrote of the job; what it wrote of the machine went with that.)
        let (written, merged) = self.write_job(key, &*j, Over::Machine(its.as_deref())).await?;
        if let Some(merged) = merged { (j.for_job, j.began) = (merged.for_job, merged.began) }
        Ok(written)
    }

    /// The GitHub App a job's event came through (jobs from before there could be several: the first), and the
    /// account its runners register with.
    fn app_of(&self, j: &Job) -> Option<&App> { self.app_by_id(j.app_id) }

    /// The App of a job or a route, by the one GitHub sent it through (one this control plane no longer has: none);
    /// the first, for one kept without it.
    pub(super) fn app_by_id(&self, id: Option<u64>) -> Option<&App> {
        match id { Some(id) => self.config.apps().find(|a| a.id == id), None => self.config.app.as_ref() }
    }

    /// Which runners can take a GitHub job: those with its label, in its organization (in its repository, for a person's).
    fn runners_of(&self, j: &Job) -> String {
        format!("{}|{}|{}", j.installation_id, j.label, if self.app_of(j).is_some_and(|a| a.owner_is_org) { "" } else { j.repo.as_str() })
    }

    fn owner_of(app: &App) -> Owner { Owner { org: app.owner_is_org, login: app.owner.clone() } }

    /// The organizations with a public repository allowed (Settings) whose default runner group refuses public
    /// repositories, so that GitHub would give those jobs to none of SuperCI's runners: each with the repositories
    /// allowed and GitHub's page to change it. None asked of GitHub without a public repository allowed; not known
    /// (GitHub not answering): not said.
    async fn public_blocked(&self) -> serde_json::Value {
        let mut out = vec![];
        for app in self.config.apps().filter(|a| a.owner_is_org) {
            let allowed: Vec<&String> = self.config.routing.public_repos.iter().filter(|p| p.split('/').next().is_some_and(|o| o.eq_ignore_ascii_case(&app.owner))).collect();
            if allowed.is_empty() { continue }
            let now = self.clock.now_ms();
            let token = async {
                let i = github::installations(self.http, app, now).await?.into_iter().next().ok_or("installed nowhere")?;
                self.installation_token(app, i.id).await
            };
            let known = self.cache.runner_groups.borrow().get(&app.owner).copied().filter(|(_, until)| before(now, *until)).map(|(ok, _)| ok);
            let reach = match known { Some(ok) => Ok(ok), None => match token.await { Ok(t) => self.public_reach(app, &t).await, Err(e) => Err(e) } };
            if let Ok(false) = reach { out.push(serde_json::json!({ "owner": app.owner, "repos": allowed, "page": github::default_group_page(&app.owner) })) }
        }
        serde_json::json!(out)
    }

    /// Whether a public repository's jobs can reach SuperCI's runners for an App's owner: a personal account's always
    /// (its runners are the repository's own); an organization's as its default runner group says, asked of GitHub at
    /// most every five minutes.
    async fn public_reach(&self, app: &App, token: &str) -> Result<bool> {
        if !app.owner_is_org { return Ok(true) }
        let now = self.clock.now_ms();
        if let Some((ok, until)) = self.cache.runner_groups.borrow().get(&app.owner).copied() { if before(now, until) { return Ok(ok) } }
        let ok = github::default_group_public(self.http, &app.api(), token, &app.owner).await?;
        self.cache.runner_groups.borrow_mut().insert(app.owner.clone(), (ok, now + 300_000));
        Ok(ok)
    }

    /// GitHub's page of the organization's default runner group, when that group leaves a GitHub job's repository out:
    /// GitHub then gives the job to none of SuperCI's runners. Asked of GitHub once for a repository's jobs, and good
    /// for five minutes (one left out, for one: its jobs start soon after it is let in). Not known: as the job was
    /// until now (a new one: not left out), for a minute.
    async fn left_out(&self, job: &Job) -> Option<String> {
        let app = self.app_of(job).filter(|a| a.owner_is_org && job.provider.is_empty())?;
        let now = self.clock.now_ms();
        let known = self.cache.left_out.borrow().get(&job.repo).copied().filter(|(_, until)| before(now, *until)).map(|(out, _)| out);
        let out = match known {
            Some(out) => out,
            None => {
                let group: Result<_> = async { github::default_group_of(self.http, &app.api(), &self.installation_token(app, job.installation_id).await?, &app.owner, &job.repo).await }.await;
                let (out, good_ms) = match group { Ok(Some(_)) => (false, 300_000), Ok(None) => (true, 60_000), Err(_) => (job.runner_group.is_some(), 60_000) };
                self.cache.left_out.borrow_mut().insert(job.repo.clone(), (out, now + good_ms));
                out
            }
        };
        out.then(|| github::default_group_page_of(app))
    }

    /// Why a job may not use its queue, if so: a fork's run in a queue that takes none, or a run its rules do not take
    /// (GitHub's record of the run read once per run; one that cannot be read refuses, in doubt). GitLab's jobs: its
    /// runners for a queue with rules take protected refs only (see `start_gitlab`).
    /// A runner of a queue that does not take every run asks, before the job GitHub gave it runs, whether it may (its
    /// job-started hook, see `aws::check_hook`): `ok`, or why not, which its job fails with. The job may be another
    /// than the one it was started for; what is judged is GitHub's own record of the run it is of, never the label.
    async fn runner_check(&self, req: &Request, url: &url::Url) -> Result<Response> {
        let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
        let Some(j) = self.by_runner(q.get("runner").map(String::as_str)).await? else { return Ok(nothing_here()) };
        if !j.check.as_deref().is_some_and(|c| c.len() >= 16 && q.get("t").is_some_and(|t| safe_eq(t.as_bytes(), c.as_bytes()))) { return Ok(nothing_here()) }
        let said: HashMap<String, String> = url::form_urlencoded::parse(&req.body).into_owned().collect();
        Ok(Response::text(200, &self.may_run(&j, &said).await.unwrap_or_else(|| "ok".into())))
    }

    /// Why the job a runner of `j`'s queue was given may not run there (None: it may). `said`: what the runner says
    /// of it (its repository, run, and whether its ref is a tag), read again from GitHub but for that last.
    async fn may_run(&self, j: &Job, said: &HashMap<String, String>) -> Option<String> {
        let queue = match self.config.queue_for(Some(&j.queue)) { Ok(q) => q, Err(why) => return Some(why) };
        // The job's own repository: an organization's runner takes any of its repositories' jobs with its label. As
        // GitHub sets it for the job, and read again below (GitHub's record of a run in it, with the App's token).
        let repo = said.get("repo").map(String::as_str).unwrap_or_default();
        if repo.split('/').count() != 2 || !repo.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b)) { return Some("its runner did not say the job's repository".into()) }
        if let Some(why) = self.config.pinned_elsewhere(&queue.name, repo) { return Some(why) }
        if let Some(why) = self.config.ruled_out(Some(repo), &j.cloud, j.region.as_deref(), j.cpu) { return Some(why) }
        let Some(run) = said.get("run").and_then(|r| r.parse::<u64>().ok()) else { return Some("its runner did not say the job's run".into()) };
        let facts = match self.github_for(j).await {
            Some((app, token)) => github::run_facts(self.http, &app.api(), &token, repo, run).await,
            None => Err("GitHub is not connected".into()),
        };
        match facts {
            Ok(f) => queue.allow.refuses(&queue.name, repo, &f, said.get("ref_type").map(|t| t == "tag")),
            Err(e) => Some(format!("could not read its run from GitHub ({e}), so {} cannot tell whether it may take it", queue.name)),
        }
    }

    /// Why the GitLab job a runner of ours began may not run in the queue of the job the runner was made for (None: it
    /// may, or that queue takes every run).
    async fn gitlab_running_refused(&self, gl: &GitLab, made_for: &str, ev: &gitlab::JobEvent) -> Result<Option<String>> {
        let Some(own) = get_json::<Job>(self.store, made_for).await? else { return Ok(None) };
        if own.queue.is_empty() { return Ok(None) }
        let queue = match self.config.queue_for(Some(&own.queue)) { Ok(q) => q, Err(why) => return Ok(Some(why)) };
        if let Some(why) = self.config.pinned_elsewhere(&queue.name, &ev.project) { return Ok(Some(why)) }
        if let Some(why) = self.config.ruled_out(Some(&ev.project), &own.cloud, own.region.as_deref(), own.cpu) { return Ok(Some(why)) }
        if !queue.allow.has_rules() && queue.allow.forks { return Ok(None) }
        Ok(match gitlab::job_facts(self.http, gl, ev.project_id, ev.job_id).await {
            Ok((f, tag)) => queue.allow.refuses(&queue.name, &ev.project, &f, Some(tag)),
            Err(e) => Some(format!("could not read its job from GitLab ({e}), so {} cannot tell whether it may take it", queue.name)),
        })
    }

    /// Whether a runner may still be started for one more refused job of `repo` this hour (and it is counted).
    async fn refused_room(&self, repo: &str) -> Result<bool> {
        let now = self.clock.now_ms();
        let key = format!("refused:{}:{}", repo.to_ascii_lowercase(), now / 3_600_000);
        for _ in 0..8 {
            let was = self.store.get(&key).await?;
            let n = was.as_deref().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            if n >= REFUSED_RUNNERS_PER_HOUR { return Ok(false) }
            if self.store.swap_until(&key, was.as_deref(), (n + 1).to_string(), Some((now / 3_600_000 + 2) * 3_600_000)).await? { return Ok(true) }
        }
        Err(format!("{key} kept changing while it was written"))
    }

    async fn queue_refuses(&self, queue: &Queue, job: &Job) -> Option<String> {
        let rules = queue.allow.has_rules();
        if !rules && queue.allow.forks { return None }
        if job.provider == "local" { return rules.then(|| format!("{} takes runs from GitHub that its rules allow, and this is a run from a computer", queue.name)) }
        let facts = match (job.provider.as_str(), self.gitlab_of(job), job.project_id) {
            ("gitlab", Some(gl), Some(project)) => gitlab::job_facts(self.http, gl, project, job.job_id).await.map(|(f, tag)| (f, Some(tag))),
            ("gitlab", ..) => Err("its GitLab is not connected any more".into()),
            _ => match self.github_for(job).await {
                Some((app, token)) => github::run_facts(self.http, &app.api(), &token, &job.repo, job.run_id).await.map(|f| (f, None)),
                None => Err("GitHub is not connected".into()),
            },
        };
        match facts {
            Ok((f, tag)) => queue.allow.refuses(&queue.name, &job.repo, &f, tag),
            Err(e) => Some(format!("could not read its {} ({e}), so {} cannot tell whether it may take it", if job.on_gitlab() { "job from GitLab" } else { "run from GitHub" }, queue.name)),
        }
    }

    /// A job's App and an installation token for its repository (None without the App, or if GitHub would not give one).
    async fn github_for(&self, j: &Job) -> Option<(&App, String)> {
        let app = self.app_of(j)?;
        Some((app, self.installation_token(app, j.installation_id).await.ok()?))
    }

    /// Whether a job's runner is up at GitHub and waiting for work (online, running nothing): its machine came up.
    /// (`github`: its App and a token for its repository, as asked for already.)
    async fn runner_waits(&self, j: &Job, github: &Option<(&App, String)>) -> bool {
        let (Some(id), Some((app, token))) = (j.runner_id, github) else { return false };
        github::runner_state(self.http, &app.api(), &token, &Self::owner_of(app), &j.repo, id).await.is_ok_and(|s| s == Some((true, false)))
    }

    /// Whether the App is installed anywhere (asked with its own key, at most once a minute).
    async fn installed(&self) -> bool { self.installed_since(60_000).await == Some(true) }

    /// The same, told from GitHub not saying just now (none). `yes_ms`: how long it is taken as said that it is.
    async fn installed_since(&self, yes_ms: u64) -> Option<bool> {
        // (None without an App, and nothing kept: an App made a moment later is asked of at once.)
        if self.config.app.is_none() { return Some(false) }
        let now = self.clock.now_ms();
        if let Some((said, at)) = *self.cache.installed.borrow() { if now.saturating_sub(at) < if said == Some(true) { yes_ms } else { 60_000 } { return said; } }
        let (mut said, mut apps) = (Some(false), self.config.apps());
        loop {
            let Some(app) = apps.next() else { break };
            match github::installations(self.http, app, now).await { Ok(i) if !i.is_empty() => { said = Some(true); break } Ok(_) => {} Err(_) => said = None }
        }
        self.cache.installed.replace(Some((said, now)));
        said
    }

    /// Connected when the control plane can assume the role and see the machine image.
    async fn verify_aws(&self, plane_url: &str, mut a: AwsConnection) -> Result<AwsConnection> {
        self.cache.creds.borrow_mut().remove(&a.role_arn);
        let check = async {
            let creds = self.aws_creds(plane_url, &a).await?;
            aws::latest_image(self.http, &a.region, &creds, &self.config.image_owner, &self.config.image_name, self.clock.now_ms()).await
        }.await;
        a.connected = check.is_ok();
        a.error = check.err().map(|e| e.chars().take(300).collect());
        let at = if a.name.is_empty() { "aws".to_string() } else { format!("aws:connection:{}", a.name) };
        put_json(self.store, &at, &a).await?;
        Ok(a)
    }

    /// The dashboard's report of the AWS role it made: with the connect token it set, for this control plane's own role,
    /// in the region it chose; each token is accepted once.
    async fn aws_callback(&self, req: &Request, plane_url: &str) -> Result<Response> {
        let (Some(token), Some(region)) = (&self.config.aws_connect_token, &self.config.aws_region) else { return Ok(Response::text(409, "no AWS connection in progress")) };
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let s = |k: &str| body[k].as_str().unwrap_or_default().to_string();
        if token.len() < 16 || !safe_eq(s("token").as_bytes(), token.as_bytes()) { return Ok(Response::text(403, "not this control plane's stack")); }
        let used = sha256_hex(token.as_bytes());
        if get_json::<String>(self.store, "aws_token_used").await?.as_deref() == Some(used.as_str()) { return Ok(Response::text(409, "this connect token was used already")); }
        let account_id = s("accountId");
        if account_id.len() != 12 || !account_id.bytes().all(|b| b.is_ascii_digit()) || s("roleArn") != role_arn(&account_id, &self.config.plane_id) || s("region") != *region {
            return Ok(Response::text(400, "unexpected account, role or region"));
        }
        let anew = !self.aws_connection().await?.is_some_and(|a| a.connected);
        let a = self.verify_aws(plane_url, AwsConnection { role_arn: role_arn(&account_id, &self.config.plane_id), account_id, region: region.clone(), name: String::new(), regions: vec![], connected: false, error: None }).await?;
        if a.connected && anew { self.met_aws_anew().await?; }
        if a.connected { put_json(self.store, "aws_token_used", &used).await?; }
        Ok(Response::json(&serde_json::json!({ "connected": a.connected, "error": a.error })))
    }

    /// Credentials for the connected role: a token this control plane signs as its own identity provider, exchanged with STS.
    pub(crate) async fn aws_creds(&self, plane_url: &str, a: &AwsConnection) -> Result<Credentials> {
        if a.role_arn.is_empty() { return self.config.aws_own_creds.clone().ok_or_else(|| "no AWS credentials in this runtime".to_string()); }
        self.aws_role(plane_url, &a.region, &a.role_arn, "plane", &runner_prefix(self.config.name(), &self.config.plane_id)).await
    }

    /// Credentials for one of the roles in an account connected from the web. For a person: `superci-plane-<id>-settings`,
    /// with which what they change in the account from the pages (its networks and buckets, copies of the image, its
    /// budget) is done, never by the control plane itself. For none: the role jobs' machines are started with. Each takes
    /// a token with a subject of its own, so neither can be used as the other.
    pub async fn aws_creds_for(&self, account_id: &str, region: &str, person: Option<&str>) -> Result<Credentials> {
        let (role, here) = (role_arn(account_id, &self.config.plane_id), self.address(""));
        match person {
            Some(p) => self.aws_role(&here, region, &format!("{role}-settings"), "settings", p).await,
            None => self.aws_role(&here, region, &role, "plane", &runner_prefix(self.config.name(), &self.config.plane_id)).await,
        }
    }

    async fn aws_role(&self, plane_url: &str, region: &str, role: &str, subject: &str, session: &str) -> Result<Credentials> {
        let now = self.clock.now_ms();
        // (A person's own session each, so that the account's log says whose change it was.)
        let kept = if subject == "plane" { role.to_string() } else { format!("{role} {session}") };
        if let Some(c) = self.cache.creds.borrow().get(&kept) { if before(now + 300_000, c.expires_at_ms) { return Ok(c.clone()); } }
        let signing = self.identity().await?.signing;
        let secs = now / 1000;
        let token = signing.jwt(&serde_json::json!({ "iss": plane_url, "sub": format!("{subject}:{}", self.config.plane_id), "aud": AUDIENCE, "iat": secs, "exp": secs + 300 }))?;
        let creds = aws::assume_role_with_web_identity(self.http, region, role, &token, session, now).await?;
        self.cache.creds.borrow_mut().insert(kept, creds.clone());
        Ok(creds)
    }

    async fn installation_token(&self, app: &App, installation_id: u64) -> Result<String> {
        let now = self.clock.now_ms();
        if let Some((t, until)) = self.cache.tokens.borrow().get(&installation_id) { if before(now, *until) { return Ok(t.clone()); } }
        let t = github::installation_token(self.http, app, installation_id, now).await?;
        self.cache.tokens.borrow_mut().insert(installation_id, (t.clone(), now + 45 * 60_000));
        Ok(t)
    }

    async fn webhook(&self, req: &Request, plane_url: &str) -> Result<Response> {
        if self.config.app.is_none() { return Ok(Response::text(401, "no app")) }
        // Signed by one of this control plane's Apps (each organization has its own): the event is that one's.
        let Some(app) = self.config.apps().find(|a| verify_hub_signature(&a.webhook_secret, &req.body, req.header("x-hub-signature-256"))) else { return Ok(Response::text(401, "bad signature")) };
        if req.header("x-github-event") == Some("installation") { return self.accepted(app, &req.body).await }
        if req.header("x-github-event") != Some("workflow_job") { return Ok(Response::text(202, "ignored")); }
        let payload: serde_json::Value = serde_json::from_slice(&req.body).map_err(|e| e.to_string())?;
        // The sweep keeps running after the first webhook (it asks for failed deliveries again).
        self.timer.wake_in(300_000).await?;
        // (A vendor's job: counted toward its free minutes.)
        self.count_vendor_job(&payload).await;
        // (And one a route sent there is kept among the jobs.)
        self.keep_there(&payload, app).await?;
        // (Every job's record, whatever ran it: see `history`.)
        self.keep_record(&payload).await;
        let ev = match github::our_job_among(&payload, &self.config.labels(), &app.owner) {
            Some(ev) => ev,
            // (One that names a label taken out of this CI waits for it, unless it was taken before: see `gone_labels`.)
            None => match self.gone_job(&payload, app).await? { Some(ev) => ev, None => return Ok(Response::text(202, "not ours")) },
        };
        // (Taken by another SuperCI's machine: kept, for the pages to say. Not kept, the next one is.)
        let _ = self.taken_beside(&ev).await;
        // A route job: answered here, with no machine (see `route`).
        if gone_labels::of_a_route(&ev.label) {
            match ev.action.as_str() {
                "queued" => self.route_queued(&ev, app).await?,
                "completed" => self.route_completed(&ev).await?,
                _ => {}
            }
            return Ok(Response::text(202, "ok"))
        }
        match ev.action.as_str() {
            "queued" if self.began_before(req, &ev, app).await => {}
            "queued" => self.launch(plane_url, &ev, app).await?,
            "in_progress" => self.started(plane_url, ev.job_id, ev.runner_name.as_deref()).await?,
            "completed" => self.completed(plane_url, &ev).await?,
            "waiting" => self.waiting(plane_url, &ev).await?,
            _ => {}
        }
        Ok(Response::text(202, "ok"))
    }

    /// Whether a queued job's event is one sent again (see `redeliver_failed`), or come long after its job was made
    /// (GitHub was behind with its events, someone pressed Redeliver on its page), for a job that waits no more: meanwhile
    /// it began on another job's machine, or ended. A machine for it would wait for nothing. Not known: it waits.
    async fn began_before(&self, req: &Request, ev: &github::JobEvent, app: &App) -> bool {
        // (A job GitHub held back till now, for an approval, is made long before as well: one question more, and it waits.)
        if ev.created_ms.is_none_or(|at| self.clock.now_ms().saturating_sub(at) <= TOLD_LATE_MS) {
            let Some(guid) = req.header("x-github-delivery") else { return false };
            if !matches!(self.store.get(&format!("redelivered:{guid}")).await, Ok(Some(_))) { return false }
        }
        let Ok(token) = self.installation_token(app, ev.installation_id).await else { return false };
        github::job_status(self.http, &app.api(), &token, &ev.repo, ev.job_id).await.is_ok_and(|s| matches!(s.as_str(), "in_progress" | "completed"))
    }

    /// What a job asks for, by its label as it is read now, and whose job it is. (A label that says something none has: nothing.)
    pub(super) fn asked_by(&self, j: &Job) -> Option<Spec> {
        self.config.parse_taken(&j.label).and_then(|said| said.ok()).map(|label| Spec { gitlab: j.on_gitlab(), gitea: j.on_gitea(), ..self.config.machine_for(&label) })
    }

    /// The rows a job may run on, as its queue's order has them, each with the machine it would have there and its
    /// price (AWS at its standard prices in us-east-1: no AWS call while a page is read).
    async fn estimate_rows(&self, j: &Job) -> Result<Vec<crate::estimate::Row>> {
        use crate::estimate::{Cost, Place, Row};
        let Some(spec) = self.asked_by(j) else { return Ok(vec![]) };
        let Ok(queue) = self.config.queue_for(spec.queue.as_deref()) else { return Ok(vec![]) };
        let aws = self.aws_connection().await?.is_some_and(|a| a.connected);
        let now = self.clock.now_ms();
        let records = &self.config.records;
        // (The default queue: the order, then the places connected since, as placement has them.)
        let mut order = queue.order.clone();
        if queue.name == self.config.default_queue() {
            let mut connected: Vec<String> = if aws { vec!["aws".into(), AWS_ON_DEMAND.into()] } else { vec![] };
            if self.own_containers() { connected.push(self.config.own_cloud.clone()) }
            connected.extend(self.config.launchers.iter().map(|a| a.cloud.clone()));
            connected.extend(self.config.sandbox_keys.iter().map(|(s, _)| s.word().to_string()));
            connected.extend(self.computer_runners());
            for c in connected { if !order.contains(&c) && !self.config.routing.known.contains(&c) && !self.config.routing.pool(&c).is_some_and(|p| p.off) { order.push(c) } }
        }
        // (And those that run it only when no other row does, see `Capacity::usual`: shown then, or where it went there.)
        let (mut rows, mut last) = (vec![], vec![]);
        for word in &order {
            if spec.cloud.as_deref().is_some_and(|c| !records.is_of(word, c)) { continue }
            let provider = records.provider_of(word);
            let mut is_last = false;
            let row = if let Some(v) = crate::vendors::vendor(word) {
                // (GitHub's own in a public repository: free, at the size it has there.)
                // (Its free minutes: as this month's pace uses them, Auto's worth of its price; and how many are left.)
                let (m, cost, (worth, free_min)) = match (j.public && v.word == "github", v.machine(&spec, false, now)) {
                    (true, _) => { let Some(m) = v.carrier_machine(&spec, true, now) else { continue }; (m, Cost::Free, (1.0, 0.0)) }
                    (false, Some(m)) => (*m, Cost::Service(v, m), self.vendor_worth(&j.repo, v, m).await?),
                    (false, None) => continue,
                };
                Row { place: Place { row: word.clone(), cpu: m.cpu }, name: v.name.into(), provider: Some(v.word.into()), arch: m.arch.into(), ram_gb: m.ram_gb, cost, worth, free_min }
            } else if provider == "aws" {
                if !aws && (word == "aws" || word == AWS_ON_DEMAND) { continue }
                let Ok(size) = Capacity::aws().fit(&spec) else { continue };
                let spot = word != AWS_ON_DEMAND && spec.spot != Some(false);
                let cost = crate::aws::standard_instance(spec.arch(), size.cpu).and_then(|i| crate::aws::listed_usd_per_hour(i, spec.os() == "windows", spot, "us-east-1", now))
                    .map_or(Cost::Unknown, |usd| Cost::PerHour { usd, increment_ms: 1000, minimum_ms: 60_000 });
                Row { place: Place { row: word.clone(), cpu: size.cpu }, name: cloud_name(word).into(), provider: Some("aws".into()), arch: spec.arch().into(), ram_gb: size.ram_gb, cost, worth: 1.0, free_min: 0.0 }
            } else if provider == crate::hosts::PROVIDER {
                let Ok(size) = Capacity::aws().fit(&spec) else { continue };
                // (Of another architecture than it asks for: it goes past them. But where it went there, before that changed.)
                if *word != j.cloud && self.goes_past(word, &crate::hosts::of_runner(self.store, word).await?, &spec, j.sized_public()).is_some() { continue }
                Row { place: Place { row: word.clone(), cpu: size.cpu }, name: word.clone(), provider: None, arch: spec.arch().into(), ram_gb: size.ram_gb, cost: Cost::Free, worth: 1.0, free_min: 0.0 }
            } else {
                // (Cloudflare's containers, Modal's, or a sandbox provider's machines.)
                let capacity = crate::sandboxes::Sandboxes::of(provider).map_or_else(|| capacity_of(provider), |s| s.capacity_on(self.plan_of(word)));
                let Ok(size) = capacity.fit(&spec) else { continue };
                is_last = capacity.last_for(&spec);
                let usd = match crate::sandboxes::Sandboxes::of(provider) { Some(s) => sandbox_usd_per_hour(s, size, now), None if provider == "cloudflare" => cloudflare_usd_per_hour(size, now), None => modal_usd_per_hour(size.cpu, size.ram_gb, now) };
                Row { place: Place { row: word.clone(), cpu: size.cpu }, name: cloud_name(provider).into(), provider: Some(provider.into()), arch: spec.arch().into(), ram_gb: size.ram_gb, cost: Cost::PerHour { usd, increment_ms: 1000, minimum_ms: 0 }, worth: 1.0, free_min: 0.0 }
            };
            if is_last { &mut last } else { &mut rows }.push(row);
        }
        let none = rows.is_empty();
        rows.extend(last.into_iter().filter(|r| none || r.place.row == j.cloud));
        Ok(rows)
    }

    /// What a job would take on each row that may run it (see `estimate`): shown with it, never used to place it.
    async fn estimates(&self, j: &Job) -> Result<Vec<crate::estimate::Estimate>> {
        if j.on_gitlab() || j.on_gitea() { return Ok(vec![]) }
        let rows = self.estimate_rows(j).await?;
        if rows.is_empty() { return Ok(vec![]) }
        let key = crate::estimate::job_key(&j.repo, workflow_of(j), &j.name);
        let peak = crate::history::memory_peak(self.store, &j.repo, workflow_of(j), &j.name).await?;
        let seen = crate::estimate::seen(self.store, &key, &rows, peak).await?;
        Ok(crate::estimate::estimate(&rows, &seen, self.clock.now_ms()))
    }

    /// Auto (a queue's `placement`): the places the order allows, ranked by what the job would come to on each (see
    /// `estimate::ranked`), with why; those that failed it before still last. As they are with nothing to weigh them,
    /// or its estimates not read.
    /// And what it took each row's time to be, to be checked as the job ends (see `estimate::check`); a job whose
    /// estimates missed by more than half more often than not lately follows the order, saying so.
    pub(super) async fn auto_order<T>(&self, queue: &Queue, j: &Job, spec: &Spec, places: Vec<T>, row: impl Fn(&T) -> &str) -> (Vec<T>, Option<String>, BTreeMap<String, u64>) {
        let Some(minute_usd) = queue.auto() else { return (places, None, BTreeMap::new()) };
        let key = crate::estimate::job_key(&j.repo, workflow_of(j), &j.name);
        if crate::estimate::misses(self.store, &key).await.is_ok_and(|m| m.untrusted()) {
            return (places, Some("Auto: its estimates missed by more than half lately, so the order".into()), BTreeMap::new())
        }
        let Ok(mut estimates) = self.estimates(j).await else { return (places, None, BTreeMap::new()) };
        self.busy(j, spec, &mut estimates, minute_usd).await;
        let rows: Vec<String> = places.iter().map(|p| row(p).to_string()).collect();
        let pace = self.pace(j).await.unwrap_or_default();
        let (order, why) = crate::estimate::ranked(&rows, &estimates, minute_usd, &pace);
        let predicted = if why.is_some() { crate::estimate::predicted(&rows, &estimates) } else { BTreeMap::new() };
        let mut each: Vec<Option<T>> = places.into_iter().map(Some).collect();
        // (Those that failed it before last, each part in its rank.)
        let (fresh, failed): (Vec<usize>, Vec<usize>) = order.into_iter().partition(|i| !j.failed_at.contains(&rows[*i]));
        (fresh.into_iter().chain(failed).filter_map(|i| each[i].take()).collect(), why, predicted)
    }

    /// What each computer row's room is worth to `j`'s run (see `estimate::busy_minutes`): its jobs not queued yet, as its
    /// workflow's runs usually queue them, each taken to ask what `j` asks; a computer with room for them all after `j`
    /// costs nothing. Not read is no fault: nothing added.
    async fn busy(&self, j: &Job, spec: &Spec, estimates: &mut [crate::estimate::Estimate], minute_usd: f64) {
        if j.run_id == 0 { return }
        let now = self.clock.now_ms();
        // (Its run's jobs to come, read once there is a computer row to weigh.)
        let mut coming = None;
        for e in estimates.iter_mut().filter(|e| self.config.records.provider_of(&e.row) == crate::hosts::PROVIDER) {
            if coming.is_none() { let Ok(c) = self.coming(j).await else { return }; coming = Some(c) }
            let coming = coming.as_deref().unwrap_or_default();
            if coming.is_empty() { return }
            let (Some(ends), Ok(mut hosts)) = (crate::estimate::ends_ms(e), crate::hosts::of_runner(self.store, &e.row).await) else { continue };
            // (Its own room first: a computer with none for it is not weighed for this.)
            if !crate::hosts::promise(&mut hosts, &spec, now, Some(j.public), &[]) { continue }
            e.busy_usd = minute_usd * crate::estimate::busy_minutes(ends, &coming, || crate::hosts::promise(&mut hosts, &spec, now, Some(j.public), &[]));
        }
    }

    /// When the jobs of `j`'s run not queued yet are expected to be (ms from now, soonest first), by its workflow's
    /// shape and when its run began.
    async fn coming(&self, j: &Job) -> Result<Vec<f64>> {
        let attempt = j.attempt.unwrap_or(0);
        let shape = crate::estimate::shape(self.store, &j.repo, workflow_of(j)).await?;
        if shape.jobs.is_empty() { return Ok(vec![]) }
        let ids: Vec<String> = self.store.list(&format!("runjob:{}:{}:", j.run_id, attempt)).await?.iter()
            .filter_map(|(k, _)| k.splitn(4, ':').nth(3).map(|id| format!("job:{id}"))).collect();
        let jobs: Vec<Job> = self.store.get_many(&ids).await?.into_iter().flatten().filter_map(|v| serde_json::from_str::<Job>(&v).ok()).collect();
        let queued: Vec<&String> = jobs.iter().map(|o| &o.name).collect();
        // (Its run began as its first job was queued, as its shape counts: the first of SuperCI's known, or as kept once
        // one of its jobs ended.)
        let first = jobs.iter().chain([j]).map(Job::waits_since).min().unwrap_or(j.at_ms);
        let kept = get_json::<u64>(self.store, &format!("runstart:{}:{}", j.run_id, attempt)).await?;
        let began = kept.map_or(first, |k| k.min(first));
        let now = self.clock.now_ms() as f64;
        let mut at: Vec<f64> = shape.jobs.iter().filter(|(n, _)| **n != j.name && !queued.contains(n)).map(|(_, p)| began as f64 + p.offset_ms - now).filter(|a| *a > -60_000.0).collect();
        at.sort_by(f64::total_cmp);
        Ok(at)
    }

    /// What `j`'s run still waits for besides it (see `estimate::Pace`): the jobs of SuperCI's in its attempt not ended
    /// yet, each by its typical time (on its runner, once it has one; else the fastest where it ran) less what it has
    /// run. None known: nothing.
    async fn pace(&self, j: &Job) -> Result<crate::estimate::Pace> {
        let mut pace = crate::estimate::Pace::default();
        if j.run_id == 0 { return Ok(pace) }
        let names: Vec<String> = self.store.list(&format!("runjob:{}:{}:", j.run_id, j.attempt.unwrap_or(0))).await?.iter()
            .filter_map(|(k, _)| k.splitn(4, ':').nth(3).filter(|id| *id != j.job_id.to_string()).map(|id| format!("job:{id}"))).collect();
        let now = self.clock.now_ms();
        for o in self.store.get_many(&names).await?.into_iter().flatten().filter_map(|v| serde_json::from_str::<Job>(&v).ok()) {
            if !(active(&o) || o.state == "waiting") { continue }
            let all = crate::estimate::summaries(self.store, &crate::estimate::job_key(&o.repo, workflow_of(&o), &o.name)).await?;
            let mine = all.iter().filter(|(_, s)| s.n > 0);
            let here = mine.clone().find(|(p, _)| p.row == o.cloud && o.cpu == Some(p.cpu));
            let Some(secs) = here.map(|(_, s)| s.seconds()).or_else(|| mine.map(|(_, s)| s.seconds()).min_by(f64::total_cmp)) else { continue };
            let left = ((secs * 1000.0) as u64).saturating_sub(o.started_ms.map_or(0, |s| now.saturating_sub(s)));
            if left > pace.ms { pace = crate::estimate::Pace { ms: left, job: o.name.clone() } }
        }
        // (Or, longer, what its workflow's runs usually leave it: the time before its run would end later.)
        if let Some(usual) = crate::estimate::shape(self.store, &j.repo, workflow_of(j)).await?.budget(&j.name).filter(|u| u.ms > pace.ms) { pace = usual }
        Ok(pace)
    }

    /// What Auto would have done with a job of a queue it is not on, that ran on `row` and succeeded, added to this
    /// month's (see `estimate::Would`): from the estimates before its own run is learned. Not kept is no fault.
    async fn tally_would(&self, j: &Job, row: &str) {
        let Ok(queue) = self.config.queue_for(Some(j.queue.as_str()).filter(|q| !q.is_empty())) else { return };
        if queue.auto().is_some() { return }
        let Ok(mut estimates) = self.estimates(j).await else { return };
        // (A job SuperCI started reaches a runner service only through a route job: not one of its rows here.)
        estimates.retain(|e| crate::vendors::vendor(&e.row).is_none());
        let Some((moved, usd, minutes)) = crate::estimate::would(row, &estimates, queue.minute_usd.unwrap_or(crate::estimate::MINUTE_USD)) else { return };
        let now = self.clock.now_ms();
        let key = format!("autowould:{}", label_rows::month_of(now));
        let Ok(mut all) = get_json::<BTreeMap<String, crate::estimate::Would>>(self.store, &key).await.map(Option::unwrap_or_default) else { return };
        let w = all.entry(queue.name.clone()).or_default();
        (w.jobs, w.moved, w.usd, w.minutes) = (w.jobs + 1, w.moved + u32::from(moved), w.usd + usd, w.minutes + minutes);
        let _ = self.store.put_until(&key, crate::io::json(&all), now + 62 * 86_400_000).await;
    }

    /// A run from a computer's job that ended, learned for its estimates (see `keep_record` for GitHub's): a success or
    /// a failure, on a machine of SuperCI's that began it.
    async fn learn_ended(&self, j: &Job, conclusion: Option<&str>) {
        let ok = match conclusion { Some("success") => true, Some("failure") => false, _ => return };
        let (Some(cpu), Some(began), Some(ended)) = (j.cpu, j.started_ms, j.ended_ms) else { return };
        let row = if j.cloud == "aws" && j.on_demand { AWS_ON_DEMAND.to_string() } else { j.cloud.clone() };
        if ok { self.tally_would(j, &row).await }
        let key = crate::estimate::job_key(&j.repo, workflow_of(j), &j.name);
        let _ = crate::estimate::learn(self.store, &key, &crate::estimate::Place { row, cpu }, ok, ended.saturating_sub(began), began.saturating_sub(j.waits_since()), self.clock.now_ms()).await;
    }

    /// A job's record once it has ended, with where it ran when a machine of SuperCI's ran it.
    async fn keep_record(&self, payload: &serde_json::Value) {
        let Some(mut r) = crate::history::of_event(payload) else { return };
        let job = get_json::<Job>(self.store, &format!("job:{}", r.job_id)).await.ok().flatten();
        if let Some(j) = job.clone() {
            // (Its wait, as it is counted everywhere: not what GitHub held it back for.)
            r.queued_ms = waits_since(j.at_ms, j.queued_ms, Some(r.started_ms));
            r.place = Some(crate::history::Place { runner: j.cloud, computer: j.computer, region: j.region, machine_type: j.machine_type, cpu: j.cpu });
        }
        let now = self.clock.now_ms();
        let _ = crate::history::keep(self.store, &r, now).await;
        // (Its workflow's shape: when it was queued after its run began, the run's first job queued as far as known,
        // and how long from then to its end. Its successes alone.)
        if r.run_id > 0 && r.conclusion.as_deref() == Some("success") {
            let begun = format!("runstart:{}:{}", r.run_id, r.attempt);
            let first = get_json::<u64>(self.store, &begun).await.ok().flatten().filter(|f| *f <= r.queued_ms);
            if first.is_none() { let _ = self.store.put_until(&begun, crate::io::json(&r.queued_ms), now + JOB_KEPT_MS).await; }
            let offset = r.queued_ms - first.unwrap_or(r.queued_ms);
            let _ = crate::estimate::shape_add(self.store, &r.repo, &r.workflow, &r.name, offset, r.ended_ms.saturating_sub(r.queued_ms), now).await;
        }
        // (A route's job: the name GitHub gave the key it was listed by, when its label went to that key alone in its run.)
        if r.run_id > 0 {
            let by: Vec<String> = r.labels.iter().map(|l| format!("{}{}:{}:", route_jobs::ROUTED, r.run_id, crate::estimate::key_part(l))).collect();
            let listed = self.store.list(&format!("{}{}:", route_jobs::ROUTED, r.run_id)).await.unwrap_or_default();
            let mut keys: Vec<&String> = listed.iter().filter(|(k, _)| by.iter().any(|b| k.starts_with(b))).map(|(_, v)| v).collect();
            keys.sort(); keys.dedup();
            if let [key] = keys[..] {
                let _ = self.store.put_until(&format!("{}{}", route_jobs::ROUTE_NAME, crate::estimate::job_key(&r.repo, &r.workflow, key)), r.name.clone(), now + crate::estimate::KEPT_MS).await;
            }
        }
        // (Learned from for estimates: a job that succeeded or failed, where it ran is known.)
        let ok = match r.conclusion.as_deref() { Some("success") => true, Some("failure") => false, _ => return };
        let Some(mut at) = estimate_place(&r, payload["repository"]["private"].as_bool() == Some(false)) else { return };
        // (AWS's first account's on-demand machines are its runner's word with `on_demand`: their own row here.)
        if at.row == "aws" && job.as_ref().is_some_and(|j| j.on_demand) { at.row = AWS_ON_DEMAND.into() }
        let key = crate::estimate::job_key(&r.repo, &r.workflow, &r.name);
        if let Some(j) = job.as_ref().filter(|j| ok && !j.there) { self.tally_would(j, &at.row).await }
        // (Auto's estimate where it ran, checked against its time: a success's alone.)
        if let Some(predicted) = job.as_ref().and_then(|j| j.auto_predicted.get(&at.row)).filter(|_| ok) {
            let _ = crate::estimate::check(self.store, &key, *predicted, r.ended_ms.saturating_sub(r.started_ms), now).await;
        }
        let _ = crate::estimate::learn(self.store, &key, &at, ok, r.ended_ms.saturating_sub(r.started_ms), r.started_ms.saturating_sub(r.queued_ms), now).await;
    }

    /// A GitLab project's job event: a pending job with this control plane's label in its tags gets a machine; later
    /// events say when it began and ended (the machine ends by itself after one job).
    async fn gitlab_webhook(&self, req: &Request, plane_url: &str) -> Result<Response> {
        if self.config.gitlabs().next().is_none() { return Ok(nothing_here()) }
        // Which connection it is from: the one whose secret it carries.
        let Some(gl) = self.gitlab_signed(req) else { return Ok(Response::text(401, "bad token")) };
        put_json(self.store, &last_event_key(&gl.id), &self.clock.now_ms()).await?;
        let Some(ev) = gitlab::job_event(&req.body) else { return Ok(Response::text(200, "ignored")) };
        self.gitlab_job_event(gl, ev, plane_url).await
    }

    /// A GitLab job's event: as GitLab sent it, or a waiting job GitLab never told of, found by asking (`untold_gitlab`).
    async fn gitlab_job_event(&self, gl: &GitLab, ev: gitlab::JobEvent, plane_url: &str) -> Result<Response> {
        self.timer.wake_in(300_000).await?;
        let key = format!("job:gl{}", gitlab::local(&gl.id, ev.job_id));
        // A project's path, told apart across connections (for the note that a job is run again).
        let project = if gl.id.is_empty() { ev.project.clone() } else { format!("{}:{}", gl.id, ev.project) };
        match ev.status.as_str() {
            "pending" => {
                if self.store.get(&key).await?.is_some() { return Ok(Response::text(200, "known")) }
                let (tags, status) = gitlab::job(self.http, gl, ev.project_id, ev.job_id).await?;
                if status != "pending" { return Ok(Response::text(200, "not pending")) }
                let ours: Vec<&String> = tags.iter().filter(|t| self.config.parse(t).is_some()).collect();
                let [label] = ours.as_slice() else {
                    if ours.is_empty() { self.gone_gitlab_job(gl, &ev, &tags).await? }
                    return Ok(Response::text(200, "not ours"))
                };
                let mut job = Job { job_id: ev.job_id, run_id: ev.pipeline_id, repo: ev.project.clone(), state: "launching".into(), at_ms: self.clock.now_ms(), label: label.to_string(),
                    provider: "gitlab".into(), gitlab: gl.id.clone(), project_id: Some(ev.project_id), tags: tags.clone(), name: ev.name.clone(), workflow: ev.stage.clone(), ..Default::default() };
                // Claimed once, however many deliveries arrive.
                if !self.store.put_if_absent(&key, crate::io::json(&job)).await? { return Ok(Response::text(200, "known")) }
                self.index_claim(&key, &job).await?;
                // Run again after AWS took its spot machine back: not on a spot machine this time.
                let again = rerun_key(&project, ev.pipeline_id, &ev.name);
                if self.store.get(&again).await?.is_some() {
                    job.no_spot = true;
                    job.after_reclaim = true;
                    self.store.delete(&again).await?;
                }
                self.start_soon(plane_url, &mut job).await?;
            }
            "running" | "success" | "failed" | "canceled" | "skipped" => {
                self.gone_gitlab_over(gl, &ev).await?;
                // The machine it runs on is its runner's, and a runner takes any job with its tags: the record that
                // follows the machine is the one of the job the runner was made for (as with GitHub's runners).
                let made_for = match ev.runner_id { Some(r) => get_json::<serde_json::Value>(self.store, &format!("glrunner:{}", gitlab::local(&gl.id, r))).await?.map(|v| (r, v["job"].as_u64())), None => None };
                let machine_key = made_for.and_then(|(_, job)| job).map(|id| format!("job:gl{}", gitlab::local(&gl.id, id))).unwrap_or(key.clone());
                let now = self.clock.now_ms();
                if ev.status == "running" {
                    // The runner that took it takes no other (a job that read its token gets nothing more with it).
                    let Some((r, _)) = made_for else { return Ok(Response::text(200, "not on a runner of ours")) };
                    let _ = gitlab::pause_runner(self.http, gl, r).await;
                    // The job it took may be another than its own, with the same tags: judged by its queue's rules from
                    // GitLab's record, and cancelled there if refused (a GitLab runner runs nothing outside the job's own
                    // container before its script, so this is the check GitHub's runners make with their hook).
                    if let Some(why) = self.gitlab_running_refused(gl, &machine_key, &ev).await? {
                        let _ = gitlab::cancel_job(self.http, gl, ev.project_id, ev.job_id).await;
                        if let Some(mut j) = get_json::<Job>(self.store, &key).await? { j.refused = Some(why.clone()); self.keep(&key, &j).await? }
                        return Ok(Response::text(200, &format!("refused: {why}")));
                    }
                    // What the job on the runner's machine runs for, for the cache there (see `machine_access`).
                    let at = format!("glrunner:{}", gitlab::local(&gl.id, r));
                    if let Some(mut v) = get_json::<serde_json::Value>(self.store, &at).await? {
                        v["running"] = serde_json::json!({ "job": ev.job_id, "project_id": ev.project_id, "project": ev.project, "ref": ev.git_ref, "tag": ev.tag, "default_branch": ev.default_branch });
                        put_json(self.store, &at, &v).await?;
                    }
                    if let Some(mut j) = get_json::<Job>(self.store, &machine_key).await? {
                        // Another job than the runner's own: this job's machine, still coming, is for the runner's
                        // job now (or for whichever job the runner's machine was for).
                        if machine_key != key {
                            if let Some(mut own) = get_json::<Job>(self.store, &key).await?.filter(|o| active(o) && !o.seen_in_progress) {
                                own.for_job = Some(j.for_job.unwrap_or(j.job_id));
                                self.keep(&key, &own).await?;
                            }
                        }
                        j.for_job = None;
                        j.state = "running".into();
                        j.seen_in_progress = true;
                        j.started_ms.get_or_insert(now);
                        self.keep(&machine_key, &j).await?;
                    }
                    return Ok(Response::text(200, "ok"));
                }
                if let Some((r, _)) = made_for {
                    // Its machine ends by itself after one job; its runner is removed.
                    if gitlab::delete_runner(self.http, gl, r).await.is_ok() { self.store.delete(&format!("glrunner:{}", gitlab::local(&gl.id, r))).await?; }
                    if let Some(mut j) = get_json::<Job>(self.store, &machine_key).await? {
                        // Its machine ran it to its end: how the job itself ended is its own (as a GitHub job's). One whose
                        // spot machine AWS took back failed for that, not for itself.
                        j.state = if ev.status == "canceled" { "cancelled" } else if j.interrupted && ev.status == "failed" { "failed" } else { "done" }.into();
                        j.conclusion = Some(gitlab_conclusion(&ev.status).into());
                        j.ended_ms.get_or_insert(now);
                        // AWS took its spot machine back: the job it was running is run again (GitLab makes a new
                        // job of it at once), at the next place in the order below AWS's spot machines.
                        if j.interrupted && ev.status == "failed" && j.rerun.is_none() {
                            put_json(self.store, &rerun_key(&project, ev.pipeline_id, &ev.name), &now).await?;
                            let asked = gitlab::retry_job(self.http, gl, ev.project_id, ev.job_id).await;
                            if asked.is_err() { self.store.delete(&rerun_key(&project, ev.pipeline_id, &ev.name)).await?; }
                            let again = self.again_said(&j).await;
                            j.error = Some(match &asked { Ok(()) => format!("AWS took back its spot machine; SuperCI ran the job again by itself, {again}"), Err(e) => format!("AWS took back its spot machine; not run again: {e}").chars().take(300).collect() });
                            j.rerun = Some(Rerun { job_id: ev.job_id, run_id: ev.pipeline_id, repo: ev.project.clone(), name: ev.name.clone(), state: if asked.is_ok() { "asked".into() } else { "not run again".into() }, at_ms: now });
                        }
                        self.settle(plane_url, &mut j).await;
                        self.keep(&machine_key, &j).await?;
                    }
                }
                // Its own record, when it ran elsewhere or nowhere: cancelled while it waited for room, or its machine
                // left idle (ended by the sweep, unless it takes another job first).
                if machine_key != key || made_for.is_none() {
                    // Cancelled before any runner took it and before it was known here (its events arrive side by
                    // side, and this one can be first): noted, so that its start, a moment behind, starts nothing.
                    if ev.runner_id.is_none() && ["canceled", "skipped"].contains(&ev.status.as_str()) && self.store.get(&key).await?.is_none() {
                        let _ = self.store.put(&format!("gone:{}", key.trim_start_matches("job:")), now.to_string()).await;
                    }
                    if let Some(mut own) = get_json::<Job>(self.store, &key).await? {
                        if own.state == "waiting" {
                            own.state = "cancelled".into();
                            own.ended_ms = Some(now);
                            self.keep(&key, &own).await?;
                        } else if own.state == "launching" && made_for.is_none() {
                            // Over while its machine is still being asked for: cancelled now. The start under way
                            // finds its record ended, asks for nothing more, and ends what it was given (see `keep`).
                            own.state = "cancelled".into();
                            own.began = true;
                            own.ended_ms = Some(now);
                            self.keep(&key, &own).await?;
                        } else if own.state == "launched" && !own.seen_in_progress {
                            match made_for.and_then(|(_, job)| job) {
                                Some(runners) => { own.over = true; own.for_job.get_or_insert(runners); }
                                None if own.over => {}
                                None => own.state = "orphan".into(),
                            }
                            self.keep(&key, &own).await?;
                            self.timer.wake_in(60_000).await?;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(Response::text(200, "ok"))
    }

    /// A GitLab runner of the job's own (GitLab has none for exactly one job): its token goes to the machine only; the
    /// runner is kept by id until it is removed, after its job or once its machine's time is up.
    async fn gitlab_runner(&self, gl: &GitLab, job: &mut Job) -> Result<String> {
        let mut tags = job.tags.clone();
        tags.sort();
        // (Its queue's rules name branches or tags: a runner GitLab gives protected refs' jobs only.)
        let protected = self.config.queue_for(Some(&job.queue)).is_ok_and(|q| !q.allow.branches.is_empty() || !q.allow.tags.is_empty());
        let (id, token) = gitlab::create_runner(self.http, gl, job.project_id.ok_or("a GitLab job without its project")?, &tags, self.config.name(), &self.config.plane_id, job.job_id, protected).await?;
        let noted = put_json(self.store, &format!("glrunner:{}", gitlab::local(&gl.id, id)), &serde_json::json!({ "id": id, "job": job.job_id, "gitlab": gl.id, "at_ms": self.clock.now_ms() })).await;
        // (One that could not be noted is nobody's to remove later: removed at once.)
        if let Err(e) = noted { let _ = gitlab::delete_runner(self.http, gl, id).await; return Err(e) }
        job.runner_id = Some(id);
        Ok(token)
    }

    /// Withdraws a job's runner registration, on GitHub or GitLab.
    async fn withdraw_runner(&self, j: &Job) {
        let Some(rid) = j.runner_id else { return };
        if j.on_gitea() { self.gitea_withdraw(j).await } else if j.on_gitlab() {
            if let Some(gl) = self.gitlab_of(j) { if gitlab::delete_runner(self.http, gl, rid).await.is_ok() { let _ = self.store.delete(&format!("glrunner:{}", gitlab::local(&gl.id, rid))).await; } }
        } else if let Some(app) = self.app_of(j) {
            if let Ok(t) = self.installation_token(app, j.installation_id).await { let _ = github::delete_runner(self.http, &app.api(), &t, &Self::owner_of(app), &j.repo, rid).await; }
            if let Some(name) = &j.runner { let _ = self.store.delete(&format!("runner:{name}")).await; }
        }
    }

    /// Before the sweep ends a machine that has begun nothing: its GitHub runner taken back first, which GitHub refuses
    /// while the runner is running a job. GitHub gives a waiting job to any idle runner with its label at any moment,
    /// also after it was asked whether this one was busy, the event that says so still on its way; once taken back,
    /// it gives it nothing more. True: the machine may be ended (taken back, or GitHub knows the runner no more, or it
    /// is no GitHub runner). False: GitHub refused, as the runner is running a job; or another job began on it since
    /// this copy was read, whose record holds the machine now (see `started`). An error: GitHub could not be asked.
    async fn let_go(&self, j: &mut Job) -> Result<bool> {
        if j.on_gitea() { return self.gitea_let_go(j).await }
        let (Some(app), Some(runner_id)) = (self.app_of(j), j.runner_id) else { return Ok(true) };
        if !j.provider.is_empty() { return Ok(true) }
        let whose = self.store.get(&format!("runner:{}", j.runner.as_deref().unwrap_or_default())).await.ok().flatten();
        if whose.is_some_and(|id| id != j.job_id.to_string()) { return Ok(false) }
        let token = self.installation_token(app, j.installation_id).await?;
        match github::delete_runner(self.http, &app.api(), &token, &Self::owner_of(app), &j.repo, runner_id).await {
            Err(e) if e.contains(": 422 ") => Ok(false),
            Err(e) if !e.contains(": 404 ") => Err(e),
            _ => {
                if let Some(name) = &j.runner { let _ = self.store.delete(&format!("runner:{name}")).await; }
                j.runner_id = None;
                Ok(true)
            }
        }
    }

    /// GitLab runners past their machine's time (and ones from before each job had its own, kept per tag set): removed.
    async fn sweep_gitlab_runners(&self, now: u64) -> Result<()> {
        if self.config.gitlabs().next().is_none() { return Ok(()) }
        for (key, v) in self.store.list("glrunner:").await? {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&v) else { continue };
            if v["at_ms"].as_u64().is_some_and(|at| now.saturating_sub(at) < (max_minutes("aws") as u64 + 10) * 60_000) { continue }
            // Removed at the connection it was made through; one whose connection is gone is only forgotten here.
            if let (Some(id), Some(gl)) = (v["id"].as_u64(), self.gitlab_by(v["gitlab"].as_str().unwrap_or_default())) { if gitlab::delete_runner(self.http, gl, id).await.is_err() { continue } }
            self.store.delete(&key).await?;
        }
        Ok(())
    }

    /// The AWS account machines run in: this control plane's own when it runs in AWS, else the one connected by role.
    pub(crate) async fn aws_connection(&self) -> Result<Option<AwsConnection>> {
        if let Some((account_id, region)) = &self.config.aws_own {
            if self.config.aws_runners_off { return Ok(None) }
            return Ok(Some(AwsConnection { account_id: account_id.clone(), region: region.clone(), role_arn: String::new(), connected: true, error: None, name: String::new(), regions: vec![] }));
        }
        get_json::<AwsConnection>(self.store, "aws").await
    }

    /// The connection of the AWS account a runner is in (none: not an AWS runner, or not connected).
    async fn aws_connection_of(&self, runner: &str) -> Result<Option<AwsConnection>> {
        let records = &self.config.records;
        match records.account_of(runner) {
            "aws" => self.aws_connection().await,
            account => get_json(self.store, &format!("aws:connection:{account}")).await,
        }
    }

    /// Every further AWS account's connection.
    async fn further_aws(&self) -> Result<Vec<AwsConnection>> {
        let mut all = vec![];
        let mut each = self.config.records.accounts.iter().filter(|a| a.provider == "aws");
        loop {
            let Some(a) = each.next() else { return Ok(all) };
            if let Some(c) = get_json::<AwsConnection>(self.store, &format!("aws:connection:{}", a.name)).await? { all.push(c) }
        }
    }

    /// The regions machines go to in AWS, in order (a further account's own; the dashboard's list, else the connection's region).
    fn aws_regions(&self, a: &AwsConnection) -> Vec<String> {
        if !a.regions.is_empty() { return a.regions.clone() }
        if !a.name.is_empty() { return vec![a.region.clone()] }
        if self.config.aws_regions.is_empty() { vec![a.region.clone()] } else { self.config.aws_regions.clone() }
    }

    /// The regions a place of AWS's (its spot machines, its on-demand ones) starts machines in, in order: its own, of
    /// those the control plane is set up in; else all of those. With `only` (a job's `region=`), that one alone, when
    /// it is among them; else none.
    fn place_regions(&self, a: &AwsConnection, place: &str, only: Option<&str>) -> Vec<String> {
        let all = self.aws_regions(a);
        let own: Vec<String> = self.config.routing.pool(place).map(|p| p.regions.iter().filter(|r| all.contains(r)).cloned().collect()).unwrap_or_default();
        let regions = if own.is_empty() { all } else { own };
        match only { Some(only) => regions.into_iter().filter(|r| r == only).collect(), None => regions }
    }

    /// Where a place asks for a job's spot machine, step by step. First only the pools within `aws::BAND` of what the
    /// job costs on the cheapest pool of any of its regions (the spot price for the speed; the first region's counted
    /// `HOME_FAVOUR` cheaper; a pool that lately had no machine left out), each region that has such pools, cheapest
    /// first; then each region whole, in the same order. A machine three times the price in one region is not asked
    /// for before a cheap one in the next. Each step: its region, the types it asks for, and the pools it leaves out.
    /// (One region: itself, whole. A region whose prices could not be read goes after those whose could; the first
    /// keeps its place unless another's are known to be lower.)
    async fn spot_steps(&self, a: &AwsConnection, place: &str, only: Option<&str>, types: &[String], os: &str, creds: &Credentials, out: &SpotOut, now: u64) -> Vec<(String, Vec<String>, Vec<(String, String)>)> {
        // (Not a region passed over for the machines it took back, see `spot_out`, while another is left.)
        let mut regions = self.place_regions(a, place, only);
        if regions.iter().any(|r| !out.region_out(a.account(), r)) { regions.retain(|r| !out.region_out(a.account(), r)) }
        if regions.len() < 2 { return regions.into_iter().map(|r| (r, types.to_vec(), vec![])).collect() }
        // (Every region's read side by side: in turn, three regions' were seconds of a job's start.)
        let mut seen = futures::future::join_all(regions.iter().enumerate().map(async |(i, r)| {
            // (Kept two minutes: a burst of jobs asks AWS once, and spot prices move by the hour.)
            let key = format!("{r}/{os}/{}", types.join(","));
            let kept = self.cache.spot_prices.borrow().get(&key).filter(|(_, until)| before(now, *until)).map(|(prices, _)| prices.clone());
            let prices = match kept {
                Some(prices) => prices,
                None => {
                    let offered = self.offered(r, types, creds, now).await;
                    let prices = aws::spot_prices(self.http, r, creds, &offered, os, now).await.unwrap_or_default();
                    self.cache.spot_prices.borrow_mut().insert(key, (prices.clone(), now + 120_000));
                    prices
                }
            };
            let avoid = self.pools_to_avoid(a.account(), r, out, now).await;
            let favour = if i == 0 { 1.0 - HOME_FAVOUR } else { 1.0 };
            // (A pool that lately had no machine counts for nothing here: it is asked last, in the region's own turn.)
            let worth: HashMap<(String, String), f64> = prices.iter().filter(|(pool, _)| !avoid.contains(pool)).map(|((t, z), p)| ((t.clone(), z.clone()), p / aws::speed(t) * favour)).collect();
            let best = worth.values().copied().reduce(f64::min);
            ((best.unwrap_or(if i == 0 { 0.0 } else { f64::MAX }), i), r.clone(), prices, worth)
        })).await;
        seen.sort_by(|(x, ..), (y, ..)| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut steps = vec![];
        if let Some(band) = seen.iter().filter_map(|(_, _, _, worth)| worth.values().copied().reduce(f64::min)).reduce(f64::min).map(|lowest| lowest * aws::BAND) {
            // (Near the cheapest: within the band. What is not is the rest of its region.)
            let within = |w: f64| w <= band;
            steps.extend(seen.iter().filter_map(|(_, r, prices, worth)| {
                let near = |pool: &(String, String)| worth.get(pool).is_some_and(|w| within(*w));
                let kinds: Vec<String> = types.iter().filter(|t| worth.keys().any(|pool| pool.0 == **t && near(pool))).cloned().collect();
                (!kinds.is_empty()).then(|| (r.clone(), kinds, prices.keys().filter(|pool| !near(pool)).cloned().collect()))
            }));
            // (Then each region whole where what is left in it costs least: its pools near the cheapest were asked.)
            seen.iter_mut().for_each(|((key, _), _, _, worth)| if let Some(rest) = worth.values().copied().filter(|w| !within(*w)).reduce(f64::min) { *key = rest });
            seen.sort_by(|(x, ..), (y, ..)| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        }
        steps.extend(seen.into_iter().map(|(_, r, ..)| (r, types.to_vec(), vec![])));
        steps
    }

    /// The current machine image in a region for a machine (Linux x64 or arm64, Linux with NVIDIA's drivers for GPUs,
    /// Windows), with its disk's size (looked up at most every six hours). Where its maker does not publish it, the
    /// account's own copy of it (see `images`). A region with neither is passed by (or waited for, when a job's label
    /// names it), and the kind asked for is noted for a person to copy in (`ImageAsked`).
    async fn image(&self, account: &str, region: &str, spec: &Spec, creds: &Credentials, now: u64) -> Result<(String, u32, String)> {
        let pattern = image_pattern(&self.config.image_name, spec, now);
        let key = format!("{region}/{pattern}");
        if let Some((image, _)) = self.cache.image.borrow().get(&key).filter(|(_, until)| before(now, *until)) { return Ok(image.clone()) }
        // The build this version pins; once its maker has deleted it, the oldest newer one, noted for the status.
        let kind = aws::image_flavor(&pattern);
        let pinned = aws::pinned_build(kind);
        let asked = format!("{IMAGE_ASKED}{account}:{region}:{kind}");
        let (id, gb, instead, name) = match aws::image_for(self.http, region, creds, &self.config.image_owner, &pattern, pinned, now).await {
            Err(e) if e.starts_with("no image ") => {
                self.image_asked(&asked, account, region, kind, now).await;
                return Err(format!("no {kind} runner image in {region}: {} copies it in", way(To::CopyImage { region, kind })))
            }
            r => r?,
        };
        let _ = self.store.delete(&asked).await;
        let note = format!("{IMAGE_LEFT}{kind}");
        let _ = match (instead, pinned) {
            (Some(used), Some(pinned)) => self.store.put(&note, serde_json::json!({ "kind": kind, "pinned": pinned, "used": used, "version": VERSION }).to_string()).await,
            _ => self.store.delete(&note).await,
        };
        // (Which one it is, for what is made on it: its kind and build.)
        let which = format!("{kind}-{}", aws::build_of(&name));
        self.cache.image.borrow_mut().insert(key, ((id.clone(), gb, which.clone()), now + 6 * 3_600_000));
        Ok((id, gb, which))
    }

    /// Notes that jobs asked for a kind of image where a region has none (see `ImageAsked`): once a minute at most,
    /// however many ask.
    async fn image_asked(&self, key: &str, account: &str, region: &str, kind: &str, now: u64) {
        let was: Option<ImageAsked> = get_json(self.store, key).await.ok().flatten();
        if was.as_ref().is_some_and(|w| before(now, w.last_ms + 60_000)) { return }
        let asked = ImageAsked { account: account.into(), region: region.into(), kind: kind.into(), first_ms: was.map_or(now, |w| w.first_ms), last_ms: now };
        let _ = self.store.put_until(key, crate::io::json(&asked), now + 14 * 86_400_000).await;
    }

    /// The types among these that a region has, in their order (asked at most every six hours). One a region does
    /// not have is then not asked for first with every job: AWS refuses it each time, and a spot machine's zones are
    /// chosen by the prices of the first type. Not known (AWS did not say): all of them, as given.
    async fn offered(&self, region: &str, types: &[String], creds: &Credentials, now: u64) -> Vec<String> {
        let key = format!("{region}/{}", types.join(","));
        if let Some((have, _)) = self.cache.types.borrow().get(&key).filter(|(_, until)| before(now, *until)) { return have.clone() }
        let have = match aws::offered_types(self.http, region, creds, types, now).await { Ok(have) if !have.is_empty() => have, _ => types.to_vec() };
        self.cache.types.borrow_mut().insert(key, (have.clone(), now + 6 * 3_600_000));
        have
    }

    /// The spot pools of a region (a type in a zone) noted in the last quarter of an hour as having no machine, or as
    /// having taken one back (see `pool_key`). Older notes are dropped.
    /// Pools not to ask at all now: a spot pool that had no machine, or took one back, within the last minute (the
    /// answer would be the same: said to this job a round ago, or to another queued with it), and a zone AWS does
    /// not offer a type in (noted for a day).
    async fn pools_to_skip(&self, account: &str, region: &str, spot: bool, now: u64) -> Vec<(String, String)> {
        let mut pools = vec![];
        let notes = aws_notes(account);
        if spot { for (key, at) in self.store.list(&format!("{notes}pool:{region}:")).await.unwrap_or_default() { if at.parse::<u64>().is_ok_and(|at| before(now, at + 60_000)) { pools.push(pool_of(&key)) } } }
        for (key, at) in self.store.list(&format!("{notes}unoffered:{region}:")).await.unwrap_or_default() {
            if at.parse::<u64>().is_ok_and(|at| before(now, at + 86_400_000)) { pools.push(pool_of(&key)) } else { let _ = self.store.delete(&key).await; }
        }
        pools
    }

    async fn pools_to_avoid(&self, account: &str, region: &str, out: &SpotOut, now: u64) -> Vec<(String, String)> {
        // (And those that took a machine back in the last half hour: see `spot_out`.)
        let mut pools: Vec<(String, String)> = out.pools.iter().filter(|(a, r, _, _)| a == account && r == region).map(|(_, _, kind, zone)| (kind.clone(), zone.clone())).collect();
        for (key, at) in self.store.list(&format!("{}pool:{region}:", aws_notes(account))).await.unwrap_or_default() {
            if at.parse::<u64>().is_ok_and(|at| before(now, at + 900_000)) { pools.push(pool_of(&key)) } else { let _ = self.store.delete(&key).await; }
        }
        pools
    }

    /// How many Modal Functions were preempted this month (UTC), and how many of their jobs were run again.
    async fn preempted(&self, now: u64) -> serde_json::Value {
        let since = month_start_ms(now);
        let count = |all: Vec<(String, String)>| all.into_iter().filter(|(_, v)| v.trim_matches('"').parse::<u64>().is_ok_and(|at| at >= since)).count();
        serde_json::json!({ "month": count(self.store.list(PREEMPTED).await.unwrap_or_default()), "rerun": count(self.store.list(PREEMPTED_RERUN).await.unwrap_or_default()) })
    }

    /// Where spot machines are passed over now, by the machines AWS took back lately, each noted with the pool it was
    /// in (its region, type and zone):
    ///
    /// - a pool that took one back within the last half hour is asked last, where others are asked at all;
    /// - a region where two different pools did within a quarter of an hour, less than half an hour ago, is passed
    ///   over while the job can go to another: AWS is short of machines there, not of one kind in one zone. (Two
    ///   machines of one pool, taken back together, say so of that pool alone.)
    ///
    /// So jobs stay on spot machines, a zone, a type or a region further on, and go down the order (to an on-demand
    /// machine, at two to three times the price) only when every region of theirs is passed over. A note from before
    /// the pool was noted says only when: two of those within a quarter of an hour pass spot over everywhere, as then.
    async fn spot_out(&self, now: u64) -> SpotOut {
        let (count, within, pause) = SPOT_PAUSE;
        let mut taken: Vec<(u64, Vec<String>)> = self.store.list("spot:interrupted:").await.unwrap_or_default().into_iter()
            .filter_map(|(k, v)| v.parse().ok().map(|at| (at, k.split(':').skip(4).map(str::to_string).collect()))).collect();
        taken.sort();
        let lately = |at: u64| now.saturating_sub(at) < pause;
        let (placed, unplaced): (Vec<&(u64, Vec<String>)>, Vec<&(u64, Vec<String>)>) = taken.iter().partition(|(_, pool)| pool.len() == 4);
        let everywhere = unplaced.windows(count).any(|w| w[count - 1].0.saturating_sub(w[0].0) <= within && lately(w[count - 1].0));
        // How many different pools of its account's region took a machine back in the quarter of an hour up to this one.
        let pools_then = |at: u64, account: &str, region: &str| placed.iter().filter(|(then, pool)| pool[0] == account && pool[1] == region && *then <= at && at - then <= within).map(|(_, pool)| pool).collect::<std::collections::BTreeSet<_>>().len();
        let mut out = SpotOut { everywhere, ..Default::default() };
        placed.iter().filter(|(at, _)| lately(*at)).for_each(|(at, pool)| {
            let taken = (pool[0].clone(), pool[1].clone(), pool[2].clone(), pool[3].clone());
            if !out.pools.contains(&taken) { out.pools.push(taken) }
            if pools_then(*at, &pool[0], &pool[1]) >= count && !out.region_out(&pool[0], &pool[1]) { out.regions.push((pool[0].clone(), pool[1].clone())) }
        });
        out
    }

    /// Where a job that lost its runner is run again, as its log and its record say it. One whose spot machine AWS
    /// took back: off spot machines, or, with nothing else in the order that can run it now (turned off, at a
    /// limit, not for its label), on a spot machine again: `place` passes spot over only for another place.
    async fn again_said(&self, j: &Job) -> &'static str {
        let (_, again) = lost_said(self.config.records.provider_of(&j.cloud));
        if self.config.records.provider_of(&j.cloud) != "aws" { return again }
        let spec = self.asked_by(j).unwrap_or_default();
        // (Its queue gone meanwhile: none of its rows, and it is said as any job lost is.)
        let queue = self.config.queue_for(spec.queue.as_deref()).unwrap_or_default();
        match self.place((j.provider != "local").then_some(j.repo.as_str()), &queue, &spec, j.on_gitlab(), true, &SpotOut::default(), false, &[], None, j.sized_public(), Comes::Else).await {
            Ok(Placement::Run(places, _)) if places.iter().any(|(c, _, _)| self.config.records.aws_spot(c)) => "on a spot machine again as nothing else in the order can run it",
            _ => again,
        }
    }

    /// A job whose spot machine AWS took back, its run finished: run again (GitHub makes a new attempt of that job and
    /// of those that need it), noted so the new attempt is not on a spot machine again. Whether it is settled.
    async fn run_again(&self, j: &mut Job, mut r: Rerun, now: u64) -> bool {
        let settled = async {
            if now.saturating_sub(r.at_ms) > 6 * 3_600_000 { return Some("not run again: its run was still going six hours later".to_string()) }
            // (Asked for already, with another job of its run that got here first: run again, whatever its new attempt
            // did since. Its run passing is then that attempt passing, not its run passing without it.)
            if self.store.get(&format!("rerun-asked:{}", r.job_id)).await.ok().flatten().is_some() { return Some("asked".into()) }
            // GitHub not answering now (a token, the run's status): asked again the next minute.
            let (app, token) = self.github_for(j).await?;
            let api = app.api();
            match github::run_status(self.http, &api, &token, &r.repo, r.run_id).await {
                // (A newer run of its workflow on its branch, still going: run again, this one would come after it,
                // and a workflow that cancels runs in progress would cancel that newer one.)
                // (It passed without the job: the job may fail, `continue-on-error`. A new attempt only costs a machine.
                // GitHub gives a run's conclusion once it has completed.)
                Ok((_, Some(c), _)) if c == "success" => return Some("not run again: its run passed without it".into()),
                Ok((s, _, Some(newer))) if s == "completed" => return Some(format!("not run again: its branch has a newer run of its workflow ({newer}), which running this one again would cancel where the workflow cancels runs in progress")),
                Ok((s, _, None)) if s == "completed" => {}
                Err(e) if e.contains(" 404 ") => return Some("not run again: its run is gone".into()),
                _ => return None,
            }
            // The other jobs of this run that wait to be run again: GitHub takes one request per attempt, so they
            // are asked for together (the run's failed jobs). Each is asked for once, whoever gets here first.
            let others: Vec<Rerun> = self.live_jobs().await.unwrap_or_default().into_iter().filter_map(|(_, o)| o.rerun)
                .filter(|o| o.state == "pending" && o.repo == r.repo && o.run_id == r.run_id && o.job_id != r.job_id).collect();
            let claim = |id: u64| format!("rerun-asked:{id}");
            match self.store.put_if_absent(&claim(r.job_id), now.to_string()).await { Ok(true) => {} Ok(false) => return Some("asked".into()), Err(_) => return None }
            for o in &others { let _ = self.store.put_if_absent(&claim(o.job_id), now.to_string()).await; }
            let _ = put_json(self.store, &rerun_key(&r.repo, r.run_id, &r.name), &now).await;
            for o in &others { let _ = put_json(self.store, &rerun_key(&r.repo, r.run_id, &o.name), &now).await; }
            let asked = if others.is_empty() { github::rerun_job(self.http, &api, &token, &r.repo, r.job_id).await } else { github::rerun_failed_jobs(self.http, &api, &token, &r.repo, r.run_id).await };
            let Err(e) = asked else { return Some("asked".into()) };
            let _ = self.store.delete(&rerun_key(&r.repo, r.run_id, &r.name)).await;
            for o in &others { let _ = self.store.delete(&rerun_key(&r.repo, r.run_id, &o.name)).await; }
            // Refused for good (the App may not, or GitHub will not run it again): said. Anything else: tried again.
            if e.contains("Resource not accessible") { return Some("not run again: GitHub's App may not (Actions: write; see Control plane → Permissions)".into()) }
            if [" 403 ", " 404 ", " 409 ", " 422 "].iter().any(|c| e.contains(c)) { return Some(format!("not run again: {e}")) }
            let _ = self.store.delete(&claim(r.job_id)).await;
            for o in &others { let _ = self.store.delete(&claim(o.job_id)).await; }
            None
        }.await;
        let Some(state) = settled else { return false };
        let (lost, again) = (lost_said(self.config.records.provider_of(&j.cloud)).0, self.again_said(j).await);
        j.error = Some(if state == "asked" { format!("{lost}; SuperCI ran the job again by itself, {again} (the run's next attempt)") } else { format!("{lost}; {state}") });
        // (Modal's counted for the month, see `preempted`.)
        if state == "asked" && self.config.records.provider_of(&j.cloud) == "modal" { let _ = put_json(self.store, &format!("{PREEMPTED_RERUN}{now}:{}", j.job_id), &now).await; }
        r.state = state;
        j.rerun = Some(r);
        true
    }

    /// How many other jobs of this control plane have a machine in AWS now, and how many had one until two minutes
    /// ago (AWS counts a machine against the account's limits a little longer than it runs).
    async fn aws_machines_up(&self, account: &str, job_id: u64) -> (usize, usize) {
        let now = self.clock.now_ms();
        let jobs: Vec<Job> = self.live_jobs().await.unwrap_or_default().into_iter().map(|(_, j)| j).collect();
        let theirs = |j: &&Job| j.job_id != job_id && self.config.records.account_of(&j.cloud) == account && j.machine_id.is_some();
        (jobs.iter().filter(theirs).filter(|j| active(j)).count(), jobs.iter().filter(theirs).filter(|j| !active(j) && j.ended_ms.is_some_and(|e| now.saturating_sub(e) < 120_000)).count())
    }

    /// Whether other jobs' GPU machines are up in that AWS account now (then a quota refusal means it is full, not that it is 0).
    async fn gpu_machines_up(&self, account: &str, job_id: u64) -> bool {
        let jobs: Vec<Job> = self.live_jobs().await.unwrap_or_default().into_iter().map(|(_, j)| j).collect();
        jobs.iter().any(|j| j.job_id != job_id && self.config.records.account_of(&j.cloud) == account && active(j) && self.config.parse_taken(&j.label).and_then(|s| s.ok()).is_some_and(|s| s.gpu.is_some()))
    }

    /// Its own network in an AWS region (made by the dashboard), looked up at most every ten minutes; without one
    /// (not made yet, or a role from before it could read networks), machines start in the region's default network.
    /// A region with a network of the account's own set in the dashboard uses that one (looked up the same way), or
    /// fails saying what is wrong with it: its machines never start anywhere else. AWS not answering is an error too
    /// (the job is tried again), not a reason to use the default network.
    async fn network(&self, a: &AwsConnection, region: &str, creds: &Credentials, now: u64) -> Result<Option<aws::Network>> {
        // Kept by account, region and what is set for it (a setting changed in the dashboard is used at once).
        // (The networks set in the dashboard are the first account's: a further one uses its own.)
        let given = self.config.aws_networks.get(region).filter(|_| a.name.is_empty());
        let key = match given { Some(g) => format!("{region} {}", serde_json::to_string(g).unwrap_or_default()), None => format!("{}{region}", aws_notes(a.account())) };
        if let Some((n, _)) = self.cache.network.borrow().get(&key).filter(|(_, until)| before(now, *until)) { return Ok(n.clone()) }
        let found = match given {
            Some(given) => aws::given_network(self.http, region, creds, given, now).await.map(Some),
            None => aws::find_network(self.http, region, creds, &self.config.plane_id, now).await,
        };
        self.note_permission(a.account(), "ReadNetwork", &found).await;
        let n = match found {
            Ok(n) => n,
            Err(e) if !self.config.aws_networks.contains_key(region) && ["AccessDenied", "UnauthorizedOperation", "not authorized"].iter().any(|d| e.contains(d)) => None,
            Err(e) => return Err(e),
        };
        self.cache.network.borrow_mut().insert(key, (n.clone(), now + if n.is_some() { 600_000 } else { 120_000 }));
        Ok(n)
    }

    /// Whether this control plane starts Cloudflare containers itself. (Set only where its runtime has them, a
    /// Cloudflare or a Modal control plane's: an AWS one never sets `Config::containers`.)
    fn own_containers(&self) -> bool { self.config.containers }

    /// Where a job's machine may go, by the order and limits set in the dashboard (see `Routing`): the places that can
    /// run it now, first to last. The job goes to the first; to the next when that one cannot start its machine.
    /// `no_spot`: AWS's spot machines are passed over when another place can run it (see `Job::no_spot`, `spot_out`);
    /// `out`: so are those of a place whose regions are all passed over.
    /// `no_function`: Modal's Functions likewise, for a job Modal preempted.
    /// `carry`: the job's repository, when it may go to a runner service through its carrier (a GitHub job, or a run
    /// from a computer, in a queue whose runners need not check the job they are given).
    /// The places connected: AWS's (spot and on-demand) and further accounts' runners, its own containers, each
    /// launcher's, the runners of your own computers (as they are added, whether or not a computer of theirs is on).
    async fn connected_places(&self) -> Result<Vec<String>> {
        let mut connected = vec![];
        if self.aws_connection().await?.is_some_and(|a| a.connected) { connected.extend(["aws".to_string(), AWS_ON_DEMAND.to_string()]) }
        let further: Vec<AwsConnection> = self.further_aws().await?.into_iter().filter(|a| a.connected).collect();
        for r in self.config.records.runners.iter().filter(|r| !r.gone && further.iter().any(|a| a.name == r.account)) { connected.push(r.name.clone()) }
        if self.own_containers() { connected.push(self.config.own_cloud.clone()) }
        for a in &self.config.launchers { if !connected.contains(&a.cloud) { connected.push(a.cloud.clone()) } }
        connected.extend(self.config.sandbox_keys.iter().map(|(s, _)| s.word().to_string()));
        connected.extend(self.computer_runners());
        Ok(connected)
    }

    /// The first AWS account connected where none was: see `Routing::met_anew`.
    async fn met_aws_anew(&self) -> Result<()> {
        for _ in 0..SETTINGS_TRIES {
            let (now, raw) = self.settings_now().await?;
            let mut next = now.clone();
            next.routing.met_anew("aws");
            if raw.is_none() || next.routing == now.routing { return Ok(()) }
            next.version = now.version + 1;
            if self.store.swap(SETTINGS, raw.as_deref(), crate::io::json(&next)).await? {
                *self.cache.settings.borrow_mut() = Some((self.clock.now_ms(), Some(next)));
                return Ok(())
            }
        }
        Ok(())
    }

    /// The places connected that the order never had, written into it (see `Routing::with_connected`), and every place
    /// in it noted as known: from then on the order is where jobs go, as it says. (An update to this version saves each
    /// CI's order as it was shown, with what was connected since: no job goes elsewhere for it.) Only in settings kept
    /// here: a CI with none yet has its order saved so at its first settings write (see `write_settings`).
    async fn save_connected(&self, connected: &[String]) -> Result<()> {
        for _ in 0..SETTINGS_TRIES {
            let (now, raw) = self.settings_now().await?;
            if raw.is_none() { return Ok(()) }
            let mut next = now.clone();
            if let Some(order) = next.routing.with_connected(connected) { next.routing.order = order }
            next.routing.knowing();
            if next.routing == now.routing { return Ok(()) }
            let default = next.routing.default_queue.clone().unwrap_or_else(|| STANDARD.into());
            keep_default((&now.routing, &now.records), &mut next.routing, &mut next.records, &default);
            next.version = now.version + 1;
            if self.store.swap(SETTINGS, raw.as_deref(), crate::io::json(&next)).await? {
                *self.cache.settings.borrow_mut() = Some((self.clock.now_ms(), Some(next)));
                return Ok(())
            }
        }
        Ok(())
    }

    /// (`whose`: the job's repository, by which it is held to the rules over this CI; none for a run from a computer.)
    async fn place(&self, whose: Option<&str>, queue: &Queue, spec: &Spec, gitlab: bool, no_spot: bool, out: &SpotOut, no_function: bool, failed_at: &[String], carry: Option<(&str, bool)>, public: Option<bool>, comes: Comes<'_>) -> Result<Placement> {
        let aws = self.aws_connection().await?.filter(|a| a.connected);
        let routing = &self.config.routing;
        let connected = self.connected_places().await?;
        // (A further AWS account's runners, with their connection.)
        let further: Vec<AwsConnection> = self.further_aws().await?.into_iter().filter(|a| a.connected).collect();
        // The job's queue (none named: the default one). One there is none of, or that a newer SuperCI keeps with what
        // this one does not know: the job fails, saying so.
        // The default queue: the order, as it has always been (the settings keep the two the same, see `keep_default`):
        // as set, the rows taken out passed over, and places connected since then after it (AWS's on-demand machines:
        // right after its spot ones). Any other: its rows, exactly, in its order (a row taken out of the default order
        // is none of its business).
        let (kept, default) = (!self.config.records.queues.is_empty(), queue.name == self.config.default_queue());
        let mut order: Vec<String> = if default { routing.order.iter().map(|p| p.cloud.clone()).collect() } else { queue.order.clone() };
        // (A place connected that the order never had: written into it now, as it is taken.)
        if let Some(o) = routing.with_connected(&connected).filter(|_| default) {
            order = o.iter().map(|p| p.cloud.clone()).collect();
            let _ = self.save_connected(&connected).await;
        }
        if kept && order.is_empty() { return Ok(Placement::Fail(format!("the queue {} has no runners yet: add one to it ({})", queue.name, way(To::FirstRunner(&queue.name))))) }
        // A label naming a provider means all of its runners, as the order has them.
        let candidates: Vec<String> = match &spec.cloud {
            Some(c) => {
                let v: Vec<String> = order.iter().filter(|o| self.config.records.is_of(o, c)).cloned().collect();
                // (A runner service not in the order is not yours to use; a cloud's own word says below what it lacks.)
                let service = crate::vendors::vendor(c);
                if v.is_empty() && (kept || service.is_some()) {
                    let has = Some(order.join(", ")).filter(|o| !o.is_empty()).unwrap_or_else(|| "none".into());
                    return Ok(Placement::Fail(format!("provider={c}: the queue {} has no {} runner (it has {has})", queue.name, service.map_or(cloud_name(c), |s| s.name))))
                }
                if v.is_empty() { vec![c.clone()] } else { v }
            }
            None => order,
        };
        if candidates.is_empty() { return Ok(Placement::Fail(format!("{NOTHING_CONNECTED}: connect one in the {} dashboard", self.config.name()))) }
        let Spent { month: spend, today, queue_month, queue_today } = self.spend().await?;
        // The rules over this CI: what they let it spend, the size its label asks for, and, for a job GitHub could give to
        // any runner of its queue, that all of those are where it may run.
        let rules = &self.config.rules;
        let own = rules.is_own(whose);
        let no = |why: String| if own { Placement::Refused(why) } else { Placement::Fail(why) };
        if let Some(why) = rules.refuses_label(whose, spec) { return Ok(no(why)) }
        if let Some(repo) = whose.filter(|_| !gitlab && rules.asks()) {
            // (Not a runner service's, which is no place connected: its machines have the service's own labels, which only a
            // route job gives.)
            let rows: Vec<(String, Vec<String>)> = candidates.iter().filter(|c| connected.contains(c)).filter(|c| !(default && routing.pool(c).is_some_and(|p| p.off))).map(|c| {
                let connection = if matches!(c.as_str(), "aws" | AWS_ON_DEMAND) { aws.as_ref() } else { further.iter().find(|a| a.name == self.config.records.account_of(c)) };
                (self.config.records.provider_of(c).to_string(), connection.map(|a| self.place_regions(a, c, spec.region.as_deref())).unwrap_or_default())
            }).collect();
            if let Some(why) = rules.refuses_queue(repo, &queue.name, &rows) { return Ok(no(why)) }
        }
        let jobs: Vec<Job> = self.live_jobs().await?.into_iter().map(|(_, j)| j).collect();
        // The limits reached on what machines may cost: the rules' over this CI, its own for the month and the day, its
        // queue's. At one, a job goes only where it adds nothing to it (your own computers, a runner service's free
        // minutes); with nothing to spend at all (free only), also where a cloud has free usage left. Each with whether it
        // is that, and as the job's error says it; one that was reached counts before one that is.
        let (month, day) = (spend.values().sum::<f64>() + 0.0, today.values().sum::<f64>() + 0.0);
        let (ci, of_queue) = (self.config.name().to_string(), format!("the queue {}", queue.name));
        let limits = [
            (&ci, Of::Ci, routing.monthly_usd, month, Within::Month), (&ci, Of::Ci, routing.daily_usd, day, Within::Day),
            (&of_queue, Of::Queue(&queue.name), queue.monthly_usd, by_queue(&queue_month, queue), Within::Month), (&of_queue, Of::Queue(&queue.name), queue.daily_usd, by_queue(&queue_today, queue), Within::Day),
        ];
        let reached: Vec<(bool, String)> = rules.spent(month, day, 0.0).map(|why| (false, why)).into_iter()
            .chain(limits.into_iter().filter_map(|(whose, of, cap, spent, within)| cap.filter(|cap| spent >= *cap).map(|cap| (cap == 0.0, limit_said(whose, cap, spent, within, &way(To::Spend(of, within)))))))
            .collect();
        let limit = reached.iter().find(|(free_only, _)| !free_only).or(reached.first());
        if let Some(max) = queue.max_jobs {
            if jobs.iter().filter(|j| (j.queue == queue.name || queue.was.contains(&j.queue)) && active(j)).count() as u32 >= max { return Ok(Placement::Wait(format!("waiting: the queue {} runs {max} at once", queue.name), Passed::default())) }
        }
        let (mut later, mut never, mut places) = (vec![], vec![], vec![]);
        // (Places that run it only when no other does, see `Capacity::usual`; and how many of `later` are such.)
        let (mut last, mut last_later) = (vec![], 0);
        let mut by_rule = false;
        let (mut computer_note, mut no_xcode, mut no_arch) = (None, None, None);
        // (Computers that will take it, or that somebody can have take it, by what they lack.)
        let mut lacking = vec![];
        // (Whether its run's route job sent it here, and what that said of the runner services it passed over: asked only
        // where the order has one.)
        let route = matches!(comes, Comes::Route);
        let sent = match comes {
            Comes::Label(run, label) if candidates.iter().any(|c| crate::vendors::vendor(c).is_some()) => self.store.get(&route_jobs::passed_key(run, label)).await?,
            _ => None,
        };
        let mut route_passed: Vec<String> = vec![];
        let mut each = candidates.iter();
        loop {
            let Some(cloud) = each.next() else { break };
            let name = cloud_name(cloud);
            if let Some(why) = self.config.ruled_out(whose, cloud, None, None) { by_rule = true; if !never.contains(&why) { never.push(why) } continue }
            let runner = match cloud.as_str() {
                "aws" | AWS_ON_DEMAND => aws.clone().map(|a| (Some(Capacity::aws()), Runner::Aws(a))),
                c if self.config.records.provider_of(c) == "aws" => further.iter().find(|a| a.name == self.config.records.account_of(c)).filter(|_| self.config.records.runners.iter().any(|r| r.name == c && !r.gone)).map(|a| (Some(Capacity::aws()), Runner::Aws(a.clone()))),
                // (Your own computers': as its computers say their room, below.)
                c if self.config.records.provider_of(c) == crate::hosts::PROVIDER => self.computer_runners().iter().any(|r| r == c).then_some((None, Runner::Hosts(Vec::new()))),
                c if self.config.records.launcher_word(c) == self.config.own_cloud && self.own_containers() => Some((Some(self.capacity_at(c)), Runner::Own)),
                c if crate::sandboxes::Sandboxes::of(c).is_some() => self.config.sandbox_key(c).map(|(s, k)| (Some(s.capacity_on(self.plan_of(c))), Runner::Sandbox(s, k.to_string()))),
                c => self.config.launchers.iter().find(|a| a.cloud == self.config.records.launcher_word(c)).map(|a| (Some(self.capacity_at(c)), Runner::Launcher(a.clone()))),
            };
            let is_last = runner.as_ref().is_some_and(|(capacity, _)| capacity.as_ref().is_some_and(|c| c.last_for(spec)));
            // Limits from the order: turned off, jobs at once, spend this month.
            let pool = routing.pool(cloud);
            if default && pool.is_some_and(|p| p.off) { never.push(format!("{name} is turned off")); continue }
            // (A Gitea job's machine starts from a script made here: where such a machine is, for now.)
            if spec.gitea && !["aws", crate::hosts::PROVIDER].contains(&self.config.records.provider_of(cloud)) { never.push(format!("{name} runs no Gitea jobs yet")); continue }
            // A runner service's row: its machine for the job, carried there by the repository's carrier, while it has
            // room (its free minutes, its budget) and fewer jobs than it runs at once.
            if let Some(v) = crate::vendors::vendor(cloud) {
                let first = places.is_empty();
                let Some((repo, public)) = carry else {
                    if !gitlab && first { route_passed.push(v.name.to_string()) }
                    let why = match &sent {
                        _ if gitlab => format!("{} takes only GitHub's jobs", v.name),
                        // (As its run's route job said, whichever services it passed over; nothing, as where Auto chose.)
                        Some(said) if said.is_empty() => format!("its run's route job did not send it to {}", v.name),
                        Some(said) => said.clone(),
                        None => format!("{} takes a job through a route job (`uses: {}`), and this one names {} itself", v.name, crate::route::USES, self.config.name()),
                    };
                    if !never.contains(&why) { never.push(why) }
                    continue
                };
                // (Why a route job passes it over, kept for the job it sends on.)
                let mut over = |why: String| { if route && first { route_passed.push(why.clone()) } why };
                // (A service that ties each machine to the job GitHub gave it takes no carried job, a run from a computer's; a
                // route job's jobs it takes, as GitHub gives them.)
                if !route && !v.carrier { never.push(format!("{} takes no runs from a computer: it ties each machine to the job GitHub gave it", v.name)); continue }
                let own = spec.on_github.filter(|_| v.word == "github" && spec.folder).and_then(crate::vendors::of_label).map(|(_, m)| *m);
                let Some(m) = own.or_else(|| v.carrier_machine(spec, public, self.clock.now_ms())) else { never.push(over(format!("{} has no machine for {}", v.name, spec.describe()))); continue };
                if let Some(why) = self.config.ruled_out(whose, cloud, None, Some(m.cpu)) { by_rule = true; never.push(over(why)); continue }
                if !route && !routing.carriers.iter().any(|r| r.eq_ignore_ascii_case(repo)) { never.push(format!("{} needs {repo}'s carrier ({})", v.name, way(To::Carrier))); continue }
                // (Its jobs at once: those carried here, or for a route, those GitHub says it has.)
                if let Some(max) = pool.and_then(|p| p.max_jobs) {
                    let running = if route { self.vendor_running(repo, v).await? } else { jobs.iter().filter(|j| j.cloud == *cloud && active(j)).count() as u32 };
                    if running >= max { later.push(over(format!("{} runs {max} at once", v.name))); continue }
                }
                // (GitHub's own machines for a public repository: free, whatever its minutes.)
                if !(public && v.word == "github") {
                    if let Some((why, lets)) = self.vendor_no_room(repo, v, false).await? { never.push(format!("{}{lets}", over(why))); continue }
                    // (At a limit: within what it gives for free, as one kept free only is anyway.)
                    if let Some((_, why)) = limit.filter(|_| pool.is_some_and(|p| !p.free_only())) {
                        if let Some((no, _)) = self.vendor_no_room(repo, v, true).await? { over(no); if !never.contains(why) { never.push(why.clone()) } continue }
                    }
                }
                places.push((cloud.clone(), Runner::Carrier(v, m), Size { cpu: m.cpu, ram_gb: m.ram_gb, disk_gb: 0, gpu: None }));
                continue
            }
            let account = self.config.records.account_of(cloud);
            // At a limit: your own computers; free only, also a cloud that gives something for free, while that lasts (one
            // that gives nothing never: its bill comes late, and says nothing was billed until then).
            if let Some((free_only, why)) = limit.filter(|_| self.config.records.provider_of(cloud) != crate::hosts::PROVIDER) {
                let gives = *free_only && ["cloudflare", "modal"].contains(&self.config.records.provider_of(cloud));
                if !gives || self.past_free(account, &spend).await? { if !never.contains(why) { never.push(why.clone()) } continue }
            }
            // Its cloud account's limit for the month, its providers together.
            if let Some(cap) = routing.account_usd.get(account) {
                if self.config.records.account_spend(spend.iter().map(|(c, u)| (c.as_str(), *u)), account) >= *cap {
                    let said = format!("the {} account reached its {} a month ({} raises it)", cloud_name(account), dollars(*cap), way(To::Spend(Of::Account(account), Within::Month)));
                    if !never.contains(&said) { never.push(said) }
                    continue
                }
            }
            if let Some(cap) = routing.account_daily_usd.get(account) {
                if self.config.records.account_spend(today.iter().map(|(c, u)| (c.as_str(), *u)), account) >= *cap {
                    let said = format!("the {} account reached its {} a day ({} raises it)", cloud_name(account), dollars(*cap), way(To::Spend(Of::Account(account), Within::Day)));
                    if !never.contains(&said) { never.push(said) }
                    continue
                }
            }
            // Free only (the runner, or its account): within what its cloud gives for free this month.
            if (pool.is_some_and(|p| p.free_only()) || routing.account_free.iter().any(|a| a == account)) && self.past_free(account, &spend).await? {
                // (The runner's own, or its account's: said once for the account, with its own command.)
                let said = if pool.is_some_and(|p| p.free_only()) { format!("{name} takes jobs only within its free usage, and this month's is used ({} lets it spend)", way(To::Spend(Of::Runner(cloud), Within::Month))) }
                    else { format!("the {} account takes jobs only within its free usage, and this month's is used ({} lets it spend)", cloud_name(account), way(To::Spend(Of::Account(account), Within::Month))) };
                if !never.contains(&said) { never.push(said) }
                continue
            }
            if let Some(cap) = pool.and_then(|p| p.monthly_usd).filter(|_| !pool.is_some_and(|p| p.free_only())) {
                if spend.get(cloud).copied().unwrap_or(0.0) >= cap { never.push(format!("{name} reached its {} a month ({} raises it)", dollars(cap), way(To::Spend(Of::Runner(cloud), Within::Month)))); continue }
            }
            if let Some(max) = self.most_at_once(cloud).filter(|&max| at_place(jobs.iter(), cloud) >= max) {
                // (Shared by the queues it is in: said so, when more than this one.)
                let sharing: Vec<String> = self.config.queues().into_iter().filter(|q| q.order.contains(cloud)).map(|q| q.name).collect();
                later.push(if sharing.len() > 1 { format!("{name} runs {max} at once, shared by {}", sharing.join(" and ")) } else { format!("{name} runs {max} at once") });
                last_later += usize::from(is_last);
                continue
            }
            // (A sandbox provider that said a moment ago that its account runs no more.)
            if crate::sandboxes::Sandboxes::of(cloud).is_some() && at_place(jobs.iter(), cloud) > 0 {
                let noted = self.store.get(&full_key(cloud)).await.ok().flatten();
                if let Some((_, said)) = noted.as_deref().and_then(|v| v.split_once(' ')).filter(|(until, _)| until.parse::<u64>().is_ok_and(|until| before(self.clock.now_ms(), until))) {
                    later.push(no_more(cloud, said));
                    continue
                }
            }
            // A label that names this provider, and none of its runners is added here: said as it is.
            let Some((capacity, mut runner)) = runner else {
                if spec.cloud.is_some() && !candidates.iter().any(|c| connected.contains(c)) { return Ok(Placement::Fail(format!("its label needs {} runners, which this control plane has not added", cloud_name(spec.cloud.as_deref().unwrap_or(cloud))))) }
                never.push(format!("{name} is not connected"));
                continue
            };
            // (A GitLab job's steps run in Docker, unless they run on the machine itself: see `Spec::on_machine`.)
            let direct = spec.on_machine();
            if gitlab && !direct && self.config.records.provider_of(cloud) == "modal" { never.push("Modal runs no Docker (GitLab jobs run in Docker, but for one whose tag names an image: image=ubuntu-slim)".into()); continue }
            if gitlab && crate::sandboxes::Sandboxes::of(cloud).is_some() { never.push(format!("{name} runs no GitLab jobs yet")); continue }
            // (Its Functions are deployed ahead, each with its image.)
            if spec.folder && self.config.records.modal_function(cloud) { never.push(format!("{name} runs no images made from a repository's folder (image={}): Modal's sandboxes do", spec.own_image().unwrap_or_default())); continue }
            if direct && self.config.records.modal_function(cloud) { never.push(format!("{name} runs no GitLab jobs: Modal's sandboxes do")); continue }
            let size = match capacity {
                Some(capacity) => match capacity.fit(spec) { Ok(size) => size, Err(why) => {
                    // (A larger plan of its provider's has it: how to say so.)
                    let larger = crate::sandboxes::Sandboxes::of(cloud).filter(|s| s.capacity().fit(spec).is_ok()).map(|_| format!(" on its plan as set here (change it: {})", way(To::Plan(cloud))));
                    never.push(format!("{name} runs {why}{}", larger.unwrap_or_default()));
                    continue
                } },
                // Your own computers: as one of those that are on, with room for it now, has it; none, it waits for
                // them (off, or busy), or none ever could (too large for each).
                None => {
                    let hosts = crate::hosts::of_runner(self.store, cloud).await?;
                    match crate::hosts::fit(&hosts, spec, self.clock.now_ms(), public) {
                        Ok(size) => { runner = Runner::Hosts(hosts); size }
                        Err((temporary, why)) => {
                            // (An Xcode somebody can install is all its Macs lack: which Mac, and where to get it.)
                            let lacks = why.contains(crate::spec::NO_XCODE).then(|| crate::xcodes::lacking(&hosts, spec, self.clock.now_ms())).flatten();
                            // (Or its architecture is, or how little they give a job: what each is, and who can change it. Not
                            // where the label or a rule keeps it off them all the same.)
                            let arch = if temporary || spec.region.is_some() || self.config.ruled_out(whose, cloud, None, spec.cpu).is_some() { None } else { crate::archs::lacking(cloud, &hosts, spec, public, self.clock.now_ms()) };
                            let reason = match (&lacks, &arch) {
                                (Some((version, said)), _) => format!("{said} ({})", crate::xcodes::page(version)),
                                (_, Some(arch)) => arch.said(),
                                _ => format!("{name} {why}"),
                            };
                            // (Somebody said that such jobs may go past them: no news, then.)
                            let fine = arch.as_ref().is_some_and(|a| routing.arch_fine.contains(&a.key()));
                            if places.is_empty() && !fine {
                                computer_note.get_or_insert_with(|| if lacks.is_some() { format!("Not the first choice: {reason}") } else { reason.clone() });
                                if no_xcode.is_none() { no_xcode = lacks }
                                if no_arch.is_none() { no_arch = arch.clone() }
                            }
                            match arch.filter(|a| a.changes()) {
                                Some(arch) => lacking.push(arch),
                                None => if temporary { later.push(reason) } else { never.push(reason) },
                            }
                            continue
                        }
                    }
                },
            };
            if let Some(why) = self.config.ruled_out(whose, cloud, None, Some(size.cpu)) { by_rule = true; if !never.contains(&why) { never.push(why) } continue }
            // (At AWS: in the regions they allow, and no others.)
            if let Runner::Aws(a) = &mut runner {
                a.regions = rules.regions(whose, self.aws_regions(a));
                if a.regions.is_empty() { by_rule = true; never.push(format!("{name} is set up in no region its account's rules allow")); continue }
            }
            // What its machine could cost over the longest job its queue allows must fit in what is left of each limit
            // for the day (the CI's, its account's, its queue's): one start never crosses one. (AWS's: as on-demand, the
            // most it is; its GPUs at Modal's list prices, near AWS's.)
            let usd_per_hour = match self.config.records.provider_of(cloud) {
                "aws" => aws::on_demand_usd_per_hour(size.cpu, size.ram_gb, self.clock.now_ms()) + modal_gpu_usd_per_hour(size.gpu, self.clock.now_ms()),
                "cloudflare" => cloudflare_usd_per_hour(size, self.clock.now_ms()),
                crate::hosts::PROVIDER => 0.0,
                p => match crate::sandboxes::Sandboxes::of(p) { Some(s) => sandbox_usd_per_hour(s, size, self.clock.now_ms()), None => modal_price(size, self.config.records.modal_function(cloud), self.clock.now_ms()) },
            };
            let minutes = self.machine_minutes(cloud, &queue.name);
            let most = usd_per_hour * minutes as f64 / 60.0;
            // (Nothing, on your own computers: no limit keeps a job from them.)
            if let Some(why) = rules.spent(month, day, most).filter(|_| most > 0.0) { if !never.contains(&why) { never.push(why) } continue }
            let limits = [
                (routing.daily_usd, day, format!("{}'s", self.config.name()), Of::Ci),
                (routing.account_daily_usd.get(account).copied(), self.config.records.account_spend(today.iter().map(|(c, u)| (c.as_str(), *u)), account), format!("the {} account's", cloud_name(account)), Of::Account(account)),
                (queue.daily_usd, by_queue(&queue_today, queue), format!("the queue {}'s", queue.name), Of::Queue(&queue.name)),
            ];
            if let Some((cap, spent, whose, of)) = limits.into_iter().find_map(|(cap, spent, whose, of)| cap.filter(|cap| most > 0.0 && spent + most > *cap).map(|cap| (cap, spent, whose, of))) {
                never.push(format!("{name}'s machine (${usd_per_hour:.2} an hour) could cost ${most:.2} over the longest job {} allows ({}), more than is left of {whose} {} a day (${:.2}): a shorter longest job ({}) or a higher limit ({}) makes room",
                    queue.name, minutes_said(minutes), dollars(cap), (cap - spent).max(0.0), way(To::Minutes(&queue.name)), way(To::Spend(of, Within::Day))));
                continue
            }
            // Its label names an AWS region: AWS's runners that start machines there, and no others.
            if let Some(region) = &spec.region {
                match &runner {
                    Runner::Aws(a) if !self.place_regions(a, cloud, Some(region)).is_empty() => {}
                    Runner::Aws(_) => { never.push(format!("{name} starts no machines in {region}")); continue }
                    _ => { never.push(format!("{name} is not AWS (region={region})")); continue }
                }
            }
            // Its label asks for an on-demand machine: not AWS's spot ones.
            if self.config.records.aws_spot(cloud) && spec.on_demand() { never.push("AWS spot machines are not asked for (spot=false)".into()); continue }
            // (Nor preemptible Functions.)
            if self.config.records.modal_function(cloud) && small(spec) { never.push("Modal's Functions run in one image, not in ubuntu-slim".into()); continue }
            if self.config.records.modal_function(cloud) && spec.on_demand() { never.push("Modal's Functions are not asked for (spot=false)".into()); continue }
            if is_last { &mut last } else { &mut places }.push((cloud.clone(), runner, size));
        }
        // Nothing else runs it, now or once there is room: those that run it only then.
        if places.is_empty() && later.len() == last_later { places = last }
        // Nor does anything else, now: it waits for the computers that get ready for such jobs. With none, and nothing else
        // that ever will, for somebody to have one take it, where it can only wait at GitHub: a cloud's machine fails it
        // there at once, and says what to do (see `fail_fast`).
        if places.is_empty() {
            let fails = || connected.iter().any(|c| self.config.records.provider_of(c) != crate::hosts::PROVIDER);
            let soon = lacking.iter().any(|a| a.soon);
            let label = if default { self.config.label.clone() } else { format!("{}/queue={}", self.config.label, queue.name) };
            if soon { lacking.retain(|a| a.soon) }
            let waits = soon || later.is_empty() && !fails();
            // (What it waits for alone: not beside a place it goes to once there is room.)
            no_arch = lacking.first().filter(|_| waits && later.is_empty()).cloned();
            if waits { &mut later } else { &mut never }.extend(lacking.iter().map(|a| a.said_how(&label, &queue.name)));
        }
        // Spot is passed over only when something else can take the job: with nothing else, a spot machine it is.
        let all_out = |runner: &Runner, place: &str| matches!(runner, Runner::Aws(a) if self.place_regions(a, place, spec.region.as_deref()).iter().all(|r| out.region_out(a.account(), r)));
        let passed = |(c, runner, _): &(String, Runner, Size)| (no_spot || all_out(runner, c)) && self.config.records.aws_spot(c);
        if places.iter().any(|p| !passed(p)) { places.retain(|p| !passed(p)) }
        // (And Functions, for a job Modal preempted.)
        if no_function && places.iter().any(|(c, _, _)| !self.config.records.modal_function(c)) { places.retain(|(c, _, _)| !self.config.records.modal_function(c)) }
        // Places that failed this job before come after those that have not (still in order among themselves).
        places.sort_by_key(|(c, _, _)| failed_at.contains(c));
        let routed = sent.is_some();
        let route = if route_passed.is_empty() { None } else if route { Some(route_passed.join("; ")) } else {
            sent.or_else(|| Some(format!("{} passed over: {} a job through a route job (`uses: {}`), and this one names {} itself",
                route_passed.join(" and "), if route_passed.len() == 1 { "it takes" } else { "they take" }, crate::route::USES, self.config.name()))).filter(|said| !said.is_empty())
        };
        // (At a limit, what a job waits for is all that costs nothing: said with the limit.)
        let limit = limit.map(|(_, why)| why.clone()).filter(|why| never.contains(why));
        let at_limit = limit.is_some();
        let passed = Passed { computer: computer_note, route, routed, xcode: no_xcode, arch: no_arch, limit };
        Ok(if !places.is_empty() { Placement::Run(places, passed) }
            else if !later.is_empty() { Placement::Wait(format!("waiting: {}{}", later.join("; "), and(&passed.limit)), passed) }
            else if at_limit && never.len() == 1 { Placement::Fail(never.remove(0)) }
            else {
                // (A name that may be a registry's image, which this control plane was not told of.)
                let given = spec.own_image().filter(|i| spec.folder && !i.contains('/') && spec.os() == "linux").map(|i| format!(". If {i} is a container image, give it to this control plane: {}", way(To::NameImage { name: Some(i), reference: None })));
                let why = format!("nowhere to run {}: {}{}", spec.describe(), never.join("; "), given.unwrap_or_default());
                if by_rule { no(why) } else { Placement::Fail(why) }
            })
    }

    /// One call to a launcher, with a token this control plane signs for it alone.
    async fn launcher_call(&self, plane_url: &str, a: &Launcher, path: &str, body: serde_json::Value) -> Result<serde_json::Value> {
        let secs = self.clock.now_ms() / 1000;
        let token = self.identity().await?.signing.jwt(&serde_json::json!({ "iss": plane_url, "sub": format!("plane:{}", self.config.plane_id), "aud": a.url, "iat": secs, "exp": secs + 120 }))?;
        let req = Request::new("POST", &format!("{}{path}", a.url)).with_header("authorization", &format!("Bearer {token}"))
            .with_header("content-type", "application/json").with_body(body.to_string());
        let r = self.http.send(req).await?;
        if r.status >= 300 {
            // What it said (FastAPI's `detail`), else its answer as it came.
            let said = serde_json::from_slice::<serde_json::Value>(&r.body).ok().and_then(|v| v["detail"].as_str().map(str::to_string)).unwrap_or_else(|| r.body_text());
            return Err(format!("{} launcher: {} {}", a.cloud, r.status, said.chars().take(300).collect::<String>()));
        }
        let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|e| format!("{} launcher: {e}", a.cloud))?;
        // (What its cloud said beside its answers, kept for the status.)
        let said: Vec<String> = v["cloud_says"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect();
        if !said.is_empty() { self.keep_said(&a.cloud, &said).await }
        Ok(v)
    }

    /// Keeps what `cloud` said (see `CLOUD_SAYS_KEY`): once each, the newest ten. Not kept is no fault of the call.
    async fn keep_said(&self, cloud: &str, said: &[String]) {
        let mut kept: Vec<serde_json::Value> = self.store.get(CLOUD_SAYS_KEY).await.ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let before = kept.len();
        kept = said.iter().map(|s| serde_json::json!({ "cloud": cloud, "said": s })).fold(kept, |mut kept, one| { if !kept.contains(&one) { kept.push(one) } kept });
        if kept.len() == before { return }
        let from = kept.len().saturating_sub(10);
        let _ = self.store.put(CLOUD_SAYS_KEY, serde_json::Value::from(kept.split_off(from)).to_string()).await;
    }

    /// Ends the machine that ran (or would have run) a job, wherever it is.
    /// An AWS machine's cost once it ended, at the prices AWS billed: its zone's spot prices over its time (or its
    /// on-demand price), its disk and its public address. Left as an estimate if AWS cannot say.
    async fn settle(&self, plane_url: &str, j: &mut Job) {
        if self.config.records.provider_of(&j.cloud) != "aws" || j.cost_usd.is_some() { return }
        let (Some(region), Some(kind), Some(end)) = (j.region.clone(), j.machine_type.clone(), j.ended_ms) else { return };
        let Ok(Some(a)) = self.aws_connection_of(&j.cloud).await else { return };
        let Ok(creds) = self.aws_creds(plane_url, &a).await else { return };
        let (from, now) = (j.launched_ms.unwrap_or(j.at_ms), self.clock.now_ms());
        let hours = end.saturating_sub(from).max(60_000) as f64 / 3_600_000.0;
        let spec = self.config.parse_taken(&j.label).and_then(|s| s.ok()).map(|s| self.config.machine_for(&s)).unwrap_or_default();
        let machine = match j.zone.as_deref() {
            Some(zone) if !(spec.on_demand() || j.on_demand) => aws::spot_cost(self.http, &region, zone, &creds, &kind, spec.os(), from, end, now).await,
            _ => { let p = aws::on_demand_price(self.http, &creds, &region, &kind, spec.os(), now).await; self.note_permission(a.account(), "Prices", &p).await; p.map(|p| p * hours) }
        };
        let disk = aws::disk_price(self.http, &creds, &region, now).await;
        self.note_permission(a.account(), "Prices", &disk).await;
        let gb_month = disk.unwrap_or_else(|_| aws::disk_gb_month(&region, self.clock.now_ms()));
        if let Ok(machine) = machine {
            j.cost_usd = Some(j.earlier_usd + machine + (aws::extras_usd_per_hour(gb_month, j.disk_gb.unwrap_or(60), j.disk_mibs.unwrap_or(DISK_MIBS_INCLUDED), j.disk_iops.unwrap_or(DISK_IOPS_INCLUDED), !j.private, self.clock.now_ms()) + store_disk_usd_per_hour(gb_month, j.layers && !(j.ramdisk || j.local_disk), self.clock.now_ms())) * hours);
            j.cost_from = Some("prices".into());
        }
    }

    /// Notes what a machine put into this control plane's bucket in its own region (`bytes`, as the caller found them
    /// there), by its upload. Unnoted, they are counted as sent out, as all a machine sends was: nothing else goes
    /// by the note.
    pub(crate) async fn note_own_sent(&self, machine: &cache::Machine, upload: &str, bytes: u64, now: u64) {
        let Some(id) = self.job_of_machine(machine).await.ok().flatten().and_then(|j| j.machine_id) else { return };
        let _ = self.store.put_until(&format!("{OWN_SENT}{id}:{upload}"), bytes.to_string(), now + OWN_SENT_KEPT_MS).await;
    }

    /// Adds what an AWS machine sent to its cost, at AWS's price for data sent out. CloudWatch counts traffic within
    /// the region too, which AWS does not charge for: what the machine put into this control plane's own bucket
    /// there (see `OWN_SENT`) is taken off, never more than was counted. The rest stays an upper bound: where else it
    /// went, CloudWatch does not say. Whether it could.
    async fn settle_sent(&self, plane_url: &str, j: &mut Job) -> bool {
        let (Some(region), Some(id), Some(end)) = (j.region.clone(), j.machine_id.clone(), j.ended_ms) else { return false };
        let Ok(Some(a)) = self.aws_connection_of(&j.cloud).await else { return false };
        let Ok(creds) = self.aws_creds(plane_url, &a).await else { return false };
        let sent = aws::bytes_sent(self.http, &region, &creds, &id, j.launched_ms.unwrap_or(j.at_ms), end, self.clock.now_ms()).await;
        self.note_permission(a.account(), "MachineTraffic", &sent).await;
        let bytes = match sent {
            Ok(b) => b,
            // A role from before it could read CloudWatch: not known (-1), not asked again.
            Err(e) if e.contains("AccessDenied") => { j.sent_gb = Some(-1.0); return true }
            Err(_) => return false,
        };
        let noted = self.store.list(&format!("{OWN_SENT}{id}:")).await.unwrap_or_default();
        let own = noted.iter().filter_map(|(_, bytes)| bytes.parse::<f64>().ok()).sum::<f64>().min(bytes);
        for (key, _) in &noted { let _ = self.store.delete(key).await; }
        j.sent_gb = Some(bytes / 1e9);
        j.sent_own_gb = Some(own / 1e9).filter(|gb| *gb > 0.0);
        j.cost_usd = Some(j.cost_usd.unwrap_or(0.0) + (bytes - own) / 1e9 * aws::data_out_usd_per_gb(j.ended_ms.unwrap_or(j.at_ms)));
        true
    }

    async fn stop_machine(&self, plane_url: &str, j: &Job) {
        let Some(id) = &j.machine_id else { return };
        if self.config.records.provider_of(&j.cloud) == "aws" {
            if let Ok(Some(a)) = self.aws_connection_of(&j.cloud).await {
                let region = j.region.clone().unwrap_or(a.region.clone());
                if let Ok(c) = self.aws_creds(plane_url, &a).await { let _ = aws::terminate_instance(self.http, &region, &c, id, self.clock.now_ms()).await; }
            }
        } else if self.config.records.provider_of(&j.cloud) == crate::hosts::PROVIDER {
            let _ = crate::hosts::stop(self.store, self.clock.now_ms(), id).await;
        } else if let Some(c) = self.containers.filter(|_| self.config.records.launcher_word(&j.cloud) == self.config.own_cloud && self.own_containers()) {
            let _ = c.stop(id).await;
        } else if let Some(launcher) = self.config.launchers.iter().find(|a| a.cloud == self.config.records.launcher_word(&j.cloud)) {
            let _ = self.launcher_call(plane_url, launcher, "/stop", serde_json::json!({ "id": id })).await;
        } else if let Some((s, k)) = self.config.sandbox_key(&j.cloud) {
            // (Not stopped now, it is found by the sweep, or ends by its time: see `sweep_sandboxes`.)
            let _ = s.stop(self.http, k, id).await;
            let noted = machine_of_key(j.runner.as_deref().unwrap_or_default());
            if self.store.get(&noted).await.ok().flatten() == Some(format!("{} {id}", s.word())) { let _ = self.store.delete(&noted).await; }
        }
    }

    /// A machine made at a sandbox provider, noted by its runner's name. GitHub may give the runner another job than the
    /// one it was made for before the machine's id is known here: that job's record then never has it, and the runner's
    /// end is what says that the machine is done with (see `end_sandbox_of`). Over already, it is deleted now.
    async fn note_sandbox(&self, s: crate::sandboxes::Sandboxes, runner: &str, id: &str, minutes: u32) {
        let _ = self.store.put_until(&machine_of_key(runner), format!("{} {id}", s.word()), self.clock.now_ms() + minutes as u64 * 60_000).await;
        if matches!(self.store.get(&format!("runner:{runner}")).await, Ok(None)) { self.end_sandbox_of(runner).await }
    }

    /// A runner's one job is over: its machine at a sandbox provider, still noted (no job's record had it), is deleted.
    async fn end_sandbox_of(&self, runner: &str) {
        let noted = self.store.get(&machine_of_key(runner)).await.ok().flatten();
        let Some((s, k, id)) = noted.as_deref().and_then(|n| n.split_once(' ')).and_then(|(word, id)| self.config.sandbox_key(word).map(|(s, k)| (s, k, id))) else { return };
        // (Refused, its note stays: the sweep tries again.)
        if s.stop(self.http, k, id).await.is_ok() { let _ = self.store.delete(&machine_of_key(runner)).await; }
    }

    /// Every ten minutes: machines at a sandbox provider whose job is over (stopping one failed, or its start was cut
    /// off before its id was kept) are deleted, rather than billed until their time. Only this control plane's own, by
    /// the runner's name they carry; one whose job is not known here is left to its time, unless its runner is known to be
    /// over (see `note_sandbox`). Not listed: the next time.
    async fn sweep_sandboxes(&self, now: u64, s: crate::sandboxes::Sandboxes, k: &str) -> Result<()> {
        let swept = format!("sandboxes:swept:{}", s.word());
        if self.store.get(&swept).await?.and_then(|at| at.parse::<u64>().ok()).is_some_and(|at| before(now, at + 10 * 60_000)) { return Ok(()) }
        self.store.put(&swept, now.to_string()).await?;
        let mine = format!("-{}-", self.config.plane_id);
        for m in s.machines(self.http, k).await.unwrap_or_default() {
            let Some(name) = m.name.filter(|n| n.contains(&mine)) else { continue };
            // (A failing runner's job is over from the start: its machine ends in ten minutes by itself.)
            if failing_runner(&name) { continue }
            // (A job's runner is forgotten once its end is kept: found then by the job the name was made for, when
            // that job still says the runner was its own.)
            let job = match self.by_runner(Some(&name)).await? {
                Some(j) => Some(j),
                None => {
                    let id: String = name.rsplit(&mine).next().unwrap_or_default().chars().take_while(char::is_ascii_digit).collect();
                    get_json::<Job>(self.store, &format!("job:{id}")).await?.filter(|j| j.runner.as_deref() == Some(&name))
                }
            };
            match job {
                Some(j) => if over(&j) { let _ = s.stop(self.http, k, &m.id).await; },
                None => self.end_sandbox_of(&name).await,
            }
        }
        Ok(())
    }

    /// A queued job: claimed once, then started where the order says (or left waiting for room).
    async fn launch(&self, plane_url: &str, ev: &github::JobEvent, app: &App) -> Result<()> {
        let key = format!("job:{}", ev.job_id);
        let mut job = Job { job_id: ev.job_id, run_id: ev.run_id, repo: ev.repo.clone(), state: "launching".into(), at_ms: self.clock.now_ms(), installation_id: ev.installation_id, label: ev.label.clone(),
            name: ev.name.clone(), workflow: ev.workflow.clone(), app_id: Some(app.id), attempt: Some(ev.attempt).filter(|a| *a > 0), queued_ms: ev.created_ms,
            repo_id: ev.repo_id, branch: ev.branch.clone(), default_branch: ev.default_branch.clone(), public: ev.public, ..Default::default() };
        // Claimed once, however many deliveries of the event arrive at once. A claim that never got past launching (the
        // runtime restarted mid-way) is taken over by a later delivery.
        if self.store.put_if_absent(&key, crate::io::json(&job)).await? { self.index_claim(&key, &job).await? } else {
            let kept = get_json::<Job>(self.store, &key).await?;
            // Held while GitHub held the job (see `held_by_github`): GitHub queues it again once it lets it go. The
            // sweep is woken, and it asks GitHub and starts the machine, as it starts every job that waits. Nothing is
            // written here: a copy read now and written back could undo a machine the sweep started meanwhile.
            if kept.as_ref().is_some_and(|j| j.state == "waiting" && j.held_by_github) {
                // (Noted: with many held, each sweep asks after some of them, and after the ones GitHub just let go.)
                self.store.put_until(&let_go_key(ev.job_id), "1".into(), job.at_ms + 10 * 60_000).await?;
                return self.timer.wake_in(1_000).await
            }
            let stuck = kept.is_some_and(|j| j.state == "launching" && job.at_ms.saturating_sub(j.at_ms) > 90_000);
            if !stuck { return Ok(()); }
            self.keep(&key, &job).await?;
        }
        // A job run again after AWS took its spot machine back: not on a spot machine this time.
        let again = rerun_key(&ev.repo, ev.run_id, &ev.name);
        if self.store.get(&again).await?.is_some() {
            job.no_spot = true;
            job.after_reclaim = true;
            self.store.delete(&again).await?;
            self.keep_own(&key, &mut job).await?;
        }
        // A public repository: anyone can open a pull request there. Its jobs run only if the dashboard allows the
        // repository, and never for a run from outside it (a fork's pull request, pull_request_target). In doubt, not.
        if ev.public {
            let refused = if !self.config.routing.allows_public(&ev.repo) {
                Some(PUBLIC_REFUSED.to_string())
            } else {
                let token = self.installation_token(app, ev.installation_id).await;
                let outside = match &token {
                    Ok(token) => github::run_from_outside(self.http, &app.api(), token, &ev.repo, ev.run_id).await,
                    Err(e) => Err(e.clone()),
                };
                match outside {
                    // (From the repository itself: run, unless GitHub would give it to none of SuperCI's runners, as
                    // an organization's runner group that refuses public repositories does; then no machine is
                    // started for it, and the job says what to change. Not known: run, as before.)
                    Ok(None) => match self.public_reach(app, token.as_deref().unwrap_or_default()).await {
                        Ok(false) => Some(format!("{}'s runner group does not allow public repositories, so GitHub gives this job to none of your runners: allow them at {}", app.owner, github::default_group_page(&app.owner))),
                        _ => None,
                    },
                    Ok(Some(what)) => Some(format!("{what} in a public repository: not run on your clouds")),
                    Err(e) => Some(format!("could not check where its run came from ({e}): not run on your clouds")),
                }
            };
            if let Some(why) = refused {
                job.state = "failed".into();
                job.error = Some(why);
                job.ended_ms = Some(job.at_ms);
                return self.keep(&key, &job).await;
            }
        }
        self.start_soon(plane_url, &mut job).await
    }

    /// Writes a job's record. Requests run side by side (an event's, a sweep's, a machine's), and one may hold a
    /// copy for seconds while it waits on a cloud: written back as it is, that copy would undo what another wrote
    /// meanwhile. So the kept record is read first. Changed since this copy was read (its count of writes is
    /// another), and ended: it stays as it ended, nothing is written, and a machine this copy got meanwhile, which
    /// the record knows nothing of, is ended with its runner (a job cancelled while its machine was asked for).
    /// Changed and not ended: what only ever becomes true is kept from it (a runner took the job, the job began,
    /// how it ended, AWS's notice), the rest is this copy's.
    /// Whether the jobs' indexes are complete: `live:` (the jobs the sweep still cares for), `recent:` (every job by
    /// when it was queued) and `day:` (each day's totals), built once from the jobs kept before them (`reindex`).
    /// Until then what reads them reads every job instead.
    async fn indexed(&self) -> bool {
        if self.cache.indexed.get() { return true }
        let done = self.store.get(INDEXED).await.ok().flatten().is_some();
        self.cache.indexed.set(done);
        done
    }

    /// `live_jobs` where this process alone writes them (see `Cache::alone`).
    async fn live_kept(&self) -> Result<Vec<(String, Job)>> {
        if let Some(live) = self.cache.live.borrow().as_ref() { return Ok(live.clone()) }
        // (Dropped half way, as when its request goes, it is no longer reading.)
        struct Reading<'a>(&'a Cache);
        impl Drop for Reading<'_> {
            fn drop(&mut self) {
                self.0.reading.set(self.0.reading.get() - 1);
                if self.0.reading.get() == 0 { self.0.missed.borrow_mut().clear() }
            }
        }
        self.cache.reading.set(self.cache.reading.get() + 1);
        let _reading = Reading(self.cache);
        let keys: Vec<String> = self.store.list("live:").await?.into_iter().map(|(k, _)| format!("job:{}", &k["live:".len()..])).collect();
        let mut live: Vec<(String, Job)> = keys.iter().cloned().zip(self.store.get_many(&keys).await?).filter_map(|(k, v)| Some((k, serde_json::from_str::<Job>(&v?).ok()?))).collect();
        // (Read by another meanwhile, and kept since: that one.)
        if let Some(kept) = self.cache.live.borrow().as_ref() { return Ok(kept.clone()) }
        for (key, j) in self.cache.missed.borrow().iter() { put_live(&mut live, key, j) }
        *self.cache.live.borrow_mut() = Some(live.clone());
        Ok(live)
    }

    /// The jobs the sweep still cares for (see `needs_care`), each with its key, as they are kept now.
    /// Whether a job refused spot at the account's limit in a region where SuperCI ended a spot machine in the last two
    /// minutes (AWS still counts one while it ends it).
    async fn spot_ending(&self, job: &Job) -> bool {
        let Some(said) = job.spot_refused.as_deref() else { return false };
        let limited: Vec<&str> = said.split("; ").filter(|a| a.contains("MaxSpotInstanceCountExceeded")).filter_map(|a| a.split(':').next()).collect();
        if limited.is_empty() { return false }
        let now = self.clock.now_ms();
        self.live_jobs().await.unwrap_or_default().iter().any(|(_, j)| j.job_id != job.job_id && self.config.records.account_of(&j.cloud) == self.config.records.account_of(&job.cloud) && !j.on_demand
            && j.region.as_deref().is_some_and(|r| limited.contains(&r)) && j.ended_ms.is_some_and(|e| now.saturating_sub(e) < 120_000))
    }

    async fn live_jobs(&self) -> Result<Vec<(String, Job)>> {
        if self.cache.alone.get() && self.indexed().await { return self.live_kept().await }
        if let Some(s) = self.cache.sweeping.borrow().as_ref() { return Ok(s.jobs.clone()) }
        if let Some(live) = self.cache.live.borrow().as_ref() { return Ok(live.clone()) }
        let live = self.read_live().await?;
        *self.cache.live.borrow_mut() = Some(live.clone());
        Ok(live)
    }

    /// The live jobs as they are kept now.
    async fn read_live(&self) -> Result<Vec<(String, Job)>> {
        let now = self.clock.now_ms();
        Ok(if !self.indexed().await {
            self.store.list("job:").await?.into_iter().filter_map(|(k, v)| Some((k, serde_json::from_str::<Job>(&v).ok()?))).filter(|(_, j)| needs_care(j, now)).collect()
        } else {
            // (The jobs themselves, read at once: an index says only which.)
            let keys: Vec<String> = self.store.list("live:").await?.into_iter().map(|(k, _)| format!("job:{}", &k["live:".len()..])).collect();
            keys.iter().cloned().zip(self.store.get_many(&keys).await?).filter_map(|(k, v)| Some((k, serde_json::from_str::<Job>(&v?).ok()?))).collect()
        })
    }

    /// The newest `n` jobs, the newest first.
    async fn newest_jobs(&self, n: usize) -> Result<Vec<Job>> {
        if !self.indexed().await {
            let mut all: Vec<Job> = self.store.list("job:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
            all.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
            all.truncate(n);
            return Ok(all)
        }
        let (was, newest) = self.newest().await?;
        // (One made from the `recent:` index, kept, so that the next is read at once.)
        if was.is_none() && !newest.is_empty() { self.store.put_if_absent(NEWEST, crate::io::json(&newest)).await?; }
        let keys: Vec<String> = newest.iter().rev().take(n).map(|(_, id)| format!("job:{id}")).collect();
        Ok(self.store.get_many(&keys).await?.into_iter().flatten().filter_map(|v| serde_json::from_str(&v).ok()).collect())
    }

    /// The newest jobs' record (see `NEWEST`) as kept, and what it holds; one never kept yet (a control plane from before
    /// it), made from the `recent:` index: its newest, listed once.
    async fn newest(&self) -> Result<(Option<String>, Vec<(u64, String)>)> {
        let was = self.store.get(NEWEST).await?;
        let newest = match was.as_deref().map(serde_json::from_str::<Vec<(u64, String)>>) {
            Some(read) => read.map_err(|e| format!("{NEWEST}: {e}"))?,
            // (`recent:<when>:<id>`.)
            None => self.store.list_last("recent:", NEWEST_KEPT).await?.iter().filter_map(|(k, _)| recent_of(k)).collect(),
        };
        Ok((was, newest))
    }

    /// A new job among the newest (see `NEWEST`), written over what was read (a request made another meanwhile: read
    /// again).
    async fn note_newest(&self, at_ms: u64, id: &str) -> Result<()> {
        let mut lost = 0;
        loop {
            let (was, mut newest) = self.newest().await?;
            // (One made from the index has it already: kept, then.)
            let has = newest.iter().any(|(_, i)| i == id);
            if has && was.is_some() { return Ok(()) }
            if !has { newest.push((at_ms, id.to_string())) }
            newest.sort();
            let newest = newest.split_off(newest.len().saturating_sub(NEWEST_KEPT));
            if self.store.swap(NEWEST, was.as_deref(), crate::io::json(&newest)).await? { return Ok(()) }
            lost += 1;
            if lost == 8 { return Err("the newest jobs' record kept being written by other requests".into()) }
        }
    }

    /// The totals over the last `days` days and today, from each day's (jobs still going counted as they stand now).
    async fn totals(&self, days: u64) -> Result<Totals> {
        let live = if self.indexed().await { self.live_jobs().await? } else { vec![] };
        self.totals_with(days, &live).await
    }

    /// The same, with the jobs still going as read already (see `live_jobs`; none needed before the indexes).
    async fn totals_with(&self, days: u64, live: &[(String, Job)]) -> Result<Totals> {
        let now = self.clock.now_ms();
        let today = now / 86_400_000;
        let mut t = Totals::default();
        let add = |j: &Job, t: &mut Totals| {
            let ((hour, h), day) = (hour_of(j, self.host_price(j), now), j.at_ms / 86_400_000);
            *t.spend.entry(day).or_default().entry(place_of(j).to_string()).or_insert(0.0) += h.usd;
            *t.minutes.entry(day).or_default().entry(place_of(j).to_string()).or_insert(0.0) += h.billed as f64;
            if !j.queue.is_empty() { *t.queues.entry(day).or_default().entry(j.queue.clone()).or_insert(0.0) += h.usd }
            t.hours.entry(hour).or_insert_with(Hour::default).add(&h);
        };
        if !self.indexed().await {
            let since = (today - days) * 86_400_000;
            for (_, v) in self.store.list("job:").await? { if let Ok(j) = serde_json::from_str::<Job>(&v) { if j.at_ms >= since { add(&j, &mut t) } } }
            return Ok(t)
        }
        let keys: Vec<String> = (today - days..=today).map(day_key).chain((today - days..=today).map(queue_day_key)).collect();
        let mut read = self.store.get_many(&keys).await?;
        let by_queue = read.split_off(keys.len() / 2);
        let kept = (today - days..=today).zip(read).filter_map(|(day, v)| v.and_then(|v| serde_json::from_str::<Day>(&v).ok()).map(|d| (day, d)));
        for (day, d) in kept {
            for (i, h) in d.hours.iter().enumerate() { if h.jobs > 0 || h.usd != 0.0 { t.hours.entry(day * 24 + i as u64).or_insert_with(Hour::default).add(h) } }
            let (spend, minutes) = (t.spend.entry(day).or_default(), t.minutes.entry(day).or_default());
            for (place, usd) in d.spend { *spend.entry(place).or_insert(0.0) += usd }
            for (place, n) in d.minutes { *minutes.entry(place).or_insert(0.0) += n as f64 }
        }
        (today - days..=today).zip(by_queue).filter_map(|(day, v)| v.and_then(|v| serde_json::from_str::<std::collections::BTreeMap<String, f64>>(&v).ok()).map(|q| (day, q)))
            .flat_map(|(day, q)| q.into_iter().map(move |(queue, usd)| (day, queue, usd))).for_each(|(day, queue, usd)| *t.queues.entry(day).or_default().entry(queue).or_insert(0.0) += usd);
        // (Those not counted yet, whenever queued: what reads these keeps to its own days, the month's or a period's.)
        for (_, j) in live.iter().filter(|(_, j)| j.counted_usd.is_none()) { add(j, &mut t) }
        Ok(t)
    }

    /// Whether a cloud account's free usage this month is used: its bill as a computer read it this month (anything
    /// billed), else SuperCI's own spend there against what the cloud gives (AWS gives nothing for this).
    async fn past_free(&self, account: &str, spend: &std::collections::HashMap<String, f64>) -> Result<bool> {
        let bills: serde_json::Map<String, serde_json::Value> = get_json(self.store, BILLS).await?.unwrap_or_default();
        let billed = bills.get(account).filter(|b| b["at_ms"].as_u64().is_some_and(|at| at >= month_start_ms(self.clock.now_ms()))).map(|b| b["billed"].as_f64().unwrap_or(0.0));
        Ok(free_used(self.config.records.provider_of(account), billed, self.config.records.account_spend(spend.iter().map(|(c, u)| (c.as_str(), *u)), account), self.clock.now_ms()))
    }

    /// What machines cost this month and today, by place (see `place_of`).
    async fn spend(&self) -> Result<Spent> {
        if let Some(spend) = self.cache.sweeping.borrow().as_ref().and_then(|s| s.spend.clone()) { return Ok(spend) }
        let now = self.clock.now_ms();
        let t = self.totals((now - month_start_ms(now)) / 86_400_000).await?;
        let ((month, today), (queue_month, queue_today)) = (month_and_day(now, t.spend), month_and_day(now, t.queues));
        let spend = Spent { month, today, queue_month, queue_today };
        // (A sweep reads it once: what its jobs add meanwhile is counted from the next.)
        if let Some(s) = self.cache.sweeping.borrow_mut().as_mut() { s.spend = Some(spend.clone()) }
        Ok(spend)
    }

    /// Whether AWS refused a machine by the rule its budget puts on this control plane's role: the refusal names
    /// that rule, or (AWS does not always name the policy) it is an explicit deny of the role's own policies while
    /// such a budget is on.
    fn stopped_by_budget(&self, e: &str) -> bool {
        e.contains(&aws::stop_policy_name(&self.config.plane_id))
            || (self.config.routing.aws_budget.as_ref().is_some_and(|b| b.stop) && e.contains("explicit deny") && aws::refusal(e).is_some_and(|r| r.by == aws::By::Identity))
    }

    /// Adds what a job's cost changed by (all of it when it is first counted) to its day's totals, and its queue's.
    /// The job's record already says it is counted: a total not written now is kept to be added (`park`), never lost.
    async fn count(&self, j: &Job, h: &Hour) -> Result<()> {
        let mut left = Uncounted { at_ms: j.at_ms, place: place_of(j).to_string(), queue: j.queue.clone(), hour: Some(h.clone()), queue_usd: h.usd, by_place: true };
        let done = self.add_counted(&mut left).await;
        if done.is_ok() { return Ok(()) }
        // (Kept under a key of its own, written once: nothing else writes it, so it is not refused as the totals were.)
        self.park(&left).await.map_err(|e| format!("{}; what it adds could not be kept either: {e}", done.unwrap_err()))
    }

    /// Adds what is left of a count to its day's totals, then to its queue's: each part taken off `left` once
    /// written, so a part written is never added again when what failed after it is.
    async fn add_counted(&self, left: &mut Uncounted) -> Result<()> {
        let (day, hour) = (left.at_ms / 86_400_000, (left.at_ms % 86_400_000 / 3_600_000) as usize);
        let until = Some((day + 1) * 86_400_000 + DAY_KEPT_MS);
        if let Some(h) = left.hour.clone() {
            let key = day_key(day);
            let mut tries = 0;
            loop {
                if tries == 8 { return Err(format!("{key} kept changing while it was written")) }
                tries += 1;
                let was = self.store.get(&key).await?;
                let mut d: Day = was.as_deref().and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
                d.hours.resize(24, Hour::default());
                // (An older control plane's waits kept as steps: the record shrinks on its first change.)
                d.hours.iter_mut().for_each(Hour::settle);
                d.hours[hour].add(&h);
                d.hours.iter_mut().for_each(Hour::list_for_older);
                *d.spend.entry(left.place.clone()).or_insert(0.0) += h.usd;
                if left.by_place && h.billed > 0 { *d.minutes.entry(left.place.clone()).or_insert(0) += h.billed }
                if self.store.swap_until(&key, was.as_deref(), crate::io::json(&d), until).await? { break }
            }
            left.hour = None;
        }
        // And by its queue.
        if left.queue.is_empty() || left.queue_usd == 0.0 { return Ok(()) }
        let key = queue_day_key(day);
        for _ in 0..8 {
            let was = self.store.get(&key).await?;
            let mut q: std::collections::BTreeMap<String, f64> = was.as_deref().and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
            *q.entry(left.queue.clone()).or_insert(0.0) += left.queue_usd;
            if self.store.swap_until(&key, was.as_deref(), crate::io::json(&q), until).await? { left.queue_usd = 0.0; return Ok(()) }
        }
        Err(format!("{key} kept changing while it was written"))
    }

    /// What a count could not add yet, kept to be added by the next sweep (see `add_parked`): until its day's totals go.
    async fn park(&self, left: &Uncounted) -> Result<()> {
        let key = format!("uncounted:{:013}:{}", left.at_ms, crate::crypto::random_id(12));
        self.store.put_until(&key, crate::io::json(left), left.at_ms / 86_400_000 * 86_400_000 + 86_400_000 + DAY_KEPT_MS).await
    }

    /// The counts kept as not added (see `park`), added, `budget` at a time: each let go once all of it is added, and
    /// kept as what is still left when a part is not. (One that does not read is left to its end.)
    async fn add_parked(&self, budget: usize) -> Result<()> {
        let parked = self.store.list("uncounted:").await?.into_iter().filter_map(|(key, v)| serde_json::from_str::<Uncounted>(&v).ok().map(|left| (key, left)));
        for (key, mut left) in parked.take(budget) {
            let added = self.add_counted(&mut left).await;
            if added.is_ok() { self.store.delete(&key).await? }
            else { self.store.put_until(&key, crate::io::json(&left), left.at_ms / 86_400_000 * 86_400_000 + 86_400_000 + DAY_KEPT_MS).await? }
        }
        Ok(())
    }

    /// What a job's record is to carry before it is written: what of its cost its day's totals will hold, and what to
    /// add to them once it is written (all it adds, when it is first counted; what its cost changed by, after).
    fn counting(&self, j: &mut Job) -> Option<Hour> {
        if !over(j) { return None }
        let now = self.clock.now_ms();
        let (_, h) = hour_of(j, self.host_price(j), now);
        let add = match j.counted_usd {
            None => { j.counted_minutes = true; h.clone() }
            Some(c) if (h.usd - c).abs() > 1e-9 => Hour { usd: h.usd - c, ..Default::default() },
            Some(_) => return None,
        };
        j.counted_usd = Some(h.usd);
        Some(add)
    }

    /// When a job's record goes: a while after it is over. (One at a runner service whose end GitHub never told: three
    /// days after it was last heard of, as nothing here looks after it.)
    fn job_end(j: &Job, now: u64) -> Option<u64> { if over(j) { Some(j.ended_ms.unwrap_or(now).max(j.at_ms) + JOB_KEPT_MS) } else { j.there.then_some(now + 3 * 86_400_000) } }

    /// A job's indexes, once its record is written: among the live ones while the sweep cares for it (and a little
    /// after), among the recent ones from its first write, and its day's totals.
    async fn indexes(&self, key: &str, j: &Job, new: bool, add: Option<Hour>) -> Result<()> {
        let now = self.clock.now_ms();
        // (This request weighs what it has written as it now is: see `Cache::live`.)
        // One at a runner service is never among the live ones.
        if !j.there {
            if let Some(live) = self.cache.live.borrow_mut().as_mut() { put_live(live, key, j) }
            // (Being read just now: put among them once they are.)
            else if self.cache.reading.get() > 0 { self.cache.missed.borrow_mut().push((key.to_string(), j.clone())) }
        }
        let id = key.trim_start_matches("job:");
        let mut records = vec![];
        if !j.there { records.push((format!("live:{id}"), String::new(), (!needs_care(j, now)).then_some(now + LIVE_AFTER_MS))) }
        if new {
            records.push((format!("recent:{:013}:{id}", j.at_ms), String::new(), Some(j.at_ms + JOB_KEPT_MS)));
            if j.run_id > 0 { records.push((run_index(j, id), String::new(), Some(j.at_ms + JOB_KEPT_MS))) }
        }
        self.store.put_many(records).await?;
        if new {
            // (Not put in it, the record goes: the next read makes it again from the index, this job among them.)
            if self.note_newest(j.at_ms, id).await.is_err() { self.store.delete(NEWEST).await? }
            // A repository's newest job of GitHub's, for the look for jobs GitHub never told of (two weeks of them).
            if j.provider.is_empty() && !j.there {
                let at = format!("repo:{}", j.repo);
                let newer = self.store.get(&at).await?.and_then(|v| serde_json::from_str::<Job>(&v).ok()).is_none_or(|kept| kept.at_ms <= j.at_ms);
                if newer { self.store.put_until(&at, crate::io::json(j), j.at_ms + 14 * 86_400_000).await? }
            }
        }
        if let Some(mut h) = add {
            // The first of its run's jobs counted counts the run (marked for as long as its jobs are kept).
            if h.jobs > 0 && j.run_id > 0 && self.store.put_if_absent(&run_mark(j), String::new()).await? {
                self.store.put_until(&run_mark(j), String::new(), j.at_ms + JOB_KEPT_MS).await?;
                h.runs = 1;
            }
            self.count(j, &h).await?
        }
        Ok(())
    }

    /// A job just claimed (its record written first, by this request alone), indexed. Its indexes not made, the claim
    /// is let go: a record no index names is cared for by nothing (the upkeep reads the indexes), and its event, or the
    /// look for jobs not told of, or its run moving on, claims it again.
    async fn index_claim(&self, key: &str, job: &Job) -> Result<()> {
        let indexed = self.indexes(key, job, true, None).await;
        if indexed.is_err() { let _ = self.store.delete(key).await; }
        indexed
    }

    /// Builds the jobs' indexes from the jobs kept before them, `budget` jobs at a time (the first one not done yet is kept, to go on from);
    /// whether they are complete.
    async fn reindex(&self, budget: usize) -> Result<bool> {
        if self.indexed().await { return Ok(true) }
        let now = self.clock.now_ms();
        let after = self.store.get("reindex-at").await?.unwrap_or_default();
        let mut done = 0;
        for (key, v) in self.store.list("job:").await?.into_iter().filter(|(k, _)| *k >= after) {
            if done == budget { self.store.put("reindex-at", key).await?; return Ok(false) }
            let Ok(mut j) = serde_json::from_str::<Job>(&v) else { continue };
            let add = self.counting(&mut j);
            let wrote = self.store.swap_until(&key, Some(&v), crate::io::json(&j), Self::job_end(&j, now)).await?;
            // (Written meanwhile by another request, which counted it: indexed all the same, as only a first write
            // makes its indexes.)
            self.indexes(&key, &j, true, add.filter(|_| wrote)).await?;
            done += 1;
        }
        self.store.put(INDEXED, now.to_string()).await?;
        self.store.delete("reindex-at").await?;
        self.cache.indexed.set(true);
        Ok(true)
    }

    /// Puts the jobs kept before the `runjob:` index (0.21.0) in it, `budget` jobs at a time (the first one not done yet
    /// is kept, to go on from), once: until then runs are read from every job (`runs_unindexed`).
    async fn index_runs(&self, budget: usize) -> Result<bool> {
        if self.store.get(RUNS_INDEXED).await?.is_some() { return Ok(true) }
        let after = self.store.get("runs-index-at").await?.unwrap_or_default();
        for (done, (key, v)) in self.store.list("job:").await?.into_iter().filter(|(k, _)| *k >= after).enumerate() {
            if done == budget { self.store.put("runs-index-at", key).await?; return Ok(false) }
            let Ok(j) = serde_json::from_str::<Job>(&v) else { continue };
            if j.run_id > 0 { self.store.put_until(&run_index(&j, key.trim_start_matches("job:")), String::new(), j.at_ms + JOB_KEPT_MS).await? }
        }
        self.store.put(RUNS_INDEXED, self.clock.now_ms().to_string()).await?;
        self.store.delete("runs-index-at").await?;
        Ok(true)
    }

    /// Puts in the run index the jobs a gap in this version's sweeps may have left out of it: when its last sweep is
    /// more than `SWEEP_GAP_MS` ago, another version may have run meanwhile (one from before the run index, after a
    /// rollback), whose jobs it never indexed. Those queued since a while before that sweep are put in, `budget` at a
    /// time from where the last sweep left off (`RUNS_GAP_FROM`); none are when the sweeps came as they do.
    async fn index_runs_gap(&self, now: u64, budget: usize) -> Result<()> {
        let last = self.store.get(SWEPT_AT).await?.and_then(|v| v.parse::<u64>().ok());
        if last.is_none_or(|l| now.saturating_sub(l) >= 60_000) { self.store.put(SWEPT_AT, now.to_string()).await? }
        let pending = self.store.get(RUNS_GAP_FROM).await?.and_then(|c| recent_of(&format!("recent:{c}")));
        let from = match (last.filter(|l| now.saturating_sub(*l) > SWEEP_GAP_MS), pending) {
            // (The older of the two; from a moment's start, before any job of it, where they share the moment.)
            (Some(l), Some(p)) => if l.saturating_sub(SWEEP_GAP_MS) <= p.0 { (l.saturating_sub(SWEEP_GAP_MS), String::new()) } else { p },
            (Some(l), None) => (l.saturating_sub(SWEEP_GAP_MS), String::new()),
            (None, Some(p)) => p,
            (None, None) => return Ok(()),
        };
        // (The oldest first, after where it left off: a day of the index at a time.)
        let mut keys: Vec<(u64, String)> = vec![];
        for part in from.0 / RECENT_PART..=now / RECENT_PART {
            keys.extend(self.store.list(&format!("recent:{part:05}")).await?.iter().filter_map(|(k, _)| recent_of(k)).filter(|k| (k.0, k.1.as_str()) > (from.0, from.1.as_str()) && k.0 <= now));
            if keys.len() >= budget { break }
        }
        keys.sort();
        keys.truncate(budget);
        let names: Vec<String> = keys.iter().map(|(_, id)| format!("job:{id}")).collect();
        for ((_, id), v) in keys.iter().zip(self.store.get_many(&names).await?) {
            let Some(j) = v.and_then(|v| serde_json::from_str::<Job>(&v).ok()) else { continue };
            if j.run_id > 0 { self.store.put_until(&run_index(&j, id), String::new(), j.at_ms + JOB_KEPT_MS).await? }
        }
        match keys.last() {
            Some((at, id)) if keys.len() == budget => self.store.put(RUNS_GAP_FROM, format!("{at:013}:{id}")).await?,
            _ => self.store.delete(RUNS_GAP_FROM).await?,
        }
        Ok(())
    }

    /// Counts the runs of jobs counted before runs were (0.19.6), `budget` jobs at a time (the first one not done yet is kept, to go on from),
    /// once: each run once, by the same mark its jobs counted from now on use, in the hour of its first job.
    async fn recount_runs(&self, budget: usize) -> Result<bool> {
        if self.store.get(RUNS_COUNTED).await?.is_some() { return Ok(true) }
        let now = self.clock.now_ms();
        let after = self.store.get("runs-count-at").await?.unwrap_or_default();
        let mut jobs: Vec<(String, Job)> = self.store.list("job:").await?.into_iter().filter(|(k, _)| *k >= after).filter_map(|(k, v)| Some((k, serde_json::from_str::<Job>(&v).ok()?))).collect();
        jobs.sort_by(|a, b| a.0.cmp(&b.0));
        for (done, (key, j)) in jobs.iter().enumerate() {
            if done == budget { self.store.put("runs-count-at", key.clone()).await?; return Ok(false) }
            // (Only what the days kept hold: a job counted, of a run, recent enough.)
            if j.counted_usd.is_none() || j.run_id == 0 || before(j.at_ms + DAY_KEPT_MS, now) { continue }
            if self.store.put_if_absent(&run_mark(j), String::new()).await? {
                self.store.put_until(&run_mark(j), String::new(), j.at_ms + JOB_KEPT_MS).await?;
                self.count(j, &Hour { runs: 1, ..Default::default() }).await?;
            }
        }
        self.store.put(RUNS_COUNTED, now.to_string()).await?;
        self.store.delete("runs-count-at").await?;
        Ok(true)
    }

    /// Adds to this month's days the minutes by place of the jobs counted before those were kept (0.32.1), `budget` jobs
    /// at a time, each day's newest first, once. How far a day has come is written in its own record with what is added
    /// (`Day::minutes_to`), so no job is added twice, whatever is cut short between.
    async fn minutes_by_place(&self, budget: usize) -> Result<()> {
        if self.cache.minutes_in.get() { return Ok(()) }
        if self.store.get(MINUTES_COUNTED).await?.is_some() { self.cache.minutes_in.set(true); return Ok(()) }
        let now = self.clock.now_ms();
        let days: Vec<u64> = (month_start_ms(now) / 86_400_000..=now / 86_400_000).collect();
        let read = self.store.get_many(&days.iter().map(|d| day_key(*d)).collect::<Vec<_>>()).await?;
        let mut left = budget;
        // (The days with jobs, those done already left out.)
        let days = days.into_iter().zip(read).filter_map(|(day, was)| { let was = was?; Some((day, serde_json::from_str::<Day>(&was).ok()?, was)) }).filter(|(_, d, _)| d.minutes_to.as_deref() != Some(ALL_IN));
        for (day, mut d, was) in days {
            let (from, to) = (day * 86_400_000, (day + 1) * 86_400_000);
            let below = d.minutes_to.as_ref().and_then(|c| recent_of(&format!("recent:{c}")));
            let mut its: Vec<_> = futures::stream::iter(self.recent_parts(from, to).await).then(|part| self.recent_part(part, from, to, &below)).try_concat().await?;
            let all = its.len() <= left;
            its.truncate(left);
            left -= its.len();
            let names: Vec<String> = its.iter().map(|(_, id)| format!("job:{id}")).collect();
            for j in self.store.get_many(&names).await?.into_iter().flatten().filter_map(|v| serde_json::from_str::<Job>(&v).ok()).filter(|j| j.counted_usd.is_some() && !j.counted_minutes) {
                let minutes = hour_of(&j, 0.0, now).1.billed;
                if minutes > 0 { *d.minutes.entry(place_of(&j).to_string()).or_insert(0) += minutes }
            }
            d.minutes_to = if all { Some(ALL_IN.to_string()) } else { its.last().map(|(at, id)| format!("{at:013}:{id}")).or(d.minutes_to) };
            let written = self.store.swap_until(&day_key(day), Some(&was), crate::io::json(&d), Some(to + DAY_KEPT_MS)).await?;
            // (On at the next sweep: a job's end was written meanwhile, the day has more, or the store is a slow one to list.)
            if !written || !all || self.clock.now_ms().saturating_sub(now) > MINUTES_FOR_MS { return Ok(()) }
        }
        self.store.put(MINUTES_COUNTED, now.to_string()).await
    }

    /// A job GitHub holds back from every runner (see `github::held`) while its machine is up with nothing begun: its
    /// runner taken back from GitHub, its machine ended, and the job waits with none (`held_by_github`) until GitHub
    /// queues it. Left as it is when GitHub refuses (its runner may run another job with its label) or the record
    /// changed meanwhile: the next sweep asks again.
    async fn release_held(&self, plane_url: &str, key: &str, mut j: Job, github: &Option<(&App, String)>) -> Result<()> {
        // Its runner is taken back from GitHub first, which GitHub refuses while the runner runs a job
        // (it may have taken another job with its label, the event still on its way): only then is
        // its machine ended. Refused or not answered: kept, and asked of again at the next sweep.
        let taken_back = match (j.runner_id, &github) {
            (None, _) => true,
            (Some(id), Some((app, t))) => match github::delete_runner(self.http, &app.api(), t, &Self::owner_of(app), &j.repo, id).await {
                Ok(()) => true,
                Err(e) => e.contains(": 404 "),
            },
            (Some(_), None) => false,
        };
        if !taken_back { return Ok(()) }
        // The record as it stands now, not as the sweep listed it: a runner event may have given this
        // machine to another job and started another for this one meanwhile (see `started`). That one
        // is the job's machine then, and nothing here is ended or cleared. (With its runner taken back,
        // GitHub hands this machine nothing more.)
        match get_json::<Job>(self.store, &key).await? {
            // (Nor when its job began meanwhile, or its machine is kept for another job's now: `for_job`.)
            Some(fresh) if fresh.state == j.state && fresh.machine_id == j.machine_id && fresh.runner == j.runner
                && fresh.for_job.is_none() && !fresh.began && !fresh.seen_in_progress => j = fresh,
            _ => return Ok(()),
        }
        self.stop_machine(plane_url, &j).await;
        j.held_by_github = true;
        self.unplace(key, &mut j, "GitHub holds this job back from every runner (an environment's required reviewers or wait timer, say); a machine is started once GitHub queues it").await?;
        Ok(())
    }

    /// GitHub's `waiting` event: it holds the job back from every runner (an environment's required reviewers or wait
    /// timer). A job still waiting for room is marked so, and gets no machine until GitHub queues it; one whose machine
    /// is up with nothing begun has it ended at once, as the sweep would (`release_held`). One whose machine is still
    /// being made is left to the sweep.
    async fn waiting(&self, plane_url: &str, ev: &github::JobEvent) -> Result<()> {
        let key = format!("job:{}", ev.job_id);
        let Some(mut j) = get_json::<Job>(self.store, &key).await? else { return Ok(()) };
        if !j.provider.is_empty() || j.for_job.is_some() || j.began || j.seen_in_progress || j.held_by_github { return Ok(()) }
        match j.state.as_str() {
            "waiting" => { j.held_by_github = true; self.keep_unchanged(&key, &j).await?; }
            "launched" => { let github = self.github_for(&j).await; self.release_held(plane_url, &key, j, &github).await? }
            _ => {}
        }
        Ok(())
    }

    async fn keep(&self, key: &str, job: &Job) -> Result<()> { self.write_job(key, job, Over::Any).await.map(|_| ()) }

    /// Whether a job of a run from a computer was cancelled with its run while its runner had it.
    async fn told_to_end(&self, job: &Job) -> Result<bool> {
        let handed = match &job.local { Some(token) => get_json::<crate::runner_service::HandedJob>(self.store, &format!("rjob:{token}")).await?, None => None };
        Ok(handed.is_some_and(|h| h.cancel))
    }

    /// `keep`, for a copy that is written again (a start writes its job's record several times): what another request
    /// wrote since is in this copy too from here on, as it is in the record. (Only in the record, the next write, which
    /// finds none newer than its own, dropped it: a job whose runner this one's job took was left with no machine.)
    async fn keep_own(&self, key: &str, job: &mut Job) -> Result<()> {
        if let (_, Some(merged)) = self.write_job(key, job, Over::Any).await? { *job = merged }
        Ok(())
    }

    /// A job's record written only if it is still as this copy was read (none written since, see `Job::rev`), in the
    /// same step as the write: false, and nothing written, once another request has written it. For a write decided
    /// on what was read, where `keep`'s merge would put the copy's state and machine over newer ones.
    async fn keep_unchanged(&self, key: &str, job: &Job) -> Result<bool> { Ok(self.write_job(key, job, Over::AsRead).await?.0) }

    /// `keep`, for what was found out about the machine this copy holds (its runner is busy, say, or was taken back):
    /// written only while the record still holds that one. Asking takes a while, and a job may begin on the machine
    /// meanwhile, whose record holds it then, another coming in its place (see `started`): that one stands.
    async fn keep_of_machine(&self, key: &str, job: &Job) -> Result<()> { self.write_job(key, job, Over::Machine(job.machine_id.as_deref())).await.map(|_| ()) }

    /// (Whether it was written; and as it was, when it was another request's record and this copy together.)
    async fn write_job(&self, key: &str, job: &Job, over: Over<'_>) -> Result<(bool, Option<Job>)> {
        // (Written over exactly what was read, see `Store::swap`: changed in between, it is read and weighed again.)
        let mut tries = 0;
        loop {
            if tries == 4 { return Err(format!("{key} kept changing while it was written")) }
            tries += 1;
            let was = self.store.get(key).await.ok().flatten();
            let kept = was.as_deref().and_then(|v| serde_json::from_str::<Job>(v).ok()).filter(|kept| kept.rev != job.rev);
            let refused = match over {
                Over::Any => false,
                Over::AsRead => kept.is_some() || was.is_none(),
                Over::Machine(its) => kept.as_ref().is_some_and(|k| k.machine_id.as_deref() != its),
            };
            if refused { return Ok((false, None)) }
            let counted = was.as_deref().and_then(|v| serde_json::from_str::<Job>(v).ok()).map_or((None, false), |k| (k.counted_usd, k.counted_minutes));
            // (#200) Its job began meanwhile on another job's runner, whose machine is its machine now (see `started`:
            // that runner is known by this job). A copy read before, with a machine it has just started, is not
            // written over it: the record keeps the machine its job runs on (and that machine's links, which say when
            // AWS takes it back), and the copy's machine, still coming up with nothing given it, is taken back from
            // GitHub and ended.
            let moved = match &kept {
                // (By its runner, which names its machine: a start writes its copy before its machine is made, then again
                // with it. A copy with none, a start that found no room, would drop the machine as well.)
                Some(k) if k.ended_ms.is_none() && k.seen_in_progress && !job.seen_in_progress && job.runner != k.runner => match &k.runner {
                    Some(name) => get_json::<u64>(self.store, &format!("runner:{name}")).await.ok().flatten() == Some(k.job_id),
                    None => false,
                },
                // Its runner was given another job before this copy, which now has the machine, was written: the machine is that
                // job's, or done with, and what the record says meanwhile (another machine coming, or a place waited for)
                // stands. (Written over it, the job waited for a runner that was gone. Not known whose it is, the record stands
                // too: its machine is one of its own.)
                Some(k) if k.ended_ms.is_none() && job.machine_id.is_some() && job.runner != k.runner =>
                    get_json::<u64>(self.store, &format!("runner:{}", job.runner.as_deref().unwrap_or_default())).await.ok().flatten() != Some(job.job_id),
                _ => false,
            };
            let merged = kept.is_some();
            let mut write = match kept {
                None => { let fresh = job.clone(); fresh.rev.set(job.rev.get() + 1); fresh }
                Some(_) if moved => {
                    // (Refused, it runs a job after all: left to end once it has.)
                    let mut copy = job.clone();
                    if !matches!(self.let_go(&mut copy).await, Ok(false)) {
                        let plane_url = get_json::<String>(self.store, "plane_url").await.ok().flatten().unwrap_or_default();
                        self.stop_machine(&plane_url, job).await;
                    }
                    return Ok((true, None))
                }
                // Over meanwhile (cancelled while its machine was started, say): what the copy holds that the record does not
                // goes with it. Not a machine that runs a job (see `let_go`): a copy read before its machine went to
                // another job ended it under that one.
                Some(kept) if kept.ended_ms.is_some() => {
                    if job.machine_id != kept.machine_id || job.runner != kept.runner || job.runner_id != kept.runner_id {
                        let mut copy = job.clone();
                        if !matches!(self.let_go(&mut copy).await, Ok(false)) {
                            if job.machine_id != kept.machine_id {
                                let plane_url = get_json::<String>(self.store, "plane_url").await.ok().flatten().unwrap_or_default();
                                self.stop_machine(&plane_url, job).await;
                            }
                            self.withdraw_runner(&copy).await;
                        }
                    }
                    return Ok((true, None))
                }
                Some(kept) => {
                    let mut merged = job.clone();
                    merged.seen_in_progress |= kept.seen_in_progress;
                    merged.began |= kept.began;
                    merged.interrupted |= kept.interrupted;
                    merged.started_ms = merged.started_ms.or(kept.started_ms);
                    merged.conclusion = merged.conclusion.take().or(kept.conclusion);
                    // (What a machine ran, and which machine ran it, are told once: a copy read before keeps them.)
                    (merged.ran, merged.ran_by) = (merged.ran.or(kept.ran), merged.ran_by.or(kept.ran_by));
                    // (Nor which job its coming machine is for, given meanwhile (see `started`): a start under way
                    // that finds no room writes its copy, read before, as waiting. It is let go only by a machine
                    // that began a job, or with the record's end.)
                    if !merged.seen_in_progress && merged.ended_ms.is_none() { merged.for_job = merged.for_job.or(kept.for_job) }
                    merged.rev.set(kept.rev.get() + 1);
                    merged
                }
            };
            // (What its day's totals hold is the kept record's, whoever read it before.)
            (write.counted_usd, write.counted_minutes) = counted;
            let add = self.counting(&mut write);
            // (One that waits, looked at again with nothing changed: its record stands as it is. Many jobs that wait,
            // each written every twenty seconds, were most of what a control plane wrote.)
            if write.state == "waiting" {
                let same = write.clone();
                same.rev.set(job.rev.get());
                if was.as_deref() == Some(crate::io::json(&same).as_str()) { return Ok((true, None)) }
            }
            if self.store.swap_until(key, was.as_deref(), crate::io::json(&write), Self::job_end(&write, self.clock.now_ms())).await? {
                job.rev.set(write.rev.get());
                // (A sweep places its next jobs knowing this one as it is now.)
                if let Some(s) = self.cache.sweeping.borrow_mut().as_mut().filter(|_| !write.there) {
                    match s.jobs.iter_mut().find(|(k, _)| k == key) { Some((_, j)) => *j = write.clone(), None => s.jobs.push((key.to_string(), write.clone())) }
                }
                self.indexes(key, &write, was.is_none(), add).await?;
                return Ok((true, merged.then_some(write)))
            }
        }
    }

    /// Whether a job's record ended since this copy of it was read (cancelled at its code host, in another request).
    async fn ended_meanwhile(&self, key: &str, job: &Job) -> bool {
        get_json::<Job>(self.store, key).await.ok().flatten().is_some_and(|kept| kept.rev != job.rev && kept.ended_ms.is_some())
    }

    /// A job that ended at its code host before it had a machine: its runner goes with it, and its record says
    /// cancelled, with no machine and no cost.
    async fn unstarted(&self, key: &str, job: &mut Job) -> Result<()> {
        self.withdraw_runner(job).await;
        let _ = self.store.delete(&gone_key(job)).await;
        (job.state, job.began, job.runner_id, job.error) = ("cancelled".into(), true, None, None);
        job.ended_ms.get_or_insert(self.clock.now_ms());
        self.keep_own(key, job).await
    }

    /// A job just claimed gets its machine once the event that brought it is answered, where the runtime can do
    /// that (see `Timer::later`): GitHub and GitLab wait ten seconds for the answer and count the event as failed
    /// after, and AWS can take longer to give a machine. Where it cannot, here and now, as before.
    /// A run from a computer's job handed to a runner named `name`: the configuration its runner starts with (it takes
    /// the job from this control plane, at its own address), on a machine of SuperCI's or a vendor's (`carry`).
    async fn hand_local(&self, plane_url: &str, job: &mut Job, name: &str) -> Result<String> {
        let token = job.local.clone().ok_or("a run from a computer without its address")?;
        // (What its run kept goes after a day: a job still waiting then has nothing for a runner to take, and gets no
        // machine. Not tried again.)
        if self.store.get(&format!("rjob:{token}")).await?.is_none() {
            job.cloud = String::new();
            return Err("its run from a computer is gone: what a run keeps is kept a day".into())
        }
        let jit = crate::runner_service::jit_config(&format!("{plane_url}/runner/{token}"), name);
        job.runner = Some(name.to_string());
        self.keep_own(&job_key(job), job).await?;
        self.store.put_until(&format!("runner:{name}"), job.job_id.to_string(), self.clock.now_ms() + RUNNER_KEPT_MS).await?;
        crate::runner_service::change(self.store, &format!("rjob:{token}"), |h| { h.runner = name.to_string(); true }).await?;
        Ok(jit)
    }

    async fn start_soon(&self, plane_url: &str, job: &mut Job) -> Result<()> {
        let key = job_key(job);
        self.keep_own(&key, job).await?;
        if self.timer.later(&format!("start {key}")) { return Ok(()) }
        self.start(plane_url, job).await
    }

    /// Removes a launch template made for one request, and the note of it (kept when AWS did not remove it: a sweep
    /// tries again).
    async fn remove_template(&self, account: &str, creds: &Credentials, region: &str, name: &str) {
        if aws::delete_template(self.http, region, creds, name, self.clock.now_ms()).await.is_ok() { let _ = self.store.delete(&template_key(account, region, name)).await; }
    }

    /// What was left for after an answer (see `Timer::later`), given back by the runtime with the address the
    /// request came to. A job to start: only as it was left, claimed and nothing of a machine yet (one cancelled
    /// meanwhile gets none, see `gone_key`; one taken up by a sweep is that sweep's).
    pub async fn later(&self, url: &str, what: &str) -> Result<()> {
        // (A start that something stopped before it had asked for anything, as a store that did not answer: again in a
        // moment. Left, the job had no machine until a sweep took its start for one cut off, two minutes on. One that had
        // asked for something is not made again: what stopped it is said.)
        for wait in [500, 2_000] {
            let Err(e) = self.later_once(url, what).await else { return Ok(()) };
            let Some(key) = what.strip_prefix("start ") else { return Err(e) };
            self.timer.pause(wait).await;
            if get_json::<Job>(self.store, key).await.is_ok_and(|j| !j.is_some_and(|j| as_claimed(&j))) { return Err(e) }
        }
        self.later_once(url, what).await
    }

    async fn later_once(&self, url: &str, what: &str) -> Result<()> {
        match self.settled(false).await? {
            Some(config) => ControlPlane { config: &config, ..*self }.later_settled(url, what).await,
            None => self.later_settled(url, what).await,
        }
    }

    async fn later_settled(&self, url: &str, what: &str) -> Result<()> {
        // (After a sweep there was no request: the control plane's own address, as it last saw it.)
        let base = match self.address(url) { o if o.starts_with("http") => o, _ => get_json::<String>(self.store, "plane_url").await?.unwrap_or_default() };
        // A launch template whose one use is over (see `aws::fleet`).
        if let Some((region, name)) = what.strip_prefix("template ").and_then(|t| t.split_once(' ')) {
            // (Its account's word after its name, a further one's.)
            let (name, runner) = name.split_once(' ').unwrap_or((name, "aws"));
            if let Some(a) = self.aws_connection_of(runner).await? { let creds = self.aws_creds(&base, &a).await?; self.remove_template(a.account(), &creds, region, name).await }
            return Ok(())
        }
        if let Some(key) = what.strip_prefix("label ") { return self.label_back(&base, key).await }
        if let Some(id) = what.strip_prefix("route ") { return self.take_route(&format!("route:{id}")).await }
        let Some(key) = what.strip_prefix("start ") else { return Ok(()) };
        let Some(mut job) = get_json::<Job>(self.store, key).await? else { return Ok(()) };
        if !as_claimed(&job) { return Ok(()) }
        self.start(&base, &mut job).await
    }

    /// The most jobs a place runs at once: as set for it, or as its provider allows.
    fn most_at_once(&self, place: &str) -> Option<u32> {
        self.config.routing.pool(place).and_then(|p| p.max_jobs).or(jobs_at_once(self.config.records.provider_of(place), self.plan_of(place)))
    }

    /// Whether a limit on jobs at once applies to a job of `queue` placed there.
    fn limited(&self, queue: &Queue, place: &str) -> bool { queue.max_jobs.is_some() || self.most_at_once(place).is_some() }

    /// Waits for a job's turn to be placed where a limit on jobs at once applies: until the job before it is written
    /// where it goes, a moment. One whose turn never ended (its request was cut off) is passed over after ten seconds,
    /// and a store that cannot say whose turn it is holds no job up. What this request read of the live jobs is read
    /// again: another's may have been placed since.
    async fn turn(&self) {
        for _ in 0..TURN_TRIES {
            if self.store.put_if_absent(TURN, String::new()).await.unwrap_or(true) { break }
            self.timer.pause(TURN_LOOK_MS).await;
        }
        *self.cache.live.borrow_mut() = None;
    }

    /// A job left a place with a limit on jobs at once, or any place where a queue has one: one that waits for such a
    /// limit is looked at in a moment, not at the next look (up to twenty seconds on).
    async fn next_in(&self, left: &Job) -> Result<()> {
        // (It made room at a sandbox provider that had none.)
        if crate::sandboxes::Sandboxes::of(place_of(left)).is_some() { let _ = self.store.delete(&full_key(place_of(left))).await; }
        let limited = self.config.queues().iter().any(|q| q.max_jobs.is_some()) || self.most_at_once(place_of(left)).is_some();
        if limited && self.live_jobs().await?.iter().any(|(_, j)| j.state == "waiting" && j.error.as_deref().is_some_and(|e| e.contains(" at once"))) { self.timer.wake_in(NEXT_IN_MS).await? }
        Ok(())
    }

    async fn turn_over(&self) { let _ = self.store.delete(TURN).await; }

    /// One machine for a job, of the size the label asks for, in the first place in the order that can run it now, with
    /// its work: a just-in-time GitHub runner registration (under the job's own label), or a GitLab project runner for
    /// the job's tags.
    async fn start(&self, plane_url: &str, job: &mut Job) -> Result<()> { self.start_in(plane_url, job, &mut Line::default()).await }

    /// The same, of one in a sweep's line.
    async fn start_in(&self, plane_url: &str, job: &mut Job, line: &mut Line) -> Result<()> {
        let key = job_key(job);
        let (gitlab, gitea) = (job.on_gitlab(), job.on_gitea());
        let label = if job.label.is_empty() { self.config.label.clone() } else { job.label.clone() };
        let spec = match self.config.parse_taken(&label) {
            Some(Ok(s)) => Ok(Spec { gitlab, gitea, ..self.config.machine_for(&s) }),
            Some(Err(e)) => Err(e),
            None => Err(format!("{label} is not this control plane's label")),
        };
        // Where it goes is decided again each time.
        job.carrier_run_id = None;
        job.cloud = String::new();
        // A repository the organization's runner group leaves out: no machine, which GitHub would give no job, until it
        // is let in (looked at again by the sweep).
        job.runner_group = self.left_out(job).await;
        if job.runner_group.is_some() {
            job.state = "waiting".into();
            job.error = Some(format!("waiting: {}", github::left_out_said(job.repo.split('/').next().unwrap_or_default())));
            self.keep_own(&key, job).await?;
            return self.timer.wake_in(60_000).await
        }
        // Whether it failed for what its label asks (not for its repository, nor for a cloud's hiccup): then any job with
        // that label fails here alike, and a failing runner can take it (see `fail_fast`).
        let mut intrinsic = false;
        // Refused by its queue's rules, a GitLab job: cancelled there (GitLab cancels that one job). A Gitea job too: its
        // run is (see `gitea_give_up`).
        let mut refused_gitlab = false;
        // A storage error while looking for a finishing VM is transient, before any provider is chosen.
        let mut checking_room = false;
        // Whether it is this job's turn to be placed (see `turn`), given up once its place is written.
        let mut turn = false;
        // What it asks AWS for, and whether it waited for just that already.
        let (mut asks, waited) = (None, job.error.as_deref().is_some_and(|e| [WAIT_FOR_SPOT, WAIT_FOR_SPOT_AT_LIMIT, AT_LIMIT_WAITING].iter().any(|w| e.starts_with(w))));
        let result: Result<()> = async {
            let spec = match spec { Ok(s) => s, Err(e) => { intrinsic = true; return Err(e) } };
            if let Some(why) = gitea_jobs::not_yet(&spec).filter(|_| gitea) { intrinsic = true; return Err(why) }
            // Its queue (one there is none of fails every job with this label alike); its largest machine is the
            // queue's (`standard`'s: the CI's, as it was).
            let queue = match self.config.queue_for(spec.queue.as_deref()) { Ok(q) => q, Err(why) => { intrinsic = true; return Err(why) } };
            job.queue = queue.name.clone();
            // Who may use the queue, from GitHub's own record of the job's run (never its label, which anyone who
            // can push a workflow writes). Not for a run from a computer, which says its own branch and event.
            (job.refused, job.no_arch) = (None, None);
            // Pinned to other queues: never here (no runner either: one of this queue's could take another of its jobs).
            if let Some(why) = self.config.pinned_elsewhere(&queue.name, &job.repo) { if gitlab || gitea { refused_gitlab = true } return Err(why) }
            // (Gitea not saying is no refusal: asked again, as any who does not answer.)
            if gitea { if let Some(why) = self.gitea_refuses(&queue, job, job.run_id).await? { refused_gitlab = true; job.refused = Some(why.clone()); return Err(why) } }
            if let Some(why) = if gitea { None } else { self.queue_refuses(&queue, job).await } {
                if gitlab { refused_gitlab = true; return Err(why) }
                // (A run from a computer says its own branch and event: never in a queue with rules.)
                if job.provider == "local" { return Err(why) }
                // GitHub keeps a refused job queued, for any runner with its label: one of the queue's own machines is
                // started, whose runner checks the job it is given (see `runner_check`). It fails this one at once, and
                // runs a job the queue takes. At most so many an hour for a repository's refused jobs (a fork's pull
                // requests cannot start machines without end); past it GitHub drops the job after a day.
                if !self.refused_room(&job.repo).await? {
                    // (Past it, its run is cancelled at GitHub rather than left waiting a day.)
                    let cancelled = match self.github_for(job).await { Some((app, token)) => github::cancel_run(self.http, &app.api(), &token, &job.repo, job.run_id).await.is_ok(), None => false };
                    return Err(format!("{why}; {} had {REFUSED_RUNNERS_PER_HOUR} refused jobs this hour, the most a runner is started for: {}", job.repo, if cancelled { "its run was cancelled at GitHub" } else { "GitHub drops it after a day" }))
                }
                job.refused = Some(why);
            }
            // GitHub hands a waiting job to any idle runner with its label, whoever's job it is: in a queue that does
            // not take every run, a runner asks before the job it was given runs (its job-started hook).
            // (And every queue's, while any pins repositories: a runner of another queue must not take a pinned one's job.)
            let checked = queue.allow.has_rules() || !queue.allow.forks || self.config.queues().iter().any(|q| !q.pins.is_empty()) || self.config.rules.asks();
            let largest = Routing { max_cpu: queue.max_cpu.or(self.config.routing.max_cpu), ..Default::default() };
            if let Some(why) = largest.too_large(&spec) { intrinsic = true; return Err(why) }
            let image = match self.config.routing.image_of(&spec) { Ok(i) => i, Err(why) => { intrinsic = true; return Err(why) } };
            let now = self.clock.now_ms();
            // (A job put back on spot machines, see `Job::spot_again`, is passed over nowhere.)
            let taken_back = if job.spot_again { SpotOut::default() } else { self.spot_out(now).await };
            // (A runner service's machine for a GitHub job its queue takes: the carried runner makes the same check, given
            // it through the carrier.)
            // (A runner service's machine through the repository's carrier: for a run from a computer only. A GitHub job
            // reaches a runner service through a route job, which gives it the service's own label.)
            let carry = (job.provider == "local" && !job.api_only).then_some((job.repo.as_str(), job.public));
            let public = job.sized_public();
            // (GitHub's own job: its run's route job may have sent it here.)
            let github = job.provider.is_empty();
            // (A place with a limit on jobs at once: one job at a time counts what runs there and is written there, or
            // jobs that start in the same moment would each count without the others. Taken before the count where the
            // order's first place has one, so that the live jobs are read once.)
            if queue.order.first().is_some_and(|c| self.limited(&queue, c)) {
                self.turn().await;
                turn = true;
            }
            // (The limit on what machines may cost that keeps it from a place, if one does: said while it waits.)
            let mut limit;
            let places = loop {
                let whose = (job.provider != "local").then(|| job.repo.clone());
                let places = match self.place(whose.as_deref(), &queue, &spec, gitlab, !job.spot_again && (job.no_spot || taken_back.everywhere), &taken_back, job.no_spot, &job.failed_at, carry, public, if github { Comes::Label(job.run_id, &job.label) } else { Comes::Else }).await? {
                    Placement::Run(p, passed) => {
                        limit = and(&passed.limit);
                        (job.computer_note, job.route_note, job.routed, job.no_xcode, job.no_arch) = (passed.computer, passed.route, passed.routed, passed.xcode.map(|(v, _)| v), passed.arch);
                        let (p, why, predicted) = self.auto_order(&queue, job, &spec, p, |(c, _, _)| c.as_str()).await;
                        (job.auto_note, job.auto_predicted) = (why, predicted);
                        p
                    }
                    Placement::Wait(why, passed) => {
                        job.state = "waiting".into();
                        (job.route_note, job.routed) = (passed.route, passed.routed);
                        job.no_xcode = crate::xcodes::of(&spec).filter(|v| why.contains(&crate::xcodes::page(v)));
                        job.no_arch = passed.arch;
                        job.error = Some(why);
                        self.keep_own(&key, job).await?;
                        return self.timer.wake_in(20_000).await;
                    }
                    Placement::Fail(why) => { intrinsic = true; return Err(why) }
                    // (Its run is cancelled at GitHub: left waiting there, any runner with its label could be given it,
                    // and a failing runner (see `fail_fast`) could be given another repository's job.)
                    Placement::Refused(why) => {
                        if gitlab || gitea { refused_gitlab = true; return Err(why) }
                        if job.provider == "local" { return Err(why) }
                        let cancelled = match self.github_for(job).await { Some((app, token)) => github::cancel_run(self.http, &app.api(), &token, &job.repo, job.run_id).await.is_ok(), None => false };
                        return Err(format!("{why}; {}", if cancelled { "its run was cancelled at GitHub" } else { "GitHub drops it after a day" }))
                    }
                };
                if turn || !self.limited(&queue, &places[0].0) { break places }
                self.turn().await;
                turn = true;
            };
            // Before registering another runner, allow one heartbeat for a VM already told to stop.
            // Age bounds the wait even if a computer disappears or the timer fires early.
            if let Runner::Hosts(hosts) = &places[0].1 {
                let remaining = crate::hosts::wait_left_ms(now, job.at_ms);
                if remaining > 0 {
                    checking_room = true;
                    if crate::hosts::finishing(self.store, hosts, &spec, now, public).await? {
                        job.state = "waiting".into();
                        job.error = Some(format!("waiting: a computer in {} is finishing its job", places[0].0));
                        self.keep_own(&key, job).await?;
                        return self.timer.wake_in(remaining).await;
                    }
                    checking_room = false;
                }
            }
            // (AWS's first account's two runners are one word with `on_demand`, as jobs have always said; a further
            // account's each its own.)
            let cloud_of = |p: &str, r: &Runner| match r { Runner::Aws(a) if a.name.is_empty() => "aws".to_string(), _ => p.to_string() };
            // Nothing there for it now, as far as is known without asking: it waits on, and no runner is registered for a
            // machine that would not come (GitHub takes an App's calls only so often an hour: many jobs that wait, each
            // registered and taken out again at every try, left none for the others).
            let own: Vec<_> = places.iter().filter_map(|(place, r, _)| match r { Runner::Hosts(hosts) => Some((place, hosts)), _ => None }).collect();
            if let (true, Some(((place, hosts), before))) = (own.len() == places.len(), own.split_last()) {
                let peak = crate::history::memory_peak(self.store, &job.repo, &job.workflow, &job.name).await?;
                let mut room = crate::hosts::room_for(self.store, hosts, &spec, now, public, peak).await?;
                for (_, hosts) in before { room |= crate::hosts::room_for(self.store, hosts, &spec, now, public, peak).await? }
                if !room {
                    (job.cloud, job.on_demand) = (place.to_string(), false);
                    let all: Vec<_> = own.iter().flat_map(|(_, hosts)| hosts.iter().cloned()).collect();
                    return Err(format!("{ROOM_TAKEN}{}{limit}", crate::hosts::waits_for(place, &all, &spec, now, public, peak)))
                }
            }
            let alike = asked_alike(job, &spec, &places.iter().map(|(p, _, _)| p.as_str()).collect::<Vec<_>>());
            let refused = self.cache.sweeping.borrow().as_ref().and_then(|s| s.refused.get(&alike).cloned()).filter(|_| waited);
            if let Some((why, cloud, on_demand)) = refused {
                (job.cloud, job.on_demand) = (cloud, on_demand);
                return Err(why)
            }
            if waited && line.puts_off && self.cache.sweeping.borrow_mut().as_mut().is_some_and(|s| *s.asked.entry(alike.clone()).or_insert(key.clone()) != key) {
                line.put_off = true;
                return Ok(())
            }
            asks = Some(alike);
            job.state = "launching".into();
            job.error = None;
            job.cloud = cloud_of(&places[0].0, &places[0].1);
            job.on_demand = self.config.records.aws_on_demand(&places[0].0);
            if turn {
                self.keep_own(&key, job).await?;
                self.turn_over().await;
                turn = false;
            }
            // (Placed: the next in line may be. On your own computers it is once one of them has it: the next would find
            // the same room, and register a runner for a machine that is not to come.)
            if !matches!(places[0].1, Runner::Hosts(_)) { line.placed = None }
            let mut name = format!("{}-{}{}{}", runner_prefix(self.config.name(), &self.config.plane_id), if gitlab { "gl" } else if gitea { "gt" } else { "" }, if gitlab { gitlab::local(&job.gitlab, job.job_id) } else if gitea { gitea_jobs::record(&job.gitea, job.job_id, job.gitea_again) } else { job.job_id.to_string() }, job.runner_suffix);
            let work = if job.provider == "local" {
                // A run from a computer: its runner takes the job from this control plane, at its own address.
                Work::GitHub { jit: self.hand_local(plane_url, job, &name).await?, check: None }
            } else if gitea {
                let work = self.gitea_runner(job, &name, &label, &spec, checked, plane_url).await?;
                self.keep_own(&key, job).await?;
                work
            } else if gitlab {
                let gl = self.gitlab_of(job).ok_or("its GitLab is not connected any more")?;
                let token = self.gitlab_runner(gl, job).await?;
                job.runner = Some(name.clone());
                self.keep_own(&key, job).await?;
                // (On the machine itself: taken there by `superci-job`, as a GitHub job with an image of its own is.)
                if spec.on_machine() { Work::GitHub { jit: crate::gitlab_job::ticket(&gl.url, &token), check: None } } else { Work::GitLab { url: gl.url.clone(), token } }
            } else {
                let app = self.app_of(job).ok_or("no GitHub App")?;
                let owner = Self::owner_of(app);
                let token = self.installation_token(app, job.installation_id).await?;
                // Where GitHub's own runners check out code (Windows: the runner's own folder).
                let folder = match spec.os() { "windows" => "_work", "macos" => "/Users/runner/work", _ => "/home/runner/work" };
                // Registered at GitHub on an earlier try that started no machine (it waited for spot): taken out
                // first, as GitHub takes a runner's name once ("already exists").
                if job.machine_id.is_none() && job.runner.as_deref() == Some(name.as_str()) {
                    if let Some(rid) = job.runner_id.take() { let _ = github::delete_runner(self.http, &app.api(), &token, &owner, &job.repo, rid).await; }
                }
                // (Still taken, by a registration this control plane no longer knows of: a name of its own.)
                let (jit, runner_id) = match github::jit_config(self.http, &app.api(), &token, &owner, &job.repo, &name, &[&label], folder).await {
                    Err(e) if e.contains("already exists") => {
                        job.runner_suffix = format!("-r{}", self.clock.now_ms() % 100_000);
                        name = format!("{}-{}{}", runner_prefix(self.config.name(), &self.config.plane_id), job.job_id, job.runner_suffix);
                        github::jit_config(self.http, &app.api(), &token, &owner, &job.repo, &name, &[&label], folder).await?
                    }
                    r => r?,
                };
                job.runner = Some(name.clone());
                job.runner_id = Some(runner_id);
                job.check = checked.then(|| crate::crypto::random_token(18));
                self.keep_own(&key, job).await?;
                self.store.put_until(&format!("runner:{name}"), job.job_id.to_string(), self.clock.now_ms() + RUNNER_KEPT_MS).await?;
                Work::GitHub { jit, check: job.check.as_ref().map(|t| format!("{plane_url}/runner-check?runner={name}&t={t}")) }
            };
            // The places that can run it, in order. The job goes to the next when this one cannot start its machine now:
            // AWS has no spot machine for it, or starting it failed (a provider's hiccup, or its refusal).
            enum Tried { Started(String, String), NoRoom, OutOfTime, MoreSpot, Carried }
            // (What a runner service's machine is given: the runner's configuration and its check. A GitLab job is
            // never placed there.)
            let carried: &str = match &work { Work::GitHub { jit, .. } => jit, _ => "" };
            let (mut started, began) = (None, self.clock.now_ms());
            // What each region said when it had no room, and whether only for the account's limits (quota).
            let (mut last, mut quota_only, mut answers) = (String::from("no AWS region"), true, Vec::<String>::new());
            let (mut tried_spot, mut tried_on_demand, mut out_of_time) = (false, false, false);
            // The same, of on-demand machines alone: whether a region refused one, and only for the account's limits.
            let (mut on_demand_refused, mut on_demand_quota_only) = (false, true);
            // What each place said where starting the machine failed.
            let mut failures: Vec<(String, String)> = vec![];
            // The sandbox providers whose account runs no more now: the error, and what they said.
            let mut full: Vec<(String, String, String)> = vec![];
            let (mut more_spot, mut gone) = (false, false);
            // Whether AWS refused a spot request for its rate to the end of the launch's own waits (see `SPOT_THROTTLE_WAIT_MS`).
            let mut throttled = false;
            let mut places = places.into_iter().enumerate();
            loop {
                let Some((at, (place, runner, size))) = places.next() else { break };
                // Its job ended at its code host meanwhile, before any runner took it (cancelled): nothing more is asked for.
                if self.store.get(&gone_key(job)).await.ok().flatten().is_some() { gone = true; break }
                if self.ended_meanwhile(&key, job).await { gone = true; break }
                // Spot refused for the account's limit while machines that just ended still count: a while longer on
                // spot before on-demand.
                if place == AWS_ON_DEMAND && tried_spot && job.spot_ending {
                    let since = *job.spot_limit_wait.get_or_insert(now);
                    if now.saturating_sub(since) < SPOT_LIMIT_WAIT_MS {
                        job.state = "waiting".into();
                        job.error = Some(SPOT_LIMIT_WAITING.into());
                        self.keep_own(&key, job).await?;
                        return self.timer.wake_in(20_000).await;
                    }
                }
                // Spot refused for the rate of requests: spot again after a wait, longer each time and spread by job
                // (not all at once again), for a minute before the next place.
                if throttled && !self.config.records.aws_spot(&place) {
                    let since = *job.spot_throttle_wait.get_or_insert(now);
                    let left = (since + SPOT_THROTTLE_WAIT_MS).saturating_sub(now);
                    if left > 0 {
                        let pause = ((now - since) / 2).clamp(2_000, 15_000).saturating_add((job.job_id % 8) * 250).min(left.max(1_000));
                        job.state = "waiting".into();
                        job.error = Some(SPOT_THROTTLE_WAITING.into());
                        job.held_until_ms = Some(now + pause);
                        self.keep_own(&key, job).await?;
                        return self.timer.wake_in(pause).await;
                    }
                }
                // (The next place, with a limit on jobs at once: counted again, as others may have come to it since; full,
                // it is passed over as if it had been full before.)
                if let Some(max) = self.most_at_once(&place).filter(|_| at > 0) {
                    self.turn().await;
                    turn = true;
                    if at_place(self.live_jobs().await?.iter().map(|(_, j)| j), &place) >= max {
                        self.turn_over().await;
                        turn = false;
                        continue
                    }
                }
                job.cloud = cloud_of(&place, &runner);
                job.on_demand = self.config.records.aws_on_demand(&place);
                if turn {
                    self.keep_own(&key, job).await?;
                    self.turn_over().await;
                    turn = false;
                }
                if !matches!(runner, Runner::Hosts(_)) { line.placed = None }
                // What only the place before had (a spot machine's notice, Cloudflare's price while waiting).
                job.notice = None;
                job.waiting_usd_per_hour = None;
                // A runtime answers one request only so long (AWS Lambda: 30 seconds): the rest is left for the job's
                // next try.
                if at > 0 && self.clock.now_ms().saturating_sub(began) > LAUNCH_BUDGET_MS { out_of_time = true; break }
                let tried: Result<Tried> = match runner {
                    // A runner service's machine: the job's runner configuration carried there (see `label_rows::carry`).
                    Runner::Carrier(v, m) => self.carry(plane_url, job, carried, v, &m).await.map(|()| Tried::Carried),
                    Runner::Aws(a) => async {
                        let on_demand = self.config.records.aws_on_demand(&place);
                        let notes = aws_notes(a.account());
                        if on_demand { tried_on_demand = true } else { tried_spot = true }
                        // An organization that allowed no spot machine within the last ten minutes is not asked again
                        // for each job (it would refuse each one, a second lost every time): the job goes on down the
                        // order. Not longer: once its owner changes that rule, jobs are on spot within ten minutes.
                        if !on_demand && self.store.get(&format!("{notes}{SPOT_NOT_ALLOWED_KEY}")).await.ok().flatten().and_then(|at| at.parse::<u64>().ok()).is_some_and(|at| before(now, at + 600_000)) {
                            answers.push(format!("{}: {SPOT_NOT_ALLOWED}", self.place_regions(&a, &place, spec.region.as_deref()).first().cloned().unwrap_or_default()));
                            quota_only = false;
                            job.spot_refused = Some(answers.join("; ").chars().take(300).collect());
                            job.spot_ending = self.spot_ending(job).await;
                            return Ok(Tried::NoRoom)
                        }
                        let creds = self.aws_creds(plane_url, &a).await?;
                        let tags = vec![("Name".to_string(), machine_name_in_aws(self.config.name(), &job.repo, job.job_id)), ("superci-plane".into(), self.config.plane_id.clone()), ("superci-job".into(), job.job_id.to_string()), ("superci-repo".into(), job.repo.clone())];
                        // The standard machine keeps the configured types; a sized one, or one that names its
                        // families or asks for a disk of its own, gets the types that fit it.
                        let standard = spec.cpu.is_none() && spec.ram_gb.is_none() && spec.arch() == "x64" && spec.gpu.is_none() && spec.families.is_empty() && !spec.localdisk();
                        let types = if standard { self.config.instance_types.clone() } else { aws_instance_types(&spec) };
                        let mut disk_gb = spec.disk_gb.unwrap_or(60);
                        let (mut disk_mibs, mut disk_iops) = (DISK_MIBS_INCLUDED, DISK_IOPS_INCLUDED);
                        job.cpu = Some(size.cpu);
                        // A spot machine says when AWS takes it back, with a link only it has.
                        job.notice = (!on_demand).then(|| crate::crypto::random_token(18));
                        let notice = job.notice.as_ref().map(|t| if gitlab { format!("{plane_url}/interrupted?gl={}&t={t}", gitlab::local(&job.gitlab, job.job_id)) } else if gitea { format!("{plane_url}/interrupted?gt={}&t={t}", gitea_jobs::record(&job.gitea, job.job_id, job.gitea_again)) } else { format!("{plane_url}/interrupted?runner={name}&t={t}") });
                        // (With an image of a repository's folder: taken by the machine's own `superci-job`, which asks
                        // before anything else whether the job may run there, then reads the folder.)
                        let own = spec.taken_image();
                        let (work, asked) = match (&work, own) { (Work::GitHub { jit, check }, Some(_)) => (Work::GitHub { jit: jit.clone(), check: None }, check.clone()), _ => (work.clone(), None) };
                        let user_data = aws::runner_user_data_for(&work, self.machine_minutes(&place, &job.queue), spec.os(), notice.as_deref())?;
                        // What a job writes most goes on the machine's own NVMe disk when it has one, or in memory
                        // when its label asks (`scratch=ramdisk`).
                        let user_data = aws::with_scratch(user_data, spec.ramdisk());
                        // A Linux machine says how its own start went, with a link only it has.
                        // (Never a reason for a machine not to start: without a link it can use, it starts as before.)
                        let user_data = if spec.os() == "linux" && plane_url.starts_with("https://") {
                            let token = job.hello.get_or_insert_with(|| crate::crypto::random_token(18)).clone();
                            let link = if gitlab { format!("{plane_url}/hello?gl={}&t={token}", gitlab::local(&job.gitlab, job.job_id)) } else if gitea { format!("{plane_url}/hello?gt={}&t={token}", gitea_jobs::record(&job.gitea, job.job_id, job.gitea_again)) } else { format!("{plane_url}/hello?runner={name}&t={token}") };
                            aws::with_hello(user_data.clone(), &link).unwrap_or(user_data)
                        } else if spec.os() == "windows" && plane_url.starts_with("https://") {
                            // (A Windows machine says the same, and sends its runner's lines as they are written.)
                            let token = job.hello.get_or_insert_with(|| crate::crypto::random_token(18)).clone();
                            let who = if gitlab { format!("gl={}", gitlab::local(&job.gitlab, job.job_id)) } else { format!("runner={name}") };
                            aws::with_hello_windows(user_data.clone(), &format!("{plane_url}/hello?{who}&t={token}")).unwrap_or(user_data)
                        } else { user_data };
                        let mut launched = None;
                        // Its regions in order: the next when this one has no room (capacity or quota) for any of the types.
                        // (Spot: the region where a job costs least first, the first counted a little cheaper.)
                        // (Spot: first the pools near the cheapest in any region, then each region whole: see `spot_steps`.)
                        let steps = if on_demand { self.place_regions(&a, &place, spec.region.as_deref()).into_iter().map(|r| (r, types.clone(), vec![])).collect() } else { self.spot_steps(&a, &place, spec.region.as_deref(), &types, spec.os(), &creds, &taken_back, now).await };
                        let mut each = steps.iter();
                        loop {
                            let Some((region, kinds, out)) = each.next() else { break };
                            if self.clock.now_ms().saturating_sub(began) > LAUNCH_BUDGET_MS { return Ok(Tried::OutOfTime) }
                            let said = |what: &str| format!("{region}{}: {what}", if on_demand { " on-demand" } else { "" });
                            // (Its image and its network looked up side by side.)
                            let (image, network) = futures::future::join(self.image(a.account(), region, &spec, &creds, now), self.network(&a, region, &creds, now)).await;
                            let (image, image_gb, build) = match image { Ok(i) => i, Err(e) => { last = said(&e); continue } };
                            // Never smaller than its image's disk (Windows' is 100 GB).
                            disk_gb = disk_gb.max(image_gb);
                            let network = network?;
                            let types = self.offered(region, kinds, &creds, now).await;
                            // Spot pools that had no machine in the last quarter of an hour, or took one back in the last
                            // half hour: asked last.
                            let avoid = if on_demand { vec![] } else { self.pools_to_avoid(a.account(), region, &taken_back, now).await };
                            // Many jobs queued at once: AWS lets a few requests through and refuses the rest for a
                            // moment ("RequestLimitExceeded"). The launch waits and asks again by itself, each job
                            // after a wait of its own (see `aws::run_instance`).
                            // The disk's speed: by the machine's size unless the label or the default machine says.
                            (disk_mibs, disk_iops) = disk_speed(job.cpu.unwrap_or(4), disk_gb, &spec);
                            let mut skip = self.pools_to_skip(a.account(), region, !on_demand, self.clock.now_ms()).await;
                            skip.extend(out.iter().cloned());
                            // The spot pools left after the best has no machine are asked in one request, unless
                            // this role lately could not.
                            let fleet = !on_demand && !self.store.get(&format!("{notes}{NO_FLEET_KEY}")).await.ok().flatten().and_then(|at| at.parse::<u64>().ok()).is_some_and(|at| before(now, at + 600_000));
                            // GitHub's cache, kept in this region's bucket, for a Linux machine of a GitHub job.
                            // (A GitLab job's machine is known by its runner's id: the job that runner takes is its own.)
                            let cache_runner = if gitlab { format!("gl:{}", gitlab::local(&job.gitlab, job.runner_id.unwrap_or_default())) } else { name.clone() };
                            // Docker's images from the cache: on the Ubuntu whose Docker keeps them in containerd. Set up at
                            // the start, on a disk of its own, only for a job whose last run used images, or, a job with
                            // no last run, whose repository's jobs did (see `layers::plan`); kept after every job.
                            // (`docker-cache=false`: Docker as it comes, nothing kept; `true`: the store from the start.)
                            let images = !gitea && spec.os() == "linux" && spec.ubuntu(now) == "ubuntu26" && spec.docker_cache != Some(false);
                            let used = if images { get_json::<crate::layers::Images>(self.store, &crate::layers::images_key(&job.repo, &job.workflow, &job.name)).await.ok().flatten() } else { None };
                            // (A job whose own last run said nothing, or is gone: its repository's other jobs.)
                            // (Only a job with images has a last run's word read: `used` is none for the others.)
                            let setup = images && (spec.docker_cache == Some(true) || crate::layers::plan(used.as_ref(), now) || (used.as_ref().is_none_or(|u| now.saturating_sub(u.at) >= crate::layers::PLAN_MS)
                                && crate::layers::plan(get_json::<crate::layers::Images>(self.store, &crate::layers::repo_images_key(&job.repo)).await.ok().flatten().as_ref(), now)));
                            // A job whose files are in memory or on its machine's own disk keeps the layers there
                            // too (the store's folder is bound there with Docker's): no disk of their own, which
                            // would be slower than either.
                            // (Linux only: AWS's place refuses a RAM disk or a local disk elsewhere, see `Capacity::refuses`.)
                            let on_scratch = spec.scratch.is_some();
                            // (One cache for a CI, in its first AWS account: a machine in a further one reaches it by links.)
                            let cache_creds = if a.name.is_empty() { Some(creds.clone()) } else { match self.aws_connection().await.ok().flatten().filter(|h| h.connected) { Some(home) => self.aws_creds(plane_url, &home).await.ok(), None => None } };
                            let (user_data, set_up, keeps) = match &cache_creds {
                                // (A Gitea job has Gitea's own cache server on its machine, not SuperCI's yet.)
                                Some(c) if !gitea => self.with_cache(user_data.clone(), region, spec.os(), spec.arch(), images, setup, c, plane_url, &cache_runner, &key, now).await,
                                _ => (user_data.clone(), false, false),
                            };
                            job.layers = set_up;
                            job.keeps = keeps;
                            let user_data = match (&work, own, &cache_creds) {
                                (Work::GitHub { jit, .. }, Some(image), Some(c)) => {
                                    let order = serde_json::json!({ "jit": jit, "image": image, "check": asked, "notice": notice, "base": if spec.os() == "windows" { "windows-2025" } else if spec.ubuntu(now) == "ubuntu24" { "ubuntu-24.04" } else { "ubuntu-26.04" }, "build": build });
                                    match self.with_image(user_data, order, region, &spec, c, plane_url, &cache_runner, &key, now).await { Ok(u) => u, Err(e) => { last = said(&e); continue } }
                                }
                                _ => user_data,
                            };
                            let launch = Launch { region, network: network.as_ref(), image: &image, types: &types, user_data: &user_data, disk_gb, disk_mibs, disk_iops, tags: &tags, spot: !on_demand, os: spec.os(),
                                clock: Some(self.clock), skip: &skip, avoid: &avoid, timer: Some(self.timer), jitter_ms: (job.job_id % 8) * 120, fleet, store_disk: (job.layers && !on_scratch).then_some(cache::STORE_DISK) };
                            let mut told = aws::Told::default();
                            let machine = aws::run_instance(self.http, &creds, &launch, now, &mut told).await;
                            if let Some(e) = told.fleet_refused.take() {
                                let _ = self.store.put(&format!("{notes}{NO_FLEET_KEY}"), now.to_string()).await;
                                self.note_permission::<()>("aws", "AskSpotPoolsAtOnce", &Err(e)).await;
                            } else if fleet && told.asked.iter().any(|a| a.4 > 0) { self.note_permission(a.account(), "AskSpotPoolsAtOnce", &Ok(())).await }
                            // The launch template of a request for many pools is removed: after the request at hand
                            // is answered where the runtime can do that (it is in the way of nothing, and the job's
                            // machine is the sooner known), else now. Noted first, so that one not removed for any
                            // reason is removed by a sweep.
                            if let Some(name) = told.template_left.take() {
                                let _ = self.store.put(&template_key(a.account(), region, &name), now.to_string()).await;
                                if !self.timer.later(&format!("template {region} {name} {place}")) { self.remove_template(a.account(), &creds, region, &name).await }
                            }
                            // Each request and its answer is kept with the job (the last two dozen).
                            let mut at = self.clock.now_ms().saturating_sub(job.at_ms).saturating_sub(told.asked.iter().map(|a| a.3).sum());
                            for (kind, zone, said, ms, pools, usd) in told.asked.drain(..) { job.asks.push(Ask { at, kind, zone, spot: !on_demand, said, ms, pools, usd }); at += ms }
                            for kind in told.priced_out.drain(..) { if !job.priced_out.contains(&kind) { job.priced_out.push(kind) } }
                            if job.asks.len() > 24 { let over = job.asks.len() - 24; job.asks.drain(..over); }
                            // A zone AWS does not offer a type in is not asked for it again (for a day).
                            for (kind, zone, said) in &told.refused { if said == "Unsupported" && !zone.is_empty() { let _ = self.store.put(&unoffered_key(a.account(), region, kind, zone), now.to_string()).await; } }
                            // One request's worth of spot pools asked, none with a machine, and others left: the job
                            // goes on with those in a moment (see `MORE_SPOT`), before any on-demand machine. (Others left
                            // is said only with no machine, and AWS's last word one of no room: see `aws::run_instance`.)
                            let more = told.more && !on_demand && job.spot_rounds < 2;
                            // A spot pool with no machine now is remembered, for the jobs that come next.
                            if !on_demand { for (kind, zone, said) in &told.refused { if said == "InsufficientInstanceCapacity" && !zone.is_empty() { let _ = self.store.put(&pool_key(a.account(), region, kind, zone), now.to_string()).await; } } }
                            // Still refused for the rate of requests after its waits: the next spot region, and with
                            // none left the job waits and asks for spot again (`SPOT_THROTTLE_WAIT_MS`) before it goes on
                            // down the order. Said with the job, should it end up on-demand.
                            if !on_demand && machine.as_ref().is_err_and(|e| e.starts_with("RequestLimitExceeded")) {
                                throttled = true;
                                quota_only = false;
                                answers.push(said("RequestLimitExceeded"));
                                last = said(machine.as_ref().err().map(String::as_str).unwrap_or_default());
                                continue
                            }
                            // The account's AWS organization allows no spot machines (a policy of the organization, which
                            // nothing in the account lifts: no permission of the control plane's is missing). As with no
                            // room for one, the job goes on down the order, and says why it ran on-demand.
                            if !on_demand && machine.as_ref().is_err_and(|e| aws::refusal(e).is_some_and(|r| r.by == aws::By::Organization)) {
                                quota_only = false;
                                let _ = self.store.put(&format!("{notes}{SPOT_NOT_ALLOWED_KEY}"), now.to_string()).await;
                                answers.push(said(SPOT_NOT_ALLOWED));
                                last = said(machine.as_ref().err().map(String::as_str).unwrap_or_default());
                                break
                            }
                            // AWS's budget for the account reached its limit and put its rule on this control plane's
                            // role (a budget its owner asked for: see `Routing::aws_budget`). No permission is
                            // missing and no other region or kind of machine would start: the job says what it is.
                            if machine.as_ref().is_err_and(|e| self.stopped_by_budget(e)) {
                                let _ = self.store.put(BUDGET_STOPPED_KEY, now.to_string()).await;
                                return Err(format!("{BUDGET_STOPPED}: raise the account's limit on Runners in the {} dashboard (that lifts it), or wait for next month", self.config.name()))
                            }
                            self.note_permission(a.account(), "LaunchOnlyTaggedMachines", &machine).await;
                            match machine {
                                Ok(m) => {
                                    // (A machine started: the budget's rule, if it was on the role, is off it.)
                                    if self.store.get(BUDGET_STOPPED_KEY).await.ok().flatten().is_some() { let _ = self.store.delete(BUDGET_STOPPED_KEY).await; }
                                    launched = Some((region.clone(), m, network.is_some_and(|n| n.private)));
                                    break
                                }
                                Err(e) if aws::out_of_room(&e) => {
                                    if more { return Ok(Tried::MoreSpot) }
                                    let quota = ["VcpuLimitExceeded", "MaxSpotInstanceCountExceeded"].iter().any(|c| e.starts_with(c));
                                    quota_only &= quota;
                                    if on_demand { on_demand_refused = true; on_demand_quota_only &= quota }
                                    // (A region asked twice, its pools near the cheapest first, says so once.)
                                    let answer = said(e.split(':').next().unwrap_or(&e));
                                    if !answers.contains(&answer) { answers.push(answer) }
                                    last = said(&e);
                                }
                                // A network that is no longer there (removed, made again): looked up anew next try.
                                Err(e) => {
                                    if e.starts_with("InvalidSubnet") || e.starts_with("InvalidGroup") || e.starts_with("InvalidSecurityGroup") { self.cache.network.borrow_mut().clear(); }
                                    // An image that is no longer there (the account's copy was replaced by a newer build): looked up anew next try.
                                    if e.starts_with("InvalidAMIID") { self.cache.image.borrow_mut().clear(); }
                                    return Err(e)
                                }
                            }
                        }
                        let Some((region, machine, private)) = launched else {
                            // No region has room: what the regions said of spot goes with the job, down the order.
                            if !answers.is_empty() && tried_spot { job.spot_refused = Some(answers.join("; ").chars().take(300).collect()) }
                            job.spot_ending = self.spot_ending(job).await;
                            return Ok(Tried::NoRoom)
                        };
                        if !on_demand { job.spot_refused = None }
                        job.private = private;
                        // Spot: its zone's price now. On-demand: AWS's list price. Settled at the prices in effect when it ends.
                        let price = if on_demand { let p = aws::on_demand_price(self.http, &creds, &region, &machine.kind, spec.os(), now).await; self.note_permission(a.account(), "Prices", &p).await; p.ok() }
                            else { aws::spot_price(self.http, &region, Some(&machine.zone), &creds, &machine.kind, spec.os(), now).await.ok() };
                        let cpu = job.cpu.unwrap_or(4);
                        job.usd_per_hour = Some(price.unwrap_or_else(|| aws::on_demand_usd_per_hour(cpu, spec.ram_gb.unwrap_or(cpu * 4), now)) + aws::extras_usd_per_hour(aws::disk_gb_month(&region, now), disk_gb, disk_mibs, disk_iops, !private, now) + store_disk_usd_per_hour(aws::disk_gb_month(&region, now), job.layers && spec.scratch.is_none(), now));
                        job.region = Some(region);
                        job.zone = Some(machine.zone).filter(|z| !z.is_empty());
                        job.disk_gb = Some(disk_gb);
                        job.disk_mibs = Some(disk_mibs).filter(|m| *m > DISK_MIBS_INCLUDED);
                        job.disk_iops = Some(disk_iops).filter(|i| *i > DISK_IOPS_INCLUDED);
                        // (In memory as its label asked, or on its machine's own disk: a machine type that has one uses it.)
                        job.ramdisk = spec.ramdisk();
                        job.local_disk = !job.ramdisk && spec.os() == "linux" && machine.kind.split('.').next().is_some_and(|family| family.ends_with('d') && crate::spec::FAMILIES.iter().any(|(f, _)| *f == family));
                        Ok(Tried::Started(machine.id, machine.kind))
                    }.await,
                    Runner::Own => async {
                        // (Sized for the job where it was placed.)
                        job.cpu = Some(size.cpu);
                        let function = self.config.records.modal_function(&place);
                        job.usd_per_hour = Some(if self.config.own_cloud == "modal" { modal_price(size, function, now) } else { cloudflare_usd_per_hour(size, now) });
                        if self.config.own_cloud == "cloudflare" { job.waiting_usd_per_hour = Some(cloudflare_waiting_usd_per_hour(size, now)) }
                        let containers = self.containers.ok_or("no containers here")?;
                        let minutes = self.machine_minutes(&self.config.own_cloud, &job.queue);
                        if let (Some(own), Work::GitHub { jit, check }) = (spec.taken_image(), &work) {
                            let (order, from) = self.container_order(&self.config.own_cloud, &spec, own, check.as_deref());
                            let launch = ContainerStart { place: place.clone(), name: name.clone(), job: key.clone(), minutes, size, gpu: size.gpu.map(String::from), body: serde_json::Value::Null, order, image: from };
                            return self.first_container(plane_url, &launch, jit, job, own, now).await.map(|id| Tried::Started(id, machine_name(size)))
                        }
                        job.notice = function.then(|| crate::crypto::random_token(18));
                        if let Some(t) = &job.notice {
                            let id = containers.start_function(&name, &work, minutes, size, image.map(|i| (i.reference.as_str(), i.modal_secret.as_deref())), &format!("{plane_url}/interrupted?runner={name}&t={t}")).await?;
                            return Ok(Tried::Started(id, format!("{}-function", machine_name(size))))
                        }
                        let slim = small(&spec).then(|| small_at(&self.config.own_cloud));
                        Ok(Tried::Started(match image.map(|i| (i.reference.as_str(), i.modal_secret.as_deref())).or(slim.as_deref().map(|s| (s, None))) { Some((i, secret)) => containers.start_from(&name, &work, minutes, size, i, secret).await?, None => containers.start(&name, &work, minutes, size).await? }, machine_name(size)))
                    }.await,
                    Runner::Launcher(a) => async {
                        job.cpu = Some(size.cpu);
                        // (Priced as its capacity is had: Cloudflare's, else Modal's, see `capacity_of`.)
                        let provider = self.config.records.provider_of(&a.cloud);
                        // A Modal launcher not asked for a while starts from nothing, longer than a call waits with
                        // a machine to start on top: a launch cut off that way still starts one nothing knows of.
                        // Woken first, whatever it answers.
                        if provider == "modal" { let _ = self.http.send(Request::new("GET", &format!("{}/health", a.url))).await; }
                                                let function = self.config.records.modal_function(&place);
                        job.usd_per_hour = Some(if provider == "cloudflare" { cloudflare_usd_per_hour(size, now) } else { modal_price(size, function, now) });
                        if provider == "cloudflare" { job.waiting_usd_per_hour = Some(cloudflare_waiting_usd_per_hour(size, now)) }
                        let mut body = serde_json::json!({ "name": name, "job": job.job_id, "repo": job.repo, "max_minutes": self.machine_minutes(&a.cloud, &job.queue), "cpu": size.cpu, "ram_gb": size.ram_gb, "disk_gb": size.disk_gb, "location": self.config.cloudflare_location });
                        // (Modal's cores, to Modal's launcher alone: Cloudflare's reads only the CPUs, as it always has.)
                        // (How long its launcher may wait for an image Modal fetches the first time, before it says so.)
                        if provider == "modal" { body["waits"] = 15.into(); body["cores"] = modal_cores(if function { "functions" } else { "sandbox" }, size.cpu, now).into() }
                        // As a Function: with the link it says a preemption with.
                        job.notice = function.then(|| crate::crypto::random_token(18));
                        if let Some(t) = &job.notice { body["function"] = true.into(); body["notice"] = format!("{plane_url}/interrupted?runner={name}&t={t}").into() }
                        if provider == "cloudflare" { if let Some(i) = &self.config.cloudflare_image { body["image_url"] = i.clone().into() } }
                        if let Some(g) = size.gpu { body["gpu"] = g.to_uppercase().into() }
                        if let (Some(own), Work::GitHub { jit, check }) = (spec.taken_image(), &work) {
                            let (order, from) = self.container_order(provider, &spec, own, check.as_deref());
                            if let Some(from) = from { body[if provider == "cloudflare" { "image_url" } else { "image" }] = from.into() }
                            let launch = ContainerStart { place: place.clone(), name: name.clone(), job: key.clone(), minutes: self.machine_minutes(&a.cloud, &job.queue), size, gpu: None, body, order, image: None };
                            return self.first_container(plane_url, &launch, jit, job, own, now).await.map(|id| Tried::Started(id, "sandbox".into()))
                        }
                        // (An image of its own: where it is, and the Modal Secret that reaches a private registry.)
                        let slim = small(&spec).then(|| RunnerImage { reference: small_at(provider), modal_secret: None });
                        if provider == "cloudflare" { if let Some(i) = &slim { body["image_url"] = i.reference.clone().into() } }
                        let image = image.or(slim.as_ref().filter(|_| provider != "cloudflare"));
                        if let Some(i) = image { body["image"] = i.reference.clone().into(); if let Some(s) = &i.modal_secret { body["image_secret"] = s.clone().into() } }
                        let v = self.launcher_call(plane_url, &a, "/launch", with_work(body, &work)).await?;
                        let id = started_id(&v, &a.cloud)?;
                        // A launcher from before images of one's own starts GitHub's runner image whatever it is told
                        // (it says back no image): its sandbox is stopped, and the job says to update it.
                        if let Some(i) = image.filter(|i| v["image"].as_str() != Some(&i.reference)) {
                            let _ = self.launcher_call(plane_url, &a, "/stop", serde_json::json!({ "id": id })).await;
                            // (A further Modal workspace's is made again with `--account`.)
                            let records = &self.config.records;
                            let again = records.accounts.iter().find(|c| c.name == records.account_of(&a.cloud)).and_then(|c| c.cloud_id.as_ref()).map_or(a.cloud.clone(), |w| format!("modal --account={w}"));
                            return Err(format!("the {} launcher is from before images of your own, and would start GitHub's runner image in place of {}: update it ({})", cloud_name(&a.cloud), i.reference, way(To::Launcher(Some(&again)))))
                        }
                        // Nor one from before Functions, which starts a sandbox whatever it is told (it says so).
                        if function && v["kind"] != "function" {
                            let _ = self.launcher_call(plane_url, &a, "/stop", serde_json::json!({ "id": id })).await;
                            let records = &self.config.records;
                            let again = records.accounts.iter().find(|c| c.name == records.account_of(&a.cloud)).and_then(|c| c.cloud_id.as_ref()).map_or(a.cloud.clone(), |w| format!("modal --account={w}"));
                            return Err(format!("the {} launcher is from before Functions, and would start a sandbox: update it ({})", cloud_name(&a.cloud), way(To::Launcher(Some(&again)))))
                        }
                        Ok(Tried::Started(id, v["kind"].as_str().unwrap_or_default().to_string()))
                    }.await,
                    // A machine at a sandbox provider, asked for with its key (which stays here: the machine is told only
                    // its job). It ends by its own time, whatever becomes of this control plane.
                    Runner::Sandbox(s, k) => async {
                        let size = s.sized(size);
                        job.cpu = Some(size.cpu);
                        job.usd_per_hour = Some(sandbox_usd_per_hour(s, size, now));
                        match s.start_work(self.http, &k, &name, self.machine_minutes(&place, &job.queue), size, &work, self.timer).await {
                            Ok(id) => {
                                self.note_sandbox(s, &name, &id, self.machine_minutes(&place, &job.queue)).await;
                                Ok(Tried::Started(id, machine_name(size)))
                            }
                            Err(e) => match s.full(&e) { Some(said) => { full.push((place.clone(), e, said)); Ok(Tried::NoRoom) } None => Err(e) },
                        }
                    }.await,
                    // Offered to one of the runner's computers that is on with room for it: taken on its next ask, or
                    // (not taken in time) placed again, the next runner first (see `sweep`). Its machine costs nothing here.
                    Runner::Hosts(hosts) => async {
                        job.usd_per_hour = Some(0.0);
                        // (With the longest it may run: its computer ends its VM then.)
                        let minutes = self.machine_minutes(&place, &job.queue);
                        // (A job with an image of a repository's folder: taken by the computer itself, which asks before
                        // anything else whether it may run there, then reads the folder.)
                        // (One of SuperCI's on macOS the same: its Mac makes it, with its Xcode. And GitHub's small Ubuntu, which
                        // a computer has once a job asked for it.)
                        let ready = spec.ready_image().filter(|r| r.os == "macos").map(|r| r.name);
                        let own = spec.taken_image().or(ready.as_deref()).or_else(|| spec.small().then_some(crate::job_image::SLIM));
                        let (work, asked) = match (&work, own) { (Work::GitHub { jit, check }, Some(_)) => (Work::GitHub { jit: jit.clone(), check: None }, check.clone()), _ => (work.clone(), None) };
                        let mut told = work.json();
                        told["max_minutes"] = minutes.into();
                        if let Some(i) = own { told["image"] = i.into() }
                        if spec.small() { told["base"] = crate::job_image::SLIM.into() }
                        if let Some(link) = asked { told["check"] = link.into() }
                        // (What the computer's own app shows of it: its repository and job.)
                        told["repo"] = job.repo.clone().into();
                        told["title"] = job.name.clone().into();
                        // (Its architecture: a Mac with Apple silicon runs an x64 job by Rosetta, on a disk of its own.)
                        told["arch"] = spec.arch().into();
                        // (What its VM runs, as root in the job's image: an AWS machine's start-up script, Docker
                        // started by it, as a VM has no systemd.)
                        // (A macOS job: in a macOS VM, its runner the image's.)
                        let macos = spec.os() == "macos";
                        if macos && own.is_some() { told["xcodes"] = serde_json::json!(crate::hosts::common_xcodes(&crate::hosts::all(self.store).await?, now)) }
                        let script = if macos { told["os"] = "macos".into(); crate::aws::mac_vm_script(&work, minutes)? } else { crate::aws::vm_script(&work, minutes)? };
                        let script = match (&work, own) { (Work::GitHub { jit, .. }, Some(_)) => crate::aws::in_image(&script, jit).expect("a script that starts a runner"), _ => script };
                        // GitHub's cache (and the tools') on the computer itself, through its cache node (see
                        // `hosts::CACHE_NODE`): the entries' records here, scoped as every machine's.
                        let cache = has_cache(self.config.routing.cache.off, gitlab || gitea, spec.on_machine(), &plane_url).then(|| crate::crypto::random_token(18));
                        let with = if macos { aws::with_cache_macos } else { aws::with_cache };
                        // (Its hook shows as a step of the job's: only where a job of its repository needed it, as far as
                        // can be read: the job starts without it all the same.)
                        let ref_too = macos && cache::maybe_default(job.branch.as_deref().unwrap_or_default(), job.default_branch.as_deref().unwrap_or_default())
                            && self.store.get(&ref_wanted_at(job.repo_id.unwrap_or_default())).await.is_ok_and(|v| v.is_some());
                        told["script"] = match &cache {
                            Some(t) => with(script.clone(), &format!("{}/cache/{t}", crate::hosts::CACHE_NODE)).map(|s| if ref_too { aws::with_ref_macos(s) } else { s }).unwrap_or(script),
                            None => script,
                        }.into();
                        let recent = if hosts.len() > 1 { self.newest_jobs(32).await.unwrap_or_default() } else { Vec::new() };
                        let times = crate::hosts::durations(job, &recent);
                        // (What its last runs used of their memory: on a computer whose VMs give memory back, it is
                        // counted at that, else at half what it asks for, so more jobs run at once there.)
                        let peak = crate::history::memory_peak(self.store, &job.repo, &job.workflow, &job.name).await?;
                        match crate::hosts::offer(self.store, self.clock.now_ms(), &place, &spec, &name, &key, told, public, &times, peak).await? {
                            Some((host, computer, size)) => {
                                if let Some(t) = &cache {
                                    let until = self.clock.now_ms() + (minutes as u64 + 30) * 60_000;
                                    let arch = if spec.arch() == "arm64" { "aarch64" } else { "x86_64" };
                                    let _ = cache::add_machine(self.store, t, &cache::Machine { region: crate::hosts::cache_region(&host), arch: arch.into(), until, runner: if gitlab { format!("gl:{}", gitlab::local(&job.gitlab, job.runner_id.unwrap_or_default())) } else { name.clone() }, job: key.clone(), image: false, ..Default::default() }).await;
                                }
                                // (That computers before it lack its Xcode, or its architecture, stays said.)
                                if !job.past_computers() { job.computer_note = None }
                                (job.cpu, job.computer) = (Some(size.cpu), Some(computer));
                                // (Not woken: the sweep, each minute, places it again all the same.)
                                let _ = self.timer.wake_in(crate::hosts::OFFER_MS).await;
                                Ok(Tried::Started(format!("{host}/{name}"), machine_name(size)))
                            }
                            // (No computer with room: all busy, too little free disk, or the room taken a moment ago by another job.)
                            None => {
                                if !job.past_computers() { job.computer_note = Some(crate::hosts::no_room(&place, &hosts, &spec, self.clock.now_ms(), public, peak)) }
                                last = format!("{ROOM_TAKEN}{}{limit}", crate::hosts::waits_for(&place, &hosts, &spec, self.clock.now_ms(), public, peak));
                                Ok(Tried::NoRoom)
                            }
                        }
                    }.await,
                };
                match tried {
                    Ok(Tried::Started(id, kind)) => { started = Some((id, kind)); break }
                    Ok(Tried::Carried) => { job.failed_at.clear(); return self.keep_own(&key, job).await }
                    Ok(Tried::NoRoom) => {}
                    Ok(Tried::OutOfTime) => { out_of_time = true; break }
                    Ok(Tried::MoreSpot) => { more_spot = true; break }
                    // Remembered with the job: its next try starts with the places that have not failed it.
                    Err(e) => {
                        if !job.failed_at.contains(&place) { job.failed_at.push(place.clone()) }
                        // AWS failing alike for its spot and its on-demand machines (its network, its permissions) is said once.
                        if !(self.config.records.aws_on_demand(&place) && failures.iter().any(|(p, said)| self.config.records.aws_spot(p) && self.config.records.account_of(p) == self.config.records.account_of(&place) && *said == e)) { failures.push((place, e)) }
                    }
                }
            }
            if gone { return self.unstarted(&key, job).await }
            // (Never with a machine: more spot pools to ask ends the tries before any starts.)
            if more_spot { job.spot_rounds += 1; return Err(MORE_SPOT.into()) }
            // Out of time with spot machines refused: the next try starts below them.
            if out_of_time {
                if !answers.is_empty() && !job.spot_again { job.no_spot = true; job.spot_refused = Some(answers.join("; ").chars().take(300).collect()) }
                job.spot_ending = self.spot_ending(job).await;
                last = format!("{last} (out of time for more tries)");
            }
            let (machine_id, machine_type) = match started {
                Some(m) => { job.failed_at.clear(); job.spot_rounds = 0; m }
                None => {
                    // A sandbox provider's account runs no more now. With jobs of this control plane's own there, this
                    // one waits for one of them to end; with none, what it may have is used by something else, or is
                    // less than the job asks: tried again twice like any failed start, then it fails with what was said.
                    let mut waits = None;
                    for (place, e, said) in full {
                        if self.live_jobs().await.unwrap_or_default().iter().any(|(_, j)| j.job_id != job.job_id && place_of(j) == place && active(j)) {
                            let until = self.clock.now_ms() + FULL_FOR_MS;
                            let _ = self.store.put_until(&full_key(&place), format!("{until} {said}"), until).await;
                            waits.get_or_insert(no_more(&place, &said));
                        } else { failures.push((place, e)) }
                    }
                    if let Some(why) = waits { return Err(format!("{PLACE_FULL}{why}")) }
                    // An account allowed no GPU machines (AWS's quota for them starts at 0): no use waiting. Seen when
                    // every refusal was for the account's limits, or every on-demand one was (spot may have said
                    // something else: a type a zone does not have).
                    let no_quota = quota_only || (on_demand_refused && on_demand_quota_only);
                    if spec.gpu.is_some() && no_quota && !answers.is_empty() && !self.gpu_machines_up(self.config.records.account_of(&job.cloud), job.job_id).await {
                        let (spot, od) = ("“All G and VT Spot Instance Requests” (https://console.aws.amazon.com/servicequotas/home/services/ec2/quotas/L-3819A6DF)", "“Running On-Demand G and VT instances” (https://console.aws.amazon.com/servicequotas/home/services/ec2/quotas/L-DB2E81BA)");
                        let why = format!("{NO_GPU_QUOTA}{}{}", match (tried_spot && quota_only, tried_on_demand) { (true, true) => format!("{spot} or {od}"), (true, false) => spot.to_string(), _ => od.to_string() }, " in each region it uses");
                        if failures.is_empty() { return Err(why) }
                        failures.push(("aws".into(), why));
                        answers.clear();
                    }
                    // Every refusal was for the account's limits, on-demand's among them, for a machine that is no GPU
                    // one (those are said above). (With only spot asked, the job waits for a spot machine as before.)
                    let at_limit = failures.is_empty() && !out_of_time && quota_only && tried_on_demand && !answers.is_empty() && spec.gpu.is_none();
                    // Kept off spot machines (run again after AWS took one back, or spot paused), with on-demand's
                    // limit not letting its machine start: a job larger than that limit would wait for room that
                    // never comes, when the spot limit it ran under a moment ago is free. A spot machine is asked
                    // for again (the pool that took one back is asked last, see `pools_to_avoid`).
                    if at_limit && !tried_spot && !job.spot_again && matches!(self.place((job.provider != "local").then_some(job.repo.as_str()), &queue, &spec, gitlab, false, &SpotOut::default(), job.no_spot, &job.failed_at, None, public, Comes::Else).await, Ok(Placement::Run(p, _)) if p.iter().any(|(c, _, _)| self.config.records.aws_spot(c))) {
                        return Err(format!("{BACK_ON_SPOT}{}", answers.join("; ")))
                    }
                    if at_limit { return Err(format!("{AT_LIMIT}{}", answers.join("; "))) }
                    return Err(match failures.len() {
                        0 if out_of_time => last,
                        // Only spot machines were asked for, no region has one, and nothing else in the order can run
                        // it: it waits for one (see `WAIT_FOR_SPOT`).
                        0 if tried_spot && !tried_on_demand && !answers.is_empty() => format!("{WAIT_FOR_SPOT}{}", answers.join("; ")),
                        // No spot machine now, and on-demand refused only for the account's limit: it waits for a
                        // spot machine likewise (an on-demand one is asked for each time too, should the limit have room).
                        // (An on-demand refusal is among the answers: they are cleared only with a failure elsewhere.)
                        0 if tried_spot && on_demand_refused && on_demand_quota_only && spec.gpu.is_none() => format!("{WAIT_FOR_SPOT_AT_LIMIT}{}", answers.join("; ")),
                        0 if answers.len() > 1 => format!("AWS had no room for it: {}", answers.join("; ")),
                        0 => last,
                        // One place, and it failed: what it said, as it said it.
                        1 if answers.is_empty() && !out_of_time => failures.remove(0).1,
                        _ => {
                            // Every place refused what the job asks (none a hiccup): it fails at once (see below).
                            if answers.is_empty() && !out_of_time && failures.iter().all(|(_, e)| refuses_alike(e)) { intrinsic = true; job.cloud = String::new() }
                            let mut said = vec![];
                            if !answers.is_empty() { said.push(format!("AWS had no room ({})", answers.join("; "))) }
                            // (A refusal that names its cloud already is said as it is: "AWS lets this account…", not "AWS: AWS lets…".)
                            said.extend(failures.iter().map(|(place, e)| if e.starts_with(&format!("{} ", cloud_name(place))) { e.clone() } else { format!("{}: {e}", cloud_name(place)) }));
                            if out_of_time { said.push("out of time for more tries".into()) }
                            format!("{SEVERAL}{}", said.join("; "))
                        }
                    })
                }
            };
            job.state = "launched".into();
            if let Some(since) = job.spot_limit_wait.take().or(job.spot_throttle_wait.take()) { job.spot_waited_ms = Some(began.saturating_sub(since)) }
            job.spot_throttle_wait = None;
            // (Counted once, whatever tries it takes.)
            if job.launched_ms.is_none() {
                if let Some(v) = &job.no_xcode { let _ = crate::xcodes::went(self.store, v, self.clock.now_ms()).await; }
                if let Some(a) = &job.no_arch { let _ = crate::archs::went(self.store, a, 1, self.clock.now_ms()).await; }
            }
            job.launched_ms = Some(self.clock.now_ms());
            job.machine_id = Some(machine_id);
            // Its CPUs are the machine's (AWS may give a larger size than asked when the family has no such size).
            if let Some(c) = crate::spec::aws_type_cpus(&machine_type) { job.cpu = Some(c) }
            job.machine_type = Some(machine_type);
            // Its job ended at its code host while the machine was being asked for (cancelled before any runner took
            // it): the machine it has just been given is kept a moment for the next job.
            if self.store.get(&gone_key(job)).await.ok().flatten().is_some() {
                let _ = self.store.delete(&gone_key(job)).await;
                self.keep_idle(job).await?;
                job.began = true;
                return self.keep_own(&key, job).await
            }
            self.keep_own(&key, job).await?;
            self.timer.wake_in(60_000).await
        }.await;
        if turn { self.turn_over().await }
        if let Err(e) = result {
            // Its job ended at its code host meanwhile (cancelled): nothing is tried again.
            if self.store.get(&gone_key(job)).await.ok().flatten().is_some() || self.ended_meanwhile(&key, job).await { return self.unstarted(&key, job).await }
            self.withdraw_runner(job).await;
            job.runner_id = None;
            if let (Some(asks), true) = (asks, [WAIT_FOR_SPOT, WAIT_FOR_SPOT_AT_LIMIT, AT_LIMIT].iter().any(|w| e.starts_with(w))) {
                if let Some(s) = self.cache.sweeping.borrow_mut().as_mut() { s.refused.insert(asks, (e.clone(), job.cloud.clone(), job.on_demand)); }
            }
            // Spot pools left to ask: gone on with in a moment, and not counted as a start that failed.
            if e == MORE_SPOT {
                job.state = "waiting".into();
                job.error = Some("waiting: asking AWS's other spot pools for a machine".into());
                self.keep_own(&key, job).await?;
                return self.timer.wake_in(1_000).await;
            }
            if let Some(why) = e.strip_prefix(PLACE_FULL) {
                job.state = "waiting".into();
                job.error = Some(format!("waiting: {why}"));
                self.keep_own(&key, job).await?;
                return self.timer.wake_in(20_000).await;
            }
            // The account's limits of running CPUs. While machines of this control plane's own are up there (or
            // ended a moment ago: AWS counts one a little longer than it runs), the job waits for one to end, as on
            // GitHub's own runners, and the sweep tries it again. With none of its own, the limit is below what the
            // job asks or used by something else in the account: tried again twice like any failed start, then it
            // fails saying which limits to raise.
            if let Some(said) = e.strip_prefix(BACK_ON_SPOT) {
                job.no_spot = false;
                job.spot_again = true;
                job.state = "waiting".into();
                job.error = Some(format!("waiting: an on-demand machine for it does not fit your AWS account's on-demand limit; asking for a spot machine again ({})", said.chars().take(160).collect::<String>()));
                self.keep_own(&key, job).await?;
                return self.timer.wake_in(2_000).await;
            }
            let e = match e.strip_prefix(AT_LIMIT) {
                None => e,
                Some(said) => {
                    let (ours, ended) = self.aws_machines_up(self.config.records.account_of(&job.cloud), job.job_id).await;
                    if ours > 0 {
                        job.state = "waiting".into();
                        job.error = Some(format!("{AT_LIMIT_WAITING}{ours} of your job{} there; it starts when one ends ({})", if ours == 1 { "" } else { "s" }, said.chars().take(160).collect::<String>()));
                        self.keep_own(&key, job).await?;
                        return self.timer.wake_in(20_000).await;
                    }
                    // None running, one ended a moment ago: AWS counts it a little longer. Nothing is waited for but that.
                    if ended > 0 {
                        job.state = "waiting".into();
                        job.error = Some(format!("waiting: AWS still counts a machine of yours that ended a moment ago against your account's limit of running CPUs; trying again ({})", said.chars().take(160).collect::<String>()));
                        self.keep_own(&key, job).await?;
                        return self.timer.wake_in(20_000).await;
                    }
                    format!("Your AWS account's limits do not let this machine start: it asks for {} CPUs ({said}). Ask AWS for more in Service Quotas: “All Standard (A, C, D, H, I, M, R, T, Z) Spot Instance Requests” (https://console.aws.amazon.com/servicequotas/home/services/ec2/quotas/{}) or “Running On-Demand Standard (A, C, D, H, I, M, R, T, Z) instances” (https://console.aws.amazon.com/servicequotas/home/services/ec2/quotas/L-1216C47A).",
                        job.cpu.unwrap_or(4), aws::SPOT_CPU_QUOTA)
                }
            };
            // No GPU machines allowed in the AWS account, or a launcher refusing what was asked (Modal: no GPUs
            // without a payment method): every job asking for it fails alike, at once.
            if !e.starts_with(SEVERAL) && refuses_alike(&e) { intrinsic = true; job.cloud = String::new() }
            // No spot machine anywhere and no other place for it: it waits for one, however long (as for a place that is full).
            // (Or for room on your own computers.)
            if e.starts_with(WAIT_FOR_SPOT) || e.starts_with(WAIT_FOR_SPOT_AT_LIMIT) || e.starts_with(ROOM_TAKEN) {
                job.state = "waiting".into();
                // (Why it waits says what a note of the same computers would.)
                if e.starts_with(ROOM_TAKEN) && !job.past_computers() { job.computer_note = None }
                job.error = Some(match e.strip_prefix(ROOM_TAKEN) { Some(why) => format!("waiting: {why}"), None => format!("{})", e.chars().take(280).collect::<String>()) });
                self.keep_own(&key, job).await?;
                return self.timer.wake_in(30_000).await;
            }
            if let Some(cloud) = e.strip_prefix(FETCHING) {
                job.state = "waiting".into();
                job.error = Some(format!("waiting: {cloud} is fetching the image this job starts from, for the first time: that takes a few minutes"));
                self.keep_own(&key, job).await?;
                return self.timer.wake_in(10_000).await;
            }
            // A place was picked and starting the machine failed (Cloudflare "temporarily unavailable", a spot shortage):
            // tried again, twice; GitHub would otherwise keep the job queued for a day. No place for it: failed at once.
            // (Not what AWS's budget stopped: trying again changes nothing until the rule is lifted. Said at once.)
            // (Asked again once, and still no answer: from then on no try is counted, it waits for them, see `patience`.)
            let now = self.clock.now_ms();
            let first = job.retries == 0;
            let away = !first && not_answered(&e) && now.saturating_sub(job.at_ms) < patience(&e);
            if (checking_room || !job.cloud.is_empty()) && (away || job.retries < 2) && !e.contains(BUDGET_STOPPED) {
                if !away { job.retries += 1 }
                job.state = "waiting".into();
                job.error = Some(format!("waiting: {}, trying again ({})", if away { "what starts its machine does not answer now" } else { "starting its machine failed" }, e.chars().take(200).collect::<String>()));
                // (A sandbox provider's machine that would not start, once: another starts in seconds, so it is asked for
                // at once. Not where the account runs no more: that takes a while to change.)
                let soon = first && crate::sandboxes::Sandboxes::of(self.config.records.provider_of(&job.cloud)).is_some_and(|s| s.full(&e).is_none());
                // (Not before then, whatever else wakes the sweep meanwhile: a busy control plane would use every try up
                // within seconds. Spread by job, not all at once again.)
                let spread = (job.job_id % 16) * 250;
                let pause = if soon { 2_000 } else if e.contains("rate limit") || now.saturating_sub(job.at_ms) > 300_000 { 60_000 - spread } else { 20_000 - spread };
                job.held_until_ms = Some(now + pause);
                self.keep_own(&key, job).await?;
                return self.timer.wake_in(pause).await;
            }
            // GitHub is asked first whether the job still waits: cancelled a moment ago, what tells of it still on its
            // way, the runner that fails it would take a newer job with its label instead.
            if job.provider.is_empty() {
                if let Some((app, t)) = self.github_for(job).await {
                    if github::job_status(self.http, &app.api(), &t, &job.repo, job.job_id).await.is_ok_and(|s| s == "completed") { return self.unstarted(&key, job).await }
                }
            }
            job.state = "failed".into();
            job.error = Some(e.chars().take(700).collect());
            job.ended_ms.get_or_insert(self.clock.now_ms());
            self.keep_own(&key, job).await?;
            // It fails now at GitHub too, saying why, instead of waiting there a day: what its label asks that nothing
            // here can run, or a machine that would not start, three times. GitHub gives the failing runner any job with
            // the label, so not for what only its repository is refused (another repository's job could take it).
            if intrinsic || refused_gitlab || !job.cloud.is_empty() { self.fail_fast(plane_url, job, &e).await; }
        }
        Ok(())
    }

    /// A job nothing here can run (what its label asks: a machine no place has, like macOS, or a place not added): a
    /// small runner takes it and fails it before any step, saying why, rather than GitHub keeping it queued for
    /// a day. Only for what a label asks: GitHub gives a runner any job with its label, and every job with that label
    /// fails here alike. It runs where it costs least and starts soonest (Cloudflare, Modal, AWS), for ten minutes at
    /// most. A GitLab job is cancelled instead (GitLab can cancel one job).
    async fn fail_fast(&self, plane_url: &str, job: &mut Job, why: &str) {
        if job.on_gitea() { return self.gitea_give_up(job, why).await }
        if job.on_gitlab() {
            if let (Some(gl), Some(project)) = (self.gitlab_of(job), job.project_id) { let _ = gitlab::cancel_job(self.http, gl, project, job.job_id).await; }
            return;
        }
        // Where it may run, cheapest and soonest first (no runner is registered at GitHub when there is no place for it).
        enum Place { Own, Launcher(Launcher), Aws(AwsConnection), Sandbox(crate::sandboxes::Sandboxes, String) }
        let mut places = vec![];
        if self.own_containers() { places.push(Place::Own) }
        places.extend(["cloudflare", "modal"].iter().flat_map(|c| self.config.launchers.iter().filter(move |a| self.config.records.provider_of(&a.cloud) == *c)).map(|a| Place::Launcher(a.clone())));
        if let Ok(Some(a)) = self.aws_connection().await.map(|a| a.filter(|a| a.connected)) { places.push(Place::Aws(a)) }
        // (And each further AWS account's.)
        places.extend(self.further_aws().await.unwrap_or_default().into_iter().filter(|a| a.connected).map(Place::Aws));
        places.extend(self.config.sandbox_keys.iter().map(|(s, k)| Place::Sandbox(*s, k.clone())));
        // (Not where a rule over the CI keeps any repository off: GitHub gives it whichever job has the label, secrets and all.
        // With nowhere left, the run is cancelled at GitHub rather than left waiting a day.)
        let had = !places.is_empty();
        places = places.into_iter().filter_map(|p| {
            let cloud = match &p { Place::Own => "cloudflare".to_string(), Place::Launcher(a) => a.cloud.clone(), Place::Aws(a) => a.account().to_string(), Place::Sandbox(s, _) => s.word().to_string() };
            if self.config.ruled_out(None, &cloud, None, None).is_some() { return None }
            match p {
                Place::Aws(mut a) => { a.regions = self.config.rules.regions(None, self.aws_regions(&a)); (!a.regions.is_empty()).then_some(Place::Aws(a)) }
                p => Some(p),
            }
        }).collect();
        if places.is_empty() {
            if had { if let Some((app, token)) = self.github_for(job).await { let _ = github::cancel_run(self.http, &app.api(), &token, &job.repo, job.run_id).await; } }
            return
        }
        let Some(app) = self.app_of(job) else { return };
        let owner = Self::owner_of(app);
        let Ok(token) = self.installation_token(app, job.installation_id).await else { return };
        let label = if job.label.is_empty() { self.config.label.clone() } else { job.label.clone() };
        let name = format!("{}-{}{FAILING}", runner_prefix(self.config.name(), &self.config.plane_id), job.job_id);
        let Ok((jit, runner_id)) = github::jit_config(self.http, &app.api(), &token, &owner, &job.repo, &name, &[&label], "/home/runner/work").await else { return self.fail_later(job, why).await };
        // Known by its name, as a job's runner is: it may take another job with the label (see `failed_by_runner`).
        let _ = self.store.put_until(&format!("runner:{name}"), job.job_id.to_string(), self.clock.now_ms() + RUNNER_KEPT_MS).await;
        // macOS (only a Mac of one's own runs it): what to do, in so many words.
        let mac = self.config.parse_taken(&label).and_then(|s| s.ok()).is_some_and(|s| s.os() == "macos") && why.starts_with("nowhere to run");
        let called = self.config.name();
        let line = if mac { format!("::error title={called} could not run this job::{called} has no Mac taking macOS jobs: `superci-host serve` on a Mac, or runs-on: macos-latest for GitHub's own.") }
            // A limit for the month: what to do is raising it or waiting (the whole CI's says so itself).
            else if why.contains(" reached its ") { format!("::error title={called} could not run this job::{}.{}", why.replace(['\r', '\n'], " ").trim_end_matches('.'), if why.contains("until the limit is raised") || why.contains(BUDGET_STOPPED) { String::new() } else { format!(" Raise that limit on Runners in the {called} dashboard, or wait for {}.", if why.contains(" a day") { "tomorrow" } else { "next month" }) }) }
            // A label that is not understood says itself what to write: nothing to add in the dashboard.
            else if why.contains("runs-on: ") { format!("::error title={called} could not run this job::{}.", why.replace(['\r', '\n'], " ").trim_end_matches('.')) }
            else { format!("::error title={called} could not run this job::{}. Change its runs-on, or add a place that can run it in the {called} dashboard.", why.replace(['\r', '\n'], " ").trim_end_matches('.')) };
        let work = Work::Fail { jit, why: crate::crypto::b64(line.as_bytes()) };
        let size = Size { cpu: 1, ram_gb: 4, disk_gb: 8, gpu: None };
        // The first place that starts it (a container that would not start, a cloud's hiccup: the next).
        let mut places = places.into_iter();
        loop {
            let Some(place) = places.next() else { break };
            let started: Result<()> = async {
                match place {
                    Place::Own => self.containers.ok_or("no containers")?.start(&name, &work, 10, size).await.map(|_| ()),
                    Place::Launcher(a) => {
                        let body = serde_json::json!({ "name": name, "job": job.job_id, "repo": job.repo, "max_minutes": 10, "cpu": 1, "ram_gb": 4, "disk_gb": 8, "location": self.config.cloudflare_location });
                        self.launcher_call(plane_url, &a, "/launch", with_work(body, &work)).await.map(|_| ())
                    }
                    Place::Sandbox(s, k) => {
                        let least = s.sized(Size { cpu: 1, ram_gb: 1, disk_gb: 1, gpu: None });
                        s.start_work(self.http, &k, &name, 10, least, &work, self.timer).await.map(|_| ())
                    }
                    Place::Aws(a) => {
                        let creds = self.aws_creds(plane_url, &a).await?;
                        let tags = vec![("Name".to_string(), machine_name_in_aws(self.config.name(), &job.repo, job.job_id)), ("superci-plane".into(), self.config.plane_id.clone()), ("superci-job".into(), job.job_id.to_string())];
                        // (The first two are the kind an AWS budget's rule lets through: see `aws::SAYS_WHY_TYPES`.)
                        let types = [aws::SAYS_WHY_TYPES[0].to_string(), aws::SAYS_WHY_TYPES[1].to_string(), "m7a.large".into()];
                        let user_data = aws::runner_user_data(&work, 10)?;
                        // A spot machine in the first region that has one; where spot is refused (its limit may be
                        // the very reason the job fails), an on-demand one, unless on-demand is turned off in the order.
                        let on_demand = !self.config.routing.pool(AWS_ON_DEMAND).is_some_and(|p| p.off);
                        let (mut started, mut regions): (Result<()>, _) = (Err("no AWS region".into()), self.aws_regions(&a).into_iter());
                        loop {
                            let Some(region) = regions.next() else { break };
                            let (image, image_gb, _) = match self.image(a.account(), &region, &Spec::default(), &creds, self.clock.now_ms()).await { Ok(i) => i, Err(e) => { started = Err(e); continue } };
                            let network = match self.network(&a, &region, &creds, self.clock.now_ms()).await { Ok(n) => n, Err(e) => { started = Err(e); continue } };
                            let start = async |spot: bool| aws::run_instance(self.http, &creds, &aws::Launch { region: &region, network: network.as_ref(), image: &image, types: &types, user_data: &user_data, disk_gb: image_gb.max(30), disk_mibs: DISK_MIBS_INCLUDED, disk_iops: DISK_IOPS_INCLUDED, clock: None, skip: &[], tags: &tags, spot, os: "linux",
                                avoid: &[], timer: Some(self.timer), jitter_ms: (job.job_id % 8) * 120, fleet: false, store_disk: None }, self.clock.now_ms(), &mut aws::Told::default()).await.map(|_| ());
                            started = start(true).await;
                            if started.is_err() && on_demand { started = start(false).await }
                            if started.is_ok() { break }
                        }
                        started
                    }
                }
            }.await;
            if started.is_ok() {
                job.failed_fast = true;
                job.fail_pending = None;
                job.failing = Some(runner_id);
                let _ = self.keep(&job_key(job), &*job).await;
                // (Cancelled while that runner was made: the event that said so found none to take back. Read again, as
                // a record of a job that ended is not written over.)
                if get_json::<Job>(self.store, &job_key(job)).await.ok().flatten().is_some_and(|kept| kept.conclusion.is_some()) { self.fail_taken_back(job).await }
                return;
            }
        }
        // Nowhere would start it: its registration withdrawn, and tried again from the sweep.
        let _ = github::delete_runner(self.http, &app.api(), &token, &owner, &job.repo, runner_id).await;
        let _ = self.store.delete(&format!("runner:{name}")).await;
        self.fail_later(job, why).await
    }

    /// A job cancelled before the runner that fails it took it: that runner is taken back from GitHub, which gives it
    /// any job waiting for its label, so the job of the push that replaced this one. (GitHub refuses while it runs one.)
    async fn fail_taken_back(&self, j: &mut Job) {
        let Some((id, name)) = self.failing_of(j) else { return };
        self.withdraw_runner(&Job { runner_id: Some(id), runner: Some(name), ..j.clone() }).await;
    }

    /// The runner that fails a job, taken off its record: its id at GitHub and its name.
    fn failing_of(&self, j: &mut Job) -> Option<(u64, String)> {
        let name = j.failing_name.take().unwrap_or_else(|| format!("{}-{}{FAILING}", runner_prefix(self.config.name(), &self.config.plane_id), j.job_id));
        j.failing.take().map(|id| (id, name))
    }

    /// A failing runner that could not be started now: the sweep tries again, each minute for half an hour, while
    /// GitHub still has the job queued.
    async fn fail_later(&self, job: &mut Job, why: &str) {
        job.fail_pending = Some(why.to_string());
        let _ = self.keep(&job_key(job), &*job).await;
        let _ = self.timer.wake_in(60_000).await;
    }

    /// A failing runner ended a job. Its own: nothing more to do. Another with the same label (GitHub gives a runner
    /// any job with its label): that one failed for the first one's reason, said on it. Its machine, if one is coming,
    /// takes the first job, still queued (see `started`); if none is, the first job gets a failing runner again.
    async fn failed_by_runner(&self, runner: &str, job_id: u64) -> Result<()> {
        let first = self.by_runner(Some(runner)).await?;
        self.store.delete(&format!("runner:{runner}")).await?;
        if first.as_ref().is_some_and(|f| f.job_id == job_id) { return Ok(()) }
        let Some(mut taken) = get_json::<Job>(self.store, &format!("job:{job_id}")).await? else { return Ok(()) };
        // One that was failing here too: its own failing runner is the first's from now, by its name. The first over
        // already, or running after all, or known no more (cancelled while its runner was busy with this one, which
        // GitHub does not take back then): that runner is for nobody, and is taken back, or it would fail the next job
        // with the label, whatever was changed so that it can run.
        if let Some((id, name)) = self.failing_of(&mut taken) {
            self.keep(&format!("job:{job_id}"), &taken).await?;
            let Some(mut first) = first.filter(|f| f.failed_fast && f.conclusion.is_none() && !f.began) else {
                self.withdraw_runner(&Job { runner_id: Some(id), runner: Some(name), ..taken }).await;
                return Ok(())
            };
            (first.failing, first.failing_name) = (Some(id), Some(name.clone()));
            self.store.put_until(&format!("runner:{name}"), first.job_id.to_string(), self.clock.now_ms() + RUNNER_KEPT_MS).await?;
            return self.keep(&job_key(&first), &first).await.map(|_| ())
        }
        let Some(mut first) = first else { return Ok(()) };
        // One whose own failing runner is still to come (it takes the first), or one whose machine is busy with
        // another job (its record is that machine's).
        if !(active(&taken) || taken.state == "waiting") || taken.seen_in_progress { return Ok(()) }
        let why = first.error.clone().unwrap_or_default();
        taken.error = Some(format!("failed by the runner started to fail {} ({why})", if first.name.is_empty() { "another job" } else { first.name.as_str() }).chars().take(300).collect());
        taken.failed_fast = true;
        taken.for_job = Some(first.job_id);
        if taken.state == "waiting" {
            taken.for_job = None;
            taken.state = "failed".into();
            taken.ended_ms = Some(self.clock.now_ms());
            (first.failed_fast, first.failing) = (false, None);
            first.fail_pending = Some(why);
            self.keep(&job_key(&first), &first).await?;
        }
        self.keep(&format!("job:{job_id}"), &taken).await?;
        self.timer.wake_in(60_000).await
    }

    /// The job keeping an artifact of a run from a computer: its id, and its name in the run (the same when it is
    /// started again).
    async fn artifact_keeper(&self, access: &cache::Access) -> Result<Option<(String, String)>> {
        let Some(id) = &access.job else { return Ok(None) };
        Ok(get_json::<Job>(self.store, &format!("job:{id}")).await?.map(|j| (id.clone(), j.name)))
    }

    /// The job a machine with the cache's link was started for (its record, else by its runner while that is kept).
    pub(crate) async fn job_of_machine(&self, machine: &cache::Machine) -> Result<Option<Job>> {
        if machine.job.starts_with("job:") { if let Some(j) = get_json::<Job>(self.store, &machine.job).await? { return Ok(Some(j)) } }
        self.by_runner(Some(machine.runner.as_str()).filter(|r| !r.is_empty())).await
    }

    /// A job's record written again, under its key.
    pub(crate) async fn keep_job(&self, job: &Job) -> Result<()> { self.keep(&job_key(job), job).await }

    async fn by_runner(&self, runner: Option<&str>) -> Result<Option<Job>> {
        let Some(name) = runner else { return Ok(None) };
        let Some(job_id) = get_json::<u64>(self.store, &format!("runner:{name}")).await? else { return Ok(None) };
        get_json::<Job>(self.store, &format!("job:{job_id}")).await
    }

    /// A job began on a runner. GitHub gives a waiting job to any idle runner with its label, so a runner may begin a
    /// job other than the one it was started for. When that other job has no machine of its own coming any more (its
    /// machine failed or was swept), this runner becomes its machine, and the job it was started for gets a new one;
    /// otherwise the two simply swap (the other job's machine takes this one's job).
    async fn started(&self, plane_url: &str, job_id: u64, runner: Option<&str>) -> Result<()> {
        // A failing runner (see `fail_fast`) is no machine of a job's: what it took is settled when it ends.
        if runner.is_some_and(failing_runner) { return Ok(()) }
        if let (Some(mut j), Some(name)) = (self.by_runner(runner).await?, runner) {
            // (Told already that this runner began it: as told once.)
            if j.job_id != job_id && j.ran != Some(job_id) {
                if let Some(mut other) = get_json::<Job>(self.store, &format!("job:{job_id}")).await? {
                    if !["launching", "launched", "running"].contains(&other.state.as_str()) {
                        let now = self.clock.now_ms();
                        // What that job's record holds of a machine that has ended (it ran another job's work and
                        // was ended with it, while this job still waited): kept below, not written over.
                        let ended = (other.machine_id.is_some() && other.ended_ms.is_some()).then(|| other.clone());
                        other.runner = j.runner.clone();
                        other.runner_id = j.runner_id;
                        other.carrier_run_id = j.carrier_run_id.take();
                        other.machine_id = j.machine_id.clone();
                        other.machine_type = j.machine_type.clone();
                        other.cloud = j.cloud.clone();
                        other.region = j.region.clone();
                        other.cpu = j.cpu;
                        // (On a computer: that one's name, and no longer that none had room.)
                        other.computer = j.computer.take();
                        if other.computer.is_some() && !other.past_computers() { other.computer_note = None }
                        other.usd_per_hour = j.usd_per_hour;
                        // The machine as it is: where it is, what it costs and since when, and what it says if AWS
                        // takes it back.
                        (other.zone, other.disk_gb, other.waiting_usd_per_hour, other.launched_ms) = (j.zone.take(), j.disk_gb.take(), j.waiting_usd_per_hour.take(), j.launched_ms);
                        (other.on_demand, other.notice, other.interrupted, other.private, other.for_job) = (j.on_demand, j.notice.take(), j.interrupted, j.private, None);
                        // (It runs itself there: whatever its own machine ran before is not what this one runs, and it
                        // is listed by its own record.)
                        (other.ran, other.ran_by) = (None, None);
                        other.spot_refused = j.spot_refused.take();
                        // (Its machine's own link goes with it: what it sends of its log as it goes is this job's now.)
                        other.hello = j.hello.take();
                        // (And what its runner asks with whether the job may use its queue: without it here, a job GitHub
                        // gave this runner was refused before its first step.)
                        other.check = j.check.take();
                        (other.cost_usd, other.cost_from, other.sent_gb, other.sent_own_gb, other.fail_pending, other.failed_fast) = (None, None, None, None, None, false);
                        other.state = "running".into();
                        (other.seen_in_progress, other.began) = (true, true);
                        other.error = None;
                        other.started_ms = Some(now);
                        other.ended_ms = None;
                        // (One that was to fail it at GitHub, as nothing could run it before, is for nobody now.)
                        self.fail_taken_back(&mut other).await;
                        self.keep(&format!("job:{}", other.job_id), &other).await?;
                        self.store.put_until(&format!("runner:{name}"), other.job_id.to_string(), self.clock.now_ms() + RUNNER_KEPT_MS).await?;
                        // The job this runner was for: a machine of its own, again.
                        let key = job_key(&j);
                        (j.runner, j.runner_id, j.machine_id, j.machine_type) = (None, None, None, None);
                        j.interrupted = false;
                        j.cloud = String::new();
                        // A job that is over (cancelled before a runner took it, or failed by another's failing
                        // runner) needs no machine again. Nor does one whose own job began on another job's runner
                        // (`for_job`: its machine was for that other job) once that other job has got this machine.
                        // Nor one whose job began already, on yet another runner, or ended (an event late or told
                        // again, or a sweep that saw it first): a machine for it would wait for nothing.
                        let target_began = match j.for_job {
                            None => j.began,
                            Some(t) => t != job_id && get_json::<Job>(self.store, &format!("job:{t}")).await?.is_some_and(|t| t.began),
                        };
                        if j.state == "orphan" || j.failed_fast || j.over || j.for_job == Some(job_id) || target_began {
                            j.state = if j.state == "orphan" { "cancelled" } else if j.failed_fast { "failed" } else { "done" }.into();
                            j.for_job = None;
                            j.ended_ms.get_or_insert(now);
                            // The machine that ended with another job's work stays in the books, here.
                            if let Some(e) = ended.filter(|_| j.state == "done") {
                                (j.cloud, j.machine_id, j.machine_type, j.region, j.zone, j.disk_gb, j.cpu) = (e.cloud, e.machine_id, e.machine_type, e.region, e.zone, e.disk_gb, e.cpu);
                                (j.usd_per_hour, j.waiting_usd_per_hour, j.launched_ms, j.started_ms, j.ended_ms) = (e.usd_per_hour, e.waiting_usd_per_hour, e.launched_ms, e.started_ms, e.ended_ms);
                                (j.cost_usd, j.cost_from, j.sent_gb, j.sent_own_gb, j.on_demand, j.private, j.seen_in_progress) = (e.cost_usd, e.cost_from, e.sent_gb, e.sent_own_gb, e.on_demand, e.private, true);
                                // (And the job it ran, listed by this record now: this very job, as itself.)
                                if e.ran == Some(j.job_id) { (j.ran, j.ran_by) = (None, None) } else { j.ran = e.ran }
                                let that = match j.ran { Some(ran) => get_json::<Job>(self.store, &format!("job:{ran}")).await?, None => None };
                                if let Some(mut that) = that { that.ran_by = Some(j.job_id); self.keep(&job_key(&that), &that).await? }
                            }
                            return self.keep(&key, &j).await;
                        }
                        // (Kept for another job, `for_job`, it stays so: the new machine is for that job. Nothing of
                        // the machine it had stays: not that it began a job, nor which.)
                        (j.seen_in_progress, j.ran, j.started_ms) = (false, None, None);
                        j.state = "launching".into();
                        j.error = None;
                        j.launched_ms = Some(now);
                        j.runner_suffix = format!("-b{}", now % 100_000);
                        self.keep(&key, &j).await?;
                        return self.start(plane_url, &mut j).await;
                    }
                }
            }
        }
        if let Some(mut j) = self.by_runner(runner).await? {
            // It began another job than its own, whose machine is still coming: that machine is for this runner's
            // job now (or for whichever job this machine was for).
            if j.job_id != job_id {
                if let Some(mut other) = get_json::<Job>(self.store, &format!("job:{job_id}")).await? {
                    // (Active: one that is not took this runner's machine above.)
                    let coming = !other.seen_in_progress;
                    // The sweep may already have recorded this handoff. The runner has since
                    // cleared its own for_job, so a delayed webhook must preserve the first target.
                    if coming { other.for_job.get_or_insert(j.for_job.unwrap_or(j.job_id)); }
                    if coming && j.idle_since.is_some() { self.timer.wake_in(IDLE_KEPT_MS).await? }
                    // (Noted once: which runner's machine ran it comes with its beginning, never before.)
                    if coming || other.ran_by.is_none() {
                        other.began = true;
                        other.ran_by.get_or_insert(j.job_id);
                        self.keep(&format!("job:{job_id}"), &other).await?;
                    }
                }
                j.ran = Some(job_id);
            } else {
                j.began = true;
                j.ran = None;
            }
            j.for_job = None;
            j.seen_in_progress = true;
            // (Whatever it waited for is over.)
            if j.error.as_deref().is_some_and(|e| e.starts_with("waiting")) { j.error = None }
            // A machine left idle by a cancelled job (an orphan) that took a job before the sweep came is busy too.
            if j.state == "launched" || j.state == "orphan" { j.state = "running".into(); }
            j.started_ms.get_or_insert(self.clock.now_ms());
            self.keep(&format!("job:{}", j.job_id), &j).await?;
        } else if let Some(mut own) = get_json::<Job>(self.store, &format!("job:{job_id}")).await?.filter(|o| !o.began) {
            // It began on a runner that is none of this control plane's.
            own.began = true;
            self.keep(&format!("job:{job_id}"), &own).await?;
        }
        Ok(())
    }

    /// The machine of a GitHub job cancelled before any runner took it, kept a moment for the next one (see
    /// `IDLE_KEPT_MS`), then ended by the sweep. (Of GitHub's jobs alone: a run from a computer's, and GitLab's, end
    /// otherwise, and their machines take no other job.)
    async fn keep_idle(&self, j: &mut Job) -> Result<()> {
        (j.state, j.idle_since) = ("orphan".into(), Some(self.clock.now_ms()));
        self.timer.wake_in(IDLE_KEPT_MS).await
    }

    /// A machine nobody waits for any more (its job was cancelled before any runner took it), ended at once: its
    /// runner is taken back from GitHub first, which GitHub refuses while the runner is running a job (it may have
    /// been given another one a moment ago, the event still on its way). Only then is the machine stopped. Whether it was.
    async fn take_back(&self, plane_url: &str, j: &mut Job) -> bool {
        let (Some(app), Some(runner_id)) = (self.app_of(j), j.runner_id) else { return false };
        if !j.provider.is_empty() { return false }
        let Ok(token) = self.installation_token(app, j.installation_id).await else { return false };
        if github::delete_runner(self.http, &app.api(), &token, &Self::owner_of(app), &j.repo, runner_id).await.is_err() { return false }
        if let Some(name) = &j.runner { let _ = self.store.delete(&format!("runner:{name}")).await; }
        self.stop_machine(plane_url, j).await;
        (j.state, j.runner_id) = ("cancelled".into(), None);
        j.ended_ms.get_or_insert(self.clock.now_ms());
        self.settle(plane_url, j).await;
        true
    }

    /// A part of the working tree a run from a computer is started with (a gzipped tar, cut in parts of a few MB),
    /// for its checkout to fetch (`for_runner`). With `link`: a link to put it in the control plane's bucket, where
    /// there is one (`rtree-s3:<tree>:<part>` says where), so a tree of many MB never goes through the store (a
    /// DynamoDB table writes only so much a second); else (`url` null), or without `link`, it is kept in pieces the
    /// store takes (`rtree:<tree>:<part>:<piece>`).
    async fn tree_part(&self, url: &url::Url, req: &Request, plane_url: &str) -> Result<Response> {
        let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
        let id = q.get("id").filter(|i| (16..=64).contains(&i.len()) && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        let (Some(id), Some(part)) = (id, q.get("part").and_then(|p| p.parse::<u32>().ok()).filter(|p| *p < 1000)) else { return Ok(Response::text(400, "say which tree (id) and which part")) };
        // The computer has sent all of a tree it said would come after its run was started (`later`).
        if q.contains_key("sent") {
            self.store.delete(&format!("rtree-later:{id}")).await?;
            return Ok(Response::json(&serde_json::json!({ "sent": true })))
        }
        if q.contains_key("link") {
            let now = self.clock.now_ms();
            let Some((region, creds)) = self.tree_bucket(plane_url, now).await? else { return Ok(Response::json(&serde_json::json!({ "url": null }))) };
            // A tree sent while its run's machine starts (`later`): its machine waits for it until the computer says it
            // is all there (a quarter of an hour at most).
            let later = q.contains_key("later");
            if later { self.store.put_until(&format!("rtree-later:{id}"), now.to_string(), now + 900_000).await? }
            let bucket = cache::bucket(&self.config.plane_id, &region);
            let named = |n: &String| (8..=80).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric());
            let _ = self.store.put_if_absent(&format!("rtree-at:{id}"), now.to_string()).await;
            // What changed since the computer's last run (`layer`, kept under its name for the next run's), on what
            // that run had: a base and the layers since (`base`, in order, each kept before). Its machine lays each
            // down on the one before.
            if let (Some(layer), Some(chain)) = (q.get("layer").filter(|n| named(n)), q.get("base")) {
                let chain: Vec<&str> = chain.split(',').collect();
                // (Never empty: a split gives one name at least, and an empty one is none.)
                if chain.len() > 16 || !chain.iter().all(|n| named(&n.to_string())) { return Ok(Response::text(400, "say which base and layers")) }
                let mut each = chain.iter().enumerate();
                loop {
                    let Some((i, name)) = each.next() else { break };
                    let kept = format!("bases/{name}.tar.gz");
                    let there = aws::s3(self.http, "HEAD", &aws::s3_url(&bucket, &region, &kept), &region, &creds, vec![], &[], now).await.is_ok_and(|r| r.status == 200);
                    if !there { return Ok(Response::json(&serde_json::json!({ "url": null, "base": false }))) }
                    self.store.put(&format!("rtree-s3:{id}:{i:05}"), format!("{region}|{kept}")).await?;
                }
                let n = chain.len();
                let object = format!("bases/{layer}.tar.gz");
                self.store.put(&format!("rtree-s3:{id}:{n:05}"), format!("{region}|{object}")).await?;
                return Ok(Response::json(&serde_json::json!({ "url": aws::presign("PUT", &aws::s3_url(&bucket, &region, &object), &creds, &region, cache::LINK_SECONDS, now)?, "base": true, "parts": n + 1, "later": later })))
            }
            // A tree the computer keeps as a base for later runs' (`keep`): in the bucket under its name, kept there
            // as long as the bucket keeps anything; or only what changed since one kept before (`base`), on top of it.
            let object = match (q.get("keep").filter(|n| named(n)), q.get("base").filter(|n| named(n))) {
                (Some(name), _) => format!("bases/{name}.tar.gz"),
                (None, Some(name)) => {
                    let base = format!("bases/{name}.tar.gz");
                    let there = aws::s3(self.http, "HEAD", &aws::s3_url(&bucket, &region, &base), &region, &creds, vec![], &[], now).await.is_ok_and(|r| r.status == 200);
                    if !there { return Ok(Response::json(&serde_json::json!({ "url": null, "base": false }))) }
                    self.store.put(&format!("rtree-s3:{id}:00000"), format!("{region}|{base}")).await?;
                    let changed = tree_object(id, 1);
                    self.store.put(&format!("rtree-s3:{id}:00001"), format!("{region}|{changed}")).await?;
                    return Ok(Response::json(&serde_json::json!({ "url": aws::presign("PUT", &aws::s3_url(&bucket, &region, &changed), &creds, &region, cache::LINK_SECONDS, now)?, "base": true, "parts": 2, "later": later })))
                }
                _ => tree_object(id, part),
            };
            // (The bucket answered, and the object's name is one SuperCI made: a link it can always sign.)
            let link = aws::presign("PUT", &aws::s3_url(&bucket, &region, &object), &creds, &region, cache::LINK_SECONDS, now).expect("a link to an object of SuperCI's");
            self.store.put(&format!("rtree-s3:{id}:{part:05}"), format!("{region}|{object}")).await?;
            return Ok(Response::json(&serde_json::json!({ "url": link, "later": later })))
        }
        if req.body.len() > 5_000_000 { return Ok(Response::text(413, "a part is 5 MB at most")) }
        for (i, piece) in req.body.chunks(300_000).enumerate() { self.store.put(&format!("rtree:{id}:{part:05}:{i:03}"), crate::crypto::b64(piece)).await? }
        let _ = self.store.put_if_absent(&format!("rtree-at:{id}"), self.clock.now_ms().to_string()).await;
        Ok(Response::json(&serde_json::json!({ "stored": req.body.len() })))
    }

    /// The bucket a working tree goes to: the first of the AWS regions whose bucket is ready, with the sign-in to it.
    async fn tree_bucket(&self, plane_url: &str, now: u64) -> Result<Option<(String, Credentials)>> {
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(None) };
        let creds = self.aws_creds(plane_url, &a).await?;
        let mut regions = self.aws_regions(&a).into_iter();
        loop {
            let Some(region) = regions.next() else { return Ok(None) };
            if self.cache_ready(&region, "x86_64", &creds, now).await { return Ok(Some((region, creds))) }
        }
    }

    /// A run's working tree, gone: its pieces in the store, and its parts in the bucket.
    async fn forget_tree(&self, plane_url: &str, tree: &str) -> Result<()> {
        for (k, _) in self.store.list(&format!("rtree:{tree}:")).await? { self.store.delete(&k).await? }
        let in_bucket = self.store.list(&format!("rtree-s3:{tree}:")).await?;
        if !in_bucket.is_empty() {
            let now = self.clock.now_ms();
            let creds = match self.aws_connection().await?.filter(|a| a.connected) { Some(a) => Some(self.aws_creds(plane_url, &a).await?), None => None };
            let mut in_bucket = in_bucket.into_iter();
            loop {
                let Some((k, kept)) = in_bucket.next() else { break };
                let (region, object) = tree_place(kept.trim_matches('"'), tree, k.rsplit(':').next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0));
                // (A base stays for later runs' trees; the bucket removes it in time.)
                if let (Some(creds), true) = (&creds, object.starts_with("runs/")) { let _ = aws::s3(self.http, "DELETE", &aws::s3_url(&cache::bucket(&self.config.plane_id, &region), &region, &object), &region, creds, vec![], &[], now).await; }
                self.store.delete(&k).await?;
            }
        }
        self.store.delete(&format!("rtree-at:{tree}")).await?;
        self.store.delete(&format!("rtree-later:{tree}")).await?;
        Ok(())
    }

    /// A log a run's job sent (`n`, the runner's number for it), whole: its pieces in order, from the store or the
    /// bucket.
    async fn log_text(&self, token: &str, n: u64) -> Result<Vec<u8>> {
        let (mut out, mut creds) = (vec![], None);
        for (k, v) in self.store.list(&format!("rlog:{token}:{n:04}:")).await? {
            let seq = k.rsplit(':').next().unwrap_or("0000");
            if let Some(b) = self.piece(&v, &format!("runs/{token}/log-{n:04}-{seq}"), &mut creds).await? { out.extend(b) }
        }
        Ok(out)
    }

    /// A piece of a log as it is kept: in the store (base64), or in the bucket (`s3:<region>`, then its size, for a
    /// page), under `object`, read with the role's sign-in (asked for once, kept in `creds`). None when the bucket
    /// does not give it, or no AWS account is connected to read it with.
    async fn piece(&self, kept: &str, object: &str, creds: &mut Option<Option<Credentials>>) -> Result<Option<Vec<u8>>> {
        use base64::Engine;
        let kept = kept.trim_matches('"');
        let Some(r) = kept.strip_prefix("s3:") else { return base64::engine::general_purpose::STANDARD.decode(kept).map(Some).map_err(|e| e.to_string()) };
        let region = r.split(':').next().unwrap_or_default();
        if creds.is_none() {
            let plane_url = get_json::<String>(self.store, "plane_url").await?.unwrap_or_default();
            *creds = Some(match self.aws_connection().await?.filter(|a| a.connected) { Some(a) => Some(self.aws_creds(&plane_url, &a).await?), None => None });
        }
        let Some(Some(c)) = creds else { return Ok(None) };
        let got = aws::s3(self.http, "GET", &aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, object), region, c, vec![], &[], self.clock.now_ms()).await?;
        Ok((done(got.status)).then_some(got.body))
    }

    /// A post of a job's lines from its runner (see `runner_service::feed`), kept under when it came (to the
    /// millisecond, then a count): its step and where in that step's log it begins. Only for a runner's link known
    /// to be a job's (asked of the store once per runtime, then remembered).
    async fn lines_in(&self, token: &str, sub: &str, req: &Request) -> Result<Response> {
        let now = self.clock.now_ms();
        let known = self.cache.runner_links.borrow().get(token).is_some_and(|until| before(now, *until));
        if !known {
            if self.store.get(&format!("rjob:{token}")).await?.is_none() { return Ok(nothing_here()) }
            self.cache.runner_links.borrow_mut().insert(token.to_string(), now + 3_600_000);
        }
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let lines: Vec<String> = body["value"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(str::to_string)).collect();
        if !lines.is_empty() {
            let seq = self.cache.lines_seq.get().wrapping_add(1) % 1000;
            self.cache.lines_seq.set(seq);
            let step = body["stepId"].as_str().map(str::to_string).or_else(|| sub.split('?').next().unwrap_or(sub).trim_end_matches('/').rsplit('/').next().map(str::to_string));
            self.store.put_until(&format!("rline:{token}:{now:013}{seq:03}"), serde_json::json!({ "step": step, "start": body["startLine"], "lines": lines }).to_string(), now + crate::runner_service::KEPT_MS).await?;
        }
        Ok(Response::new(200, "application/json", ""))
    }

    /// A piece of what a GitHub job's runner wrote as it went (`file`, a page of its log; `at`, where in it): in the
    /// bucket where there is one (the store keeps where), else in the store. Gone after two days.
    async fn keep_live(&self, id: &str, file: &str, at: u64, body: &[u8], plane_url: &str, now: u64) -> Result<()> {
        let (mark, until) = (format!("glive:{id}:{file}:{at:013}"), now + 2 * 86_400_000);
        if let Some((region, creds)) = self.tree_bucket(plane_url, now).await? {
            let object = format!("live/{id}/{file}-{at:013}");
            let put = aws::s3(self.http, "PUT", &aws::s3_url(&cache::bucket(&self.config.plane_id, &region), &region, &object), &region, &creds, body.to_vec(), &[], now).await?;
            if done(put.status) { return self.store.put_until(&mark, format!("s3:{region}:{}", body.len()), until).await }
        }
        // (Something is always sent: see `/hello`.)
        let mut pieces = body.chunks(crate::runner_service::LOG_PIECE).enumerate();
        loop {
            let Some((i, piece)) = pieces.next() else { return Ok(()) };
            self.store.put_until(&format!("{mark}:{i:03}"), crate::crypto::b64(piece), until).await?;
        }
    }

    /// Notes that someone reads a running job's log (`watch:<job>`, until when), for its machine to send it sooner. Read
    /// again meanwhile, it is written again once half its time is over. Not noted, the log is read all the same.
    async fn watch(&self, id: &str) {
        let (key, now) = (format!("watch:{id}"), self.clock.now_ms());
        if get_json::<u64>(self.store, &key).await.ok().flatten().is_some_and(|until| until > now + WATCHED_MS / 2) { return }
        let _ = self.store.put_until(&key, crate::io::json(&(now + WATCHED_MS)), now + WATCHED_MS).await;
    }

    /// Whether someone reads a job's log as it runs: said by its last reading (`watch`), and always of a run from a
    /// computer, whose lines are printed there as they come.
    async fn is_watched(&self, j: &Job, id: &str, now: u64) -> bool {
        j.provider == "local" || get_json::<u64>(self.store, &format!("watch:{id}")).await.ok().flatten().is_some_and(|until| until > now)
    }

    /// What a job's runner has written so far of one step (its pages: `<timeline>_<step>_<n>.log`), as the step's log
    /// will be: none, when its machine sent none.
    async fn step_pages(&self, id: &str, step: &str) -> Result<Option<String>> {
        if step.is_empty() || !step.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') { return Ok(None) }
        let marks: Vec<(String, String)> = self.store.list(&format!("glive:{id}:")).await?.into_iter().filter(|(k, _)| k.contains(&format!("_{step}_"))).collect();
        if marks.is_empty() { return Ok(None) }
        let (mut creds, mut out, mut marks) = (None, vec![], marks.into_iter());
        loop {
            let Some((k, v)) = marks.next() else { break };
            if let Some(b) = self.piece(&v, &live_object(id, &k), &mut creds).await? { out.extend(b) }
        }
        // (Only whole lines: the last may still be being written.)
        let text = String::from_utf8_lossy(&out).into_owned();
        Ok(Some(match text.rfind('\n') { Some(i) => text[..=i].to_string(), None => String::new() }))
    }

    /// What a GitHub job's runner wrote as it went, its last `want` bytes or so: each page in order (by the time its
    /// first line was written), its pieces one after another.
    async fn live_log(&self, id: &str, want: usize) -> Result<Vec<u8>> {
        let marks = self.store.list(&format!("glive:{id}:")).await?;
        let size = |v: &str| v.trim_matches('"').strip_prefix("s3:").and_then(|r| r.rsplit(':').next()).and_then(|n| n.parse::<usize>().ok()).unwrap_or(v.len() * 3 / 4);
        // From the end of each page, as much as is wanted (the pages' keys go by their names, not their times: the
        // last ones by key may be an old step's, the newest page's end before them).
        let file_of = |k: &str| k.strip_prefix(&format!("glive:{id}:")).unwrap_or_default().split(':').next().unwrap_or_default().to_string();
        let mut chosen = vec![false; marks.len()];
        let mut totals: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (i, (k, v)) in marks.iter().enumerate().rev() {
            let t = totals.entry(file_of(k)).or_insert(0);
            if *t < want { *t += size(v); chosen[i] = true }
        }
        let mut creds = None;
        let mut pages: Vec<(String, Vec<u8>)> = vec![];
        for (k, v) in marks.iter().zip(&chosen).filter(|(_, c)| **c).map(|(m, _)| m) {
            let file = file_of(k);
            let Some(bytes) = self.piece(v, &live_object(id, k), &mut creds).await? else { continue };
            match pages.iter_mut().find(|(f, _)| *f == file) { Some((_, b)) => b.extend(bytes), None => pages.push((file, bytes)) }
        }
        // Every line in the order it was written (each begins with its time), once: the runner writes a step's lines to
        // the step's pages and again, a moment later, to the job's. A line also in a smaller page within two seconds
        // is that one's (the job's page is the largest); a line said twice in one page stays twice.
        // (A message of several lines has its time on its first only: they stay together.)
        let timed = |l: &str| { let b = l.trim_start_matches('\u{feff}').as_bytes(); b.len() > 28 && b[4] == b'-' && b[10] == b'T' && b[..4].iter().all(u8::is_ascii_digit) };
        let secs = |e: &str| e.trim_start_matches('\u{feff}').get(..19).map(|t| t.to_string());
        let text_of = |e: &str| e.trim_start_matches('\u{feff}').get(29..).unwrap_or_default().to_string();
        let mut files: Vec<Vec<String>> = pages.iter().map(|(_, b)| {
            let mut entries: Vec<String> = vec![];
            // (A page's last line, while it is still being written, waits until it is whole.)
            let text = String::from_utf8_lossy(b);
            let whole = if text.ends_with('\n') { &text[..] } else { text.rsplit_once('\n').map(|(w, _)| w).unwrap_or("") };
            for l in whole.lines().filter(|l| !l.is_empty()) {
                match entries.last_mut() { Some(e) if !timed(l) => { e.push('\n'); e.push_str(l) } _ => entries.push(l.to_string()) }
            }
            entries
        }).collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.len()));
        let near = |a: &Option<String>, b: &Option<String>| match (a.as_deref().and_then(|t| aws::parse_iso_ms(&format!("{t}Z"))), b.as_deref().and_then(|t| aws::parse_iso_ms(&format!("{t}Z")))) { (Some(x), Some(y)) => x.abs_diff(y) <= 2_000, _ => false };
        let mut entries: Vec<String> = vec![];
        for (i, f) in files.iter().enumerate() {
            let smaller: std::collections::HashMap<String, Vec<Option<String>>> = files[i + 1..].iter().flatten().fold(std::collections::HashMap::new(), |mut m, e| { m.entry(text_of(e)).or_insert_with(Vec::new).push(secs(e)); m });
            entries.extend(f.iter().filter(|e| !smaller.get(&text_of(e)).is_some_and(|at| at.iter().any(|t| near(t, &secs(e))))).cloned());
        }
        entries.sort_by(|a, b| a.trim_start_matches('\u{feff}').get(..28).cmp(&b.trim_start_matches('\u{feff}').get(..28)));
        Ok(entries.into_iter().flat_map(|l| format!("{l}\n").into_bytes()).collect())
    }

    /// Links to the pieces of a run's job's whole log, step after step: none when any is kept in the store.
    async fn log_links(&self, token: &str) -> Result<Option<Vec<String>>> {
        let handed = get_json::<crate::runner_service::HandedJob>(self.store, &format!("rjob:{token}")).await?.unwrap_or_default();
        // (A step that ran without a whole log of its own: none, so that the log is given whole with what its machine
        // sent of that step; links would leave it out.)
        if handed.steps.iter().any(|s| s["type"] != "Job" && s["log"].as_u64().is_none() && !["skipped", "cancelled"].contains(&s["result"].as_str().unwrap_or_default()) && s["state"] != "pending") { return Ok(None) }
        let mut steps: Vec<&serde_json::Value> = handed.steps.iter().filter(|s| s["type"] != "Job" && s["log"].as_u64().is_some()).collect();
        steps.sort_by_key(|s| s["order"].as_u64().unwrap_or(0));
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(None) };
        let plane_url = get_json::<String>(self.store, "plane_url").await?.unwrap_or_default();
        let (creds, now) = (self.aws_creds(&plane_url, &a).await?, self.clock.now_ms());
        let mut urls = vec![];
        for s in steps {
            let n = s["log"].as_u64().unwrap_or(0);
            for (k, v) in self.store.list(&format!("rlog:{token}:{n:04}:")).await? {
                let Some(region) = v.trim_matches('"').strip_prefix("s3:") else { return Ok(None) };
                let seq = k.rsplit(':').next().unwrap_or("0000");
                urls.push(aws::presign("GET", &aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, &format!("runs/{token}/log-{n:04}-{seq}")), &creds, region, cache::LINK_SECONDS, now)?);
            }
        }
        Ok(Some(urls))
    }

    /// A run's job's steps in order, each with its log: the whole one once the runner sent it, else the lines it sent
    /// of the step as it went.
    async fn local_steps(&self, token: &str) -> Result<Vec<serde_json::Value>> {
        let handed = get_json::<crate::runner_service::HandedJob>(self.store, &format!("rjob:{token}")).await?.unwrap_or_default();
        let mut steps: Vec<&serde_json::Value> = handed.steps.iter().filter(|s| s["type"] != "Job").collect();
        steps.sort_by_key(|s| s["order"].as_u64().unwrap_or(0));
        let posts: Vec<(Option<String>, Vec<String>)> = self.store.list(&format!("rline:{token}:")).await?.into_iter().map(|(_, v)| { let (step, _, lines) = crate::runner_service::feed(&v); (step, lines) }).collect();
        let mut out = vec![];
        let job_id = handed.job_id;
        for s in steps {
            let text = match s["log"].as_u64() {
                Some(n) => String::from_utf8_lossy(&self.log_text(token, n).await?).into_owned(),
                // Still going: what its machine sent of its pages (whole), else the lines the runner sent as it went
                // (it drops some when they come fast).
                None => match self.step_pages(&job_id.to_string(), s["id"].as_str().unwrap_or_default()).await? {
                    Some(text) if !text.is_empty() => text,
                    _ => posts.iter().filter(|(step, _)| step.as_deref() == s["id"].as_str()).flat_map(|(_, l)| l.iter().cloned()).collect::<Vec<_>>().join("\n"),
                },
            };
            out.push(serde_json::json!({ "name": s["name"], "state": s["state"], "result": s["result"], "start": s["start"], "finish": s["finish"], "text": text }));
        }
        Ok(out)
    }

    /// A run's job's log: each step's whole log in order, where the runner sent them; else the lines it sent as it went.
    /// (`steps`: its steps as `local_steps` reads them.)
    async fn local_log(&self, token: &str, steps: &[serde_json::Value]) -> Result<Vec<u8>> {
        // Each step's: its whole log once sent, else what its machine sent of it so far.
        let mut out = vec![];
        for s in steps { out.extend(s["text"].as_str().unwrap_or_default().as_bytes()); if !out.ends_with(b"\n") && !out.is_empty() { out.push(b'\n') } }
        if !out.is_empty() { return Ok(out) }
        let mut lines = vec![];
        for (_, v) in self.store.list(&format!("rline:{token}:")).await? { lines.extend(crate::runner_service::feed(&v).2) }
        Ok(lines.join("\n").into_bytes())
    }

    /// A run from a computer: a workflow file's jobs, run as GitHub would run them, each on a machine as any job of
    /// this control plane's, with the working tree uploaded (`tree_part`) in place of a checkout, and what a run gives
    /// beyond GitHub's (`secrets`, `vars`). Each combination of a matrix is a job of its own; a job starts once the
    /// jobs it needs have ended, and runs if its `if` holds (by default, if they all succeeded), knowing their
    /// results and outputs (see `advance_run`). Each job's runner takes the job from here (see `runner_service`).
    /// With `--job`, that job and the jobs it needs.
    async fn create_run(&self, req: &Request, plane_url: &str, who: &Asker) -> Result<Response> {
        #[derive(Deserialize)]
        struct NewRun { #[serde(default)] carrier_parent: Option<String>, workflow: String, path: String, #[serde(default)] job: Option<String>, repository: String, #[serde(default, rename = "ref")] reference: String,
            #[serde(default)] sha: String, #[serde(default)] actor: String, #[serde(default)] event_name: String, #[serde(default)] secrets: Vec<(String, String)>,
            #[serde(default)] vars: Vec<(String, String)>, #[serde(default)] tree: Option<String>, #[serde(default)] parts: u32, #[serde(default)] layered: bool,
            /// The workflows its jobs call (`uses: ./.github/workflows/x.yml`), by path, as the working tree has them.
            #[serde(default)] called: std::collections::BTreeMap<String, String>,
            /// Its event's payload, as GitHub would send it (`github.event`), and a manual start's inputs, typed
            /// (`inputs`): made by the command from the working tree and what it was given.
            #[serde(default)] event: serde_json::Value, #[serde(default)] inputs: serde_json::Value,
            /// `api`: its jobs on SuperCI's own runners only (none carried to a vendor's).
            #[serde(default)] runners: String }
        let r: NewRun = match serde_json::from_slice(&req.body) { Ok(r) => r, Err(e) => return Ok(Response::text(400, &format!("not a run: {e}"))) };
        // (Kept with the run: a few KB, as GitHub's.)
        if let Some(kb) = event_over(&r.event, &r.inputs) { return Ok(Response::text(400, &format!("its event's payload is {kb} KB; a run takes {} KB at most", RUN_EVENT_BYTES / 1024))) }
        let wf = match crate::workflow::parse(&r.workflow) { Ok(w) => w, Err(e) => return Ok(Response::text(400, &e)) };
        let jobs = wf.get("jobs").map(|j| j.pairs().to_vec()).unwrap_or_default();
        let names: Vec<String> = jobs.iter().filter_map(|(k, _)| k.text().map(str::to_string)).collect();
        if names.is_empty() { return Ok(Response::text(400, &format!("{} has no jobs", r.path))) }
        // Which jobs: all of them, or the one asked for and those it needs (and those they need).
        let mut wanted: Vec<String> = match &r.job {
            Some(j) if names.contains(j) => vec![j.clone()],
            Some(j) => return Ok(Response::text(400, &format!("{} has no job named {j}: {}", r.path, names.join(", ")))),
            None => names.clone(),
        };
        // (Each one wanted, then what it needs, as long as that adds any.)
        let mut i = 0;
        loop {
            let Some(w) = wanted.get(i).cloned() else { break };
            for n in wf.get("jobs").and_then(|j| j.get(&w)).map(crate::workflow::needs).unwrap_or_default() {
                if !names.contains(&n) { return Ok(Response::text(400, &format!("the job {w} needs {n}, which {} does not have", r.path))) }
                if !wanted.contains(&n) { wanted.push(n) }
            }
            i += 1;
        }
        let now = self.clock.now_ms();
        let instances = match run_jobs(&wf, &r.path, names.iter().filter(|n| wanted.contains(n)), &r.called) { Ok(i) => i, Err(e) => return Ok(Response::text(400, &e)) };
        if instances.len() > 64 { return Ok(Response::text(400, &format!("{} jobs: a run from a computer runs 64 at most", instances.len()))) }
        let run_id = local_id();
        // The secrets this CI keeps that the run may have (see `secrets`): those its workflows name, whose scope holds
        // for its repository, branch and workflow file; each job gets its own of them (`start_instance`). Named and
        // neither kept nor given: said, and empty, as on GitHub.
        let texts: Vec<&str> = std::iter::once(r.workflow.as_str()).chain(r.called.values().map(String::as_str)).collect();
        let named = crate::secrets::named(&texts);
        let kept: Vec<crate::secrets::Stored> = self.config.secrets.iter().map(|(_, s)| s.clone()).collect();
        let stored = crate::secrets::for_run(&kept, &r.repository, crate::secrets::branch_of(&r.reference), &r.path, named.as_ref());
        let missing: Vec<String> = named.iter().flatten().filter(|n| !r.secrets.iter().any(|(k, _)| k.eq_ignore_ascii_case(n)) && !stored.iter().any(|s| &s.name == *n)).cloned().collect();
        // Each one's use, noted for whoever looks after the CI: the run, its workflow and branch, and who started it.
        let by = match who.by { By::Device => get_json::<serde_json::Value>(self.store, &format!("dkey:{}", who.id)).await?.and_then(|v| v["device"].as_str().map(str::to_string)), _ => who.starts_as().map(str::to_string) };
        for (setting, s) in &self.config.secrets {
            if !stored.contains(s) { continue }
            let used = serde_json::json!({ "run_id": run_id.to_string(), "at_ms": now, "repository": r.repository, "path": r.path, "ref": r.reference, "by": by, "run_key": who.by == By::Run });
            self.store.put_until(&format!("sused:{setting}"), used.to_string(), now + 400 * 86_400_000).await?;
        }
        // Its jobs' cache: the repository's entries, as GitHub's jobs keep them when GitHub knows it here.
        let (ns, default_branch) = match self.repository_of(&r.repository).await { Some((id, default)) => (format!("gh{id}"), default), None => (cache::local_ns(&r.repository), "main".to_string()) };
        // (Its name, for the cache's list: a repository GitHub does not know here has no other.)
        if ns.starts_with("local-") && !r.repository.is_empty() { let _ = self.store.put_if_absent(&format!("cachename:{ns}"), r.repository.clone()).await; }
        let run = serde_json::json!({ "at_ms": now, "workflow": r.workflow, "path": r.path, "repository": r.repository, "ref": r.reference, "carrier_parent": r.carrier_parent, "sha": r.sha, "actor": r.actor,
            "event_name": r.event_name, "event": if r.event.is_object() { r.event } else { serde_json::json!({}) }, "inputs": if r.inputs.is_object() { r.inputs } else { serde_json::json!({}) }, "secrets": r.secrets, "stored": stored, "vars": r.vars, "tree": r.tree, "parts": r.parts, "layered": r.layered, "by": who.starts_as(), "jobs": instances, "called": r.called,
            "cache": { "ns": ns, "default_branch": default_branch }, "runners": r.runners });
        put_json(self.store, &format!("run:{run_id}"), &run).await?;
        if let Err(e) = self.advance_run(plane_url, run_id).await {
            // Refused only with nothing of it under way: then nothing is left for the upkeep to start later. A job
            // already started (its record written) goes on, and the run with it: the upkeep starts the rest.
            let kept = get_json::<serde_json::Value>(self.store, &format!("run:{run_id}")).await.ok().flatten().unwrap_or_default();
            let mut under_way = false;
            for id in kept["jobs"].as_array().into_iter().flatten().filter_map(|j| j["job_id"].as_str()) {
                under_way |= !matches!(self.store.get(&format!("job:{id}")).await, Ok(None));
            }
            if !under_way {
                let _ = self.store.delete(&format!("run:{run_id}")).await;
                return Ok(Response::text(400, &e))
            }
        }
        // (Read again for the jobs it was given names to; as written, when the store does not answer: the run is under way.)
        let run = get_json::<serde_json::Value>(self.store, &format!("run:{run_id}")).await.ok().flatten().unwrap_or(run);
        // (`not_ours`: jobs whose runs-on reads as some control plane's label with a machine, but none of this one's:
        // they run on the default machine, and whoever started the run is told, with `labels`, what this CI answers to.)
        let not_ours: Vec<serde_json::Value> = wanted.iter().filter_map(|name| {
            let runs_on = wf.get("jobs").and_then(|j| j.get(name)).and_then(|j| j.get("runs-on")).and_then(|r| r.text())?;
            (!runs_on.contains("${{") && crate::spec::looks_like_a_label(runs_on) && self.config.parse(runs_on.trim()).is_none())
                .then(|| serde_json::json!({ "job": name, "runs_on": runs_on.trim() }))
        }).collect();
        // (`cache_own`: its repository is none GitHub knows here, so its cache is apart from what GitHub's jobs saved.)
        Ok(Response::json(&serde_json::json!({ "run_id": run_id.to_string(), "jobs": run["jobs"].as_array().map(|j| j.iter().map(|j| j["name"].clone()).collect::<Vec<_>>()).unwrap_or_default(), "missing_secrets": missing, "cache_own": ns.starts_with("local-"),
            "not_ours": not_ours, "labels": self.config.labels() })))
    }

    /// Moves a run from a computer on: notes how its started jobs ended, then starts each job whose needs have all
    /// ended and whose `if` holds (one that does not is skipped), as long as anything changes. The run's record is
    /// written over exactly what was read of it (`Store::swap`), so that two requests that move it at once (two
    /// jobs ending together) never start a job twice: the jobs are started only once that write has been made.
    async fn advance_run(&self, plane_url: &str, run_id: u64) -> std::result::Result<(), String> {
        let key = format!("run:{run_id}");
        let mut tries = 0;
        loop {
            if tries == 16 { return Err("the run kept changing while it was moved on".into()) }
            tries += 1;
            let Some(was) = self.store.get(&key).await? else { return Ok(()) };
            let mut run: serde_json::Value = serde_json::from_str(&was).map_err(|e| e.to_string())?;
            let wf = crate::workflow::parse(run["workflow"].as_str().unwrap_or_default())?;
            let mut changed = false;
            // How each started job ended: its runner said, or its machine never came (a start that failed).
            let jobs = run["jobs"].as_array().cloned().unwrap_or_default();
            let mut jobs = jobs;
            for j in jobs.iter_mut().filter(|j| j["state"] == "started") {
                let (Some(id), Some(token)) = (j["job_id"].as_str().and_then(|i| i.parse::<u64>().ok()), j["token"].as_str()) else { continue };
                let handed = get_json::<crate::runner_service::HandedJob>(self.store, &format!("rjob:{token}")).await?;
                let record = get_json::<Job>(self.store, &format!("job:{id}")).await?;
                let said = handed.as_ref().and_then(|h| h.result.clone());
                let mut over = record.as_ref().is_some_and(|r| r.ended_ms.is_some() || ["failed", "swept", "cancelled", "orphan"].contains(&r.state.as_str()));
                // Past its `timeout-minutes`: its machine ended, and it fails, saying so (as GitHub ends it).
                if let (None, false, Some(limit), Some(mut rec)) = (&said, over, j["timeout_ms"].as_u64(), record.clone()) {
                    let now = self.clock.now_ms();
                    if rec.started_ms.or(rec.launched_ms).is_some_and(|at| now.saturating_sub(at) > limit) {
                        self.stop_machine(plane_url, &rec).await;
                        rec.state = "failed".into();
                        rec.error = Some(format!("it ran past its timeout-minutes ({}), and its machine was ended", limit / 60_000));
                        rec.ended_ms.get_or_insert(now);
                        self.keep(&format!("job:{id}"), &rec).await?;
                        over = true;
                    }
                }
                // Cancelled, and its runner did not stop it within the grace time: its machine ended, and it is cancelled.
                let mut said = said;
                if let (None, false, Some(by), Some(mut rec)) = (&said, over, j["cancel_by"].as_u64(), record.clone()) {
                    if self.clock.now_ms() > by {
                        self.stop_machine(plane_url, &rec).await;
                        (rec.state, rec.error) = ("cancelled".into(), Some("its run was cancelled, and its machine was ended".into()));
                        rec.ended_ms.get_or_insert(self.clock.now_ms());
                        self.keep(&format!("job:{id}"), &rec).await?;
                        said = Some("cancelled".into());
                    }
                }
                if said.is_none() && !over { continue }
                // AWS took its spot machine back, and it did not pass anyway: started again, off spot machines, once
                // (as a GitHub job is run again; here this control plane is the one that runs it).
                if record.as_ref().is_some_and(|r| r.interrupted) && said.as_deref() != Some("succeeded") && j["off_spot"] != true && run["cancelled"] != true {
                    j["state"] = "pending".into();
                    j["off_spot"] = true.into();
                    // (Its first attempt, said with the run: its job, and why it is started again.)
                    j["restarted"] = serde_json::json!({ "job_id": j["job_id"].clone(), "why": record.as_ref().and_then(|r| r.error.as_deref()).and_then(|e| e.split_once("; SuperCI ")).map_or(lost_said(record.as_ref().map_or("aws", |r| self.config.records.provider_of(&r.cloud))).0, |e| e.0) });
                    let o = j.as_object_mut().expect("an object: its fields were just set");
                    o.remove("job_id");
                    o.remove("token");
                    changed = true;
                    continue
                }
                let result = match said.as_deref() { Some("succeeded") => "success", Some("cancelled" | "canceled") => "cancelled", Some("skipped") => "skipped", _ => "failure" };
                // A job that may fail (`continue-on-error`): failed itself, a success to the jobs that need it and the run.
                let result = if result == "failure" && j["continue_on_error"] == true { j["failed"] = true.into(); "success" } else { result };
                let outputs: serde_json::Map<String, serde_json::Value> = handed.as_ref().and_then(|h| h.outputs.clone()).and_then(|o| o.as_object().cloned()).unwrap_or_default()
                    .into_iter().map(|(k, v)| (k, v.get("value").cloned().unwrap_or(v))).collect();
                j["state"] = "done".into(); j["result"] = result.into(); j["outputs"] = outputs.into();
                changed = true;
            }
            // Each job whose needs have ended: started, or skipped. (A job of a called workflow also waits for what its
            // caller needs, `wait`; its `needs` are its own workflow's, by their names there.)
            let called = called_workflows(&run)?;
            let mut start = vec![];
            loop {
                let mut moved = false;
                let mut expanded = false;
                for i in 0..jobs.len() {
                    if jobs[i]["state"] != "pending" { continue }
                    let list = |k: &str| jobs[i][k].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_string)).collect::<Vec<_>>();
                    let (needed, wait) = (list("needs"), list("wait"));
                    if needed.iter().chain(wait.iter()).any(|n| of_job(&jobs, n).iter().any(|j| j["state"] != "done")) { continue }
                    let call = jobs[i]["call"].as_str().map(str::to_string);
                    let source = jobs[i]["source"].as_str().map(str::to_string);
                    let own = match &source { Some(p) => called.get(p).ok_or_else(|| format!("{p} is not in the run"))?, None => &wf };
                    let key_name = jobs[i]["job_key"].as_str().or(jobs[i]["key"].as_str()).unwrap_or_default().to_string();
                    let job = own.get("jobs").and_then(|j| j.get(&key_name));
                    let (needs, mut status, mut all_good) = needs_said(&jobs, &needed, call.as_deref(), &called);
                    // Its run cancelled: as on GitHub, a job waiting runs only if its `if` says so then (`always()`,
                    // `cancelled()`); the rest end cancelled.
                    let cancelled = run["cancelled"] == true;
                    if cancelled { (status, all_good) = (crate::expression::Status::Cancelled, false) }
                    // A called workflow's job: its caller's `if` first (by default, if what the caller needs went well),
                    // then its inputs, from what the caller gives.
                    if let Some(caller) = &call {
                        let (caller_needs, mut caller_status, mut caller_good) = needs_said(&jobs, &wait, None, &called);
                        if cancelled { (caller_status, caller_good) = (crate::expression::Status::Cancelled, false) }
                        let caller_job = wf.get("jobs").and_then(|j| j.get(caller));
                        let caller_values = self.run_contexts(&run, &serde_json::json!({}), &caller_needs);
                        let cc = crate::expression::Contexts { values: &caller_values, status: caller_status };
                        let caller_runs = match caller_job.and_then(|j| j.get("if")).and_then(|n| n.text()) { Some(cond) => crate::expression::holds(cond, &cc).map_err(|e| format!("the job {caller}'s if: {e}"))?, None => caller_good };
                        if !caller_runs { jobs[i]["state"] = "done".into(); jobs[i]["result"] = if cancelled { "cancelled" } else { "skipped" }.into(); jobs[i]["name"] = format!("{caller} / {key_name}").into(); moved = true; continue }
                        let part = source.as_ref().and_then(|p| called.get(p)).and_then(crate::workflow::call_part);
                        jobs[i]["inputs"] = call_inputs(part, caller_job.and_then(|j| j.get("with")), &cc)?;
                    }
                    let values = self.run_contexts(&run, &jobs[i], &needs);
                    // A matrix made by an expression, read now: the job's combinations, each a job of the run.
                    if jobs[i]["matrix_later"] == true {
                        let c = crate::expression::Contexts { values: &values, status };
                        let read = |text: &str| -> std::result::Result<serde_json::Value, String> {
                            let t = text.trim();
                            match t.strip_prefix("${{").and_then(|x| x.strip_suffix("}}")).filter(|x| !x.contains("${{")) { Some(inner) => crate::expression::evaluate(inner.trim(), &c), None => crate::expression::interpolate(t, &c).map(serde_json::Value::String) }
                        };
                        let combos = job.map(|j| crate::workflow::matrix_with(j, Some(&read))).transpose().map_err(|e| format!("the job {key_name}'s matrix: {e}"))?.flatten().unwrap_or_default();
                        let template = jobs[i].clone();
                        jobs.remove(i);
                        if combos.is_empty() {
                            // (As GitHub, which fails the run: a matrix of nothing runs nothing.)
                            let mut failed = template.clone();
                            (failed["state"], failed["result"]) = ("done".into(), "failure".into());
                            (failed["name"], failed["matrix_later"]) = (format!("{key_name} (its matrix has no combinations)").into(), false.into());
                            jobs.insert(i, failed);
                        }
                        let total = combos.len();
                        for (n, m) in combos.into_iter().enumerate() {
                            let mut one = template.clone();
                            (one["matrix"], one["index"], one["total"], one["matrix_later"]) = (serde_json::Value::Object(m), n.into(), total.into(), false.into());
                            jobs.insert(i + n, one);
                        }
                        moved = true;
                        expanded = true;
                        break;
                    }
                    let c = crate::expression::Contexts { values: &values, status };
                    let runs = match job.and_then(|j| j.get("if")).and_then(|n| n.text()) {
                        Some(cond) => crate::expression::holds(cond, &c).map_err(|e| format!("the job {key_name}'s if: {e}"))?,
                        None => all_good,
                    };
                    let name = self.instance_name(job, &jobs[i], &values)?;
                    jobs[i]["name"] = match &call { Some(caller) => format!("{caller} / {name}"), None => name }.into();
                    jobs[i]["needs_said"] = serde_json::Value::Object(needs);
                    if runs {
                        // Its matrix's `max-parallel`: no more of its jobs going at once; the next starts as one ends.
                        if let Some(t) = job.and_then(|j| j.get("strategy")).and_then(|s| s.get("max-parallel")).and_then(|n| n.text()) {
                            let most = read_text(t, &c).ok().and_then(|v| crate::expression::text(&v).trim().parse::<f64>().ok()).filter(|m| *m >= 1.0).map(|m| m as usize);
                            if let Some(most) = most {
                                jobs[i]["max_parallel"] = most.into();
                                if jobs.iter().filter(|o| o["state"] == "started" && o["key"] == jobs[i]["key"]).count() >= most { continue }
                            }
                        }
                        // Its `timeout-minutes` and `continue-on-error`, read now (either may be an expression).
                        if let Some(t) = job.and_then(|j| j.get("timeout-minutes")).and_then(|n| n.text()) {
                            let minutes = crate::expression::text(&read_text(t, &c)?).trim().parse::<f64>().map_err(|_| format!("the job {key_name}'s timeout-minutes is not a number"))?;
                            jobs[i]["timeout_ms"] = ((minutes * 60_000.0) as u64).into();
                        }
                        if let Some(t) = job.and_then(|j| j.get("continue-on-error")).and_then(|n| n.text()) {
                            jobs[i]["continue_on_error"] = crate::expression::truthy(&read_text(t, &c)?).into();
                        }
                        // (Reserved here, started once the record says so: see above.)
                        jobs[i]["state"] = "started".into();
                        jobs[i]["job_id"] = local_id().to_string().into();
                        let token = crate::crypto::random_token(24);
                        jobs[i]["token"] = token.clone().into();
                        start.push(token);
                    } else {
                        jobs[i]["state"] = "done".into(); jobs[i]["result"] = if cancelled { "cancelled" } else { "skipped" }.into();
                    }
                    moved = true;
                }
                let _ = expanded;
                if !moved { break }
                changed = true;
            }
            // The jobs to start: those reserved in this pass, by their tokens (a matrix made into its jobs moves the
            // others' places).
            let start: Vec<usize> = jobs.iter().enumerate().filter(|(_, j)| j["token"].as_str().is_some_and(|t| start.iter().any(|s| s == t))).map(|(i, _)| i).collect();
            if !changed { return Ok(()) }
            // A run all over keeps no secret.
            if jobs.iter().all(|j| j["state"] == "done") { run["secrets"] = serde_json::json!([]); run["stored"] = serde_json::json!([]) }
            let secrets: Vec<(String, String)> = serde_json::from_value(run["secrets"].clone()).unwrap_or_default();
            run["jobs"] = serde_json::Value::Array(jobs.clone());
            if !self.store.swap(&key, Some(&was), run.to_string()).await? { continue }
            for (n, i) in start.iter().enumerate() {
                if let Err(e) = self.start_instance(plane_url, run_id, &run, &jobs[*i], &secrets, &wf, &called).await {
                    // A job its runner cannot be handed: ended as failed, saying why (started again, it would be refused
                    // again, and the run would never end); the next move on goes past it.
                    if let Some(why) = e.strip_prefix(JOB_REFUSED) { self.unreserve(&key, &jobs[*i], Some(why)).await; continue }
                    // (It, and those reserved with it not started yet: each pending again, for the next move on.)
                    self.unreserve(&key, &jobs[*i], None).await;
                    for j in &start[n + 1..] { self.unreserve(&key, &jobs[*j], None).await }
                    return Err(e)
                }
            }
            // (All over: its working tree goes now, not after a day.)
            if let Some(tree) = run["tree"].as_str().filter(|_| jobs.iter().all(|j| j["state"] == "done")) { self.forget_tree(plane_url, tree).await? }
            return Ok(())
        }
    }

    /// A job of a run reserved to start whose start failed before its record was written (a call or the store failed
    /// midway): pending again in the run's record, so that the upkeep, moving the run on, starts it again. (With a
    /// record, the job is the upkeep's to start, as any job left launching; nothing is changed.)
    /// `refused`: why its runner cannot be handed it: ended as failed instead, saying that.
    async fn unreserve(&self, key: &str, inst: &serde_json::Value, refused: Option<&str>) {
        // (A job reserved to start has both.)
        let (id, token) = (inst["job_id"].as_str().unwrap_or_default(), inst["token"].as_str().unwrap_or_default());
        if !matches!(self.store.get(&format!("job:{id}")).await, Ok(None)) { return }
        // (What its runner was to be handed goes, its secrets with it: the job is handed anew when started again.)
        let _ = self.store.delete(&format!("rjob:{token}")).await;
        let mut tries = 0;
        loop {
            if tries == 4 { return }
            tries += 1;
            let Ok(Some(was)) = self.store.get(key).await else { return };
            let Ok(mut run) = serde_json::from_str::<serde_json::Value>(&was) else { return };
            let Some(j) = run["jobs"].as_array_mut().into_iter().flatten().find(|j| j["token"] == token && j["state"] == "started") else { return };
            if let Some(why) = refused {
                (j["state"], j["result"], j["error"]) = ("done".into(), "failure".into(), why.chars().take(300).collect::<String>().into());
            } else {
                j["state"] = "pending".into();
                let j = j.as_object_mut().expect("a job found by its token is a map");
                (j.remove("job_id"), j.remove("token"));
            }
            if !matches!(self.store.swap(key, Some(&was), run.to_string()).await, Ok(false)) { return }
        }
    }

    /// The contexts a job of a run from a computer is read with: `github`, `vars`, `inputs`, its `matrix`, its
    /// `strategy`, and what it `needs`.
    fn run_contexts(&self, run: &serde_json::Value, job: &serde_json::Value, needs: &serde_json::Map<String, serde_json::Value>) -> serde_json::Map<String, serde_json::Value> {
        let vars: serde_json::Map<String, serde_json::Value> = serde_json::from_value::<Vec<(String, String)>>(run["vars"].clone()).unwrap_or_default().into_iter().map(|(k, v)| (k, v.into())).collect();
        let reference = run["ref"].as_str().filter(|r| !r.is_empty()).unwrap_or("refs/heads/main");
        let mut c = serde_json::Map::new();
        let mut github = serde_json::json!({ "event_name": run["event_name"].as_str().filter(|e| !e.is_empty()).unwrap_or("push"), "repository": run["repository"], "ref": reference, "sha": run["sha"], "actor": run["actor"] });
        run_event(&mut github, run);
        c.insert("github".into(), github);
        c.insert("vars".into(), vars.into());
        // (A called workflow's job: what its caller gives; else a manual start's.)
        c.insert("inputs".into(), if job["inputs"].is_object() { job["inputs"].clone() } else { run["inputs"].clone() });
        c.insert("matrix".into(), job["matrix"].clone());
        c.insert("strategy".into(), serde_json::json!({ "fail-fast": true, "job-index": job["index"], "job-total": job["total"], "max-parallel": if job["max_parallel"].is_u64() { &job["max_parallel"] } else { &job["total"] } }));
        c.insert("needs".into(), serde_json::Value::Object(needs.clone()));
        c
    }

    /// A job's name as shown: its `name:` (with its expressions read), else its key, with its matrix's values.
    fn instance_name(&self, job: Option<&crate::workflow::Node>, inst: &serde_json::Value, values: &serde_json::Map<String, serde_json::Value>) -> std::result::Result<String, String> {
        // (A called workflow's job by its key there.)
        let key = inst["job_key"].as_str().or(inst["key"].as_str()).unwrap_or_default();
        let c = crate::expression::Contexts { values, status: crate::expression::Status::Success };
        if let Some(n) = job.and_then(|j| j.get("name")).and_then(|n| n.text()) { return crate::expression::interpolate(n, &c) }
        Ok(match inst["matrix"].as_object().filter(|m| !m.is_empty()) {
            Some(m) => {
                // Its values in the order the matrix's keys are written, as GitHub names it (then what `include` added).
                let written: Vec<String> = job.and_then(|j| j.get("strategy")).and_then(|s| s.get("matrix")).map(|n| n.pairs().iter().filter_map(|(k, _)| k.text().map(str::to_string)).filter(|k| k != "include" && k != "exclude").collect()).unwrap_or_default();
                let mut keys: Vec<&String> = written.iter().filter(|k| m.contains_key(k.as_str())).collect();
                keys.extend(m.keys().filter(|k| !written.contains(k)));
                format!("{key} ({})", keys.iter().map(|k| crate::expression::text(&m[k.as_str()])).collect::<Vec<_>>().join(", "))
            }
            None => key.to_string(),
        })
    }

    /// A repository's id and default branch as GitHub has them, where an App of this control plane is installed on it.
    async fn repository_of(&self, repository: &str) -> Option<(u64, String)> {
        let owner = repository.split('/').next().unwrap_or_default();
        let now = self.clock.now_ms();
        for app in self.config.apps() {
            let Ok(found) = github::installations(self.http, app, now).await else { continue };
            let Some(i) = found.iter().find(|i| i.account.eq_ignore_ascii_case(owner)) else { continue };
            let Ok(token) = self.installation_token(app, i.id).await else { continue };
            let Ok(r) = github::repository(self.http, &app.api(), &token, repository).await else { continue };
            return Some((r["id"].as_u64()?, r["default_branch"].as_str().unwrap_or("main").to_string()))
        }
        None
    }

    /// Starts one job of a run from a computer: its message (with its matrix, strategy and needs), its record, and
    /// its machine, as any job's.
    async fn start_instance(&self, plane_url: &str, run_id: u64, run: &serde_json::Value, inst: &serde_json::Value, secrets: &[(String, String)], wf: &crate::workflow::Node,
        called: &std::collections::BTreeMap<String, crate::workflow::Node>) -> std::result::Result<(), String> {
        let (key_name, token) = (inst["job_key"].as_str().or(inst["key"].as_str()).unwrap_or_default(), inst["token"].as_str().unwrap_or_default());
        let job_id: u64 = inst["job_id"].as_str().and_then(|i| i.parse().ok()).expect("a job reserved to start has its id");
        // A job of a called workflow: that file's (read as the run was moved on, see `advance_run`), and the secrets
        // its caller gives it (all of the run's with `secrets: inherit`, those it names, or none).
        let source = inst["source"].as_str();
        let own_text = source.map_or_else(|| run["workflow"].as_str(), |p| run["called"][p].as_str()).unwrap_or_default().to_string();
        let (run_wf, wf) = (wf, source.and_then(|p| called.get(p)).unwrap_or(wf));
        // The run's secrets: those this CI keeps that the run was given (see `create_run`), the narrowest under each
        // name, and those given with the run, which win.
        let stored: Vec<crate::secrets::Stored> = serde_json::from_value(run["stored"].clone()).unwrap_or_default();
        let with_run: Vec<String> = secrets.iter().map(|(k, _)| k.to_ascii_uppercase()).collect();
        let mut all = crate::secrets::resolve(&stored, None);
        all.retain(|(n, _)| !with_run.contains(n));
        all.extend(secrets.iter().cloned());
        let secrets = &all[..];
        let mut secrets: Vec<(String, String)> = match inst["call"].as_str().and_then(|c| run_wf.get("jobs").and_then(|j| j.get(c))).and_then(|j| j.get("secrets").cloned()) {
            Some(crate::workflow::Node::Scalar { text, .. }) if text == "inherit" => secrets.to_vec(),
            Some(m @ crate::workflow::Node::Map { .. }) => {
                let mut values = self.run_contexts(run, &serde_json::json!({}), &serde_json::Map::new());
                values.insert("secrets".into(), serde_json::Value::Object(secrets.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect()));
                let c = crate::expression::Contexts { values: &values, status: crate::expression::Status::Success };
                m.pairs().iter().filter_map(|(k, v)| Some((k.text()?.to_string(), crate::expression::interpolate(v.text()?, &c).ok()?))).collect()
            }
            _ if inst["call"].is_string() => vec![],
            _ => secrets.to_vec(),
        };
        let job = wf.get("jobs").and_then(|j| j.get(key_name));
        let needs = inst["needs_said"].as_object().cloned().unwrap_or_default();
        let values = self.run_contexts(run, inst, &needs);
        // A job with an `environment:` has that environment's kept secrets over what its caller gives, as on GitHub
        // (a value given with the run still wins).
        let environment = job.and_then(|j| j.get("environment")).and_then(|e| e.get("name").or(Some(e)).and_then(|n| n.text()).map(str::to_string));
        let environment = environment.map(|e| match e.contains("${{") {
            true => read_text(&e, &crate::expression::Contexts { values: &values, status: crate::expression::Status::Success }).ok().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default(),
            false => e,
        });
        if let Some(e) = environment.as_deref().filter(|e| !e.is_empty()) {
            let theirs: Vec<crate::secrets::Stored> = stored.iter().filter(|s| s.scope.environment.is_some()).cloned().collect();
            for (n, v) in crate::secrets::resolve(&theirs, Some(e)).into_iter().filter(|(n, _)| !with_run.contains(n)) {
                secrets.retain(|(k, _)| !k.eq_ignore_ascii_case(&n));
                secrets.push((n, v));
            }
        }
        let secrets = &secrets[..];
        // Its machine: the one its label says when it is this control plane's, else the default machine.
        // (Read without a `SUPERCI` variable, which a line of 0.22.0 read: a run from a computer goes by its own
        // label, its row decided here, and a `--var` given with it never changes its machine.)
        let mut own = values.clone();
        own.get_mut("vars").and_then(|v| v.as_object_mut()).into_iter().for_each(|vars| vars.retain(|k, _| !k.to_ascii_uppercase().starts_with("SUPERCI")));
        let runs_on = job.and_then(|j| j.get("runs-on")).and_then(|n| n.text()).map(|t| crate::expression::interpolate(t, &crate::expression::Contexts { values: &own, status: crate::expression::Status::Success })).transpose()?.unwrap_or_default();
        let label = if self.config.parse(&runs_on).is_some() { runs_on } else { self.config.label.clone() };
        let now = self.clock.now_ms();
        let repository = run["repository"].as_str().unwrap_or_default().to_string();
        let reference = run["ref"].as_str().filter(|r| !r.is_empty()).unwrap_or("refs/heads/main").to_string();
        let actor = run["actor"].as_str().unwrap_or_default();
        let path = source.map(str::to_string).unwrap_or_else(|| run["path"].as_str().unwrap_or_default().to_string());
        let mut github = serde_json::json!({ "event_name": run["event_name"].as_str().filter(|e| !e.is_empty()).unwrap_or("push"), "event": {}, "repository": repository,
            "repository_owner": repository.split('/').next().unwrap_or_default(), "ref": reference, "ref_name": reference.rsplit('/').next().unwrap_or_default(),
            "ref_type": if reference.starts_with("refs/tags/") { "tag" } else { "branch" }, "sha": run["sha"], "actor": actor, "triggering_actor": actor,
            "workflow": wf.get("name").and_then(|n| n.text()).unwrap_or(&path), "run_id": run_id.to_string(), "run_number": "1", "run_attempt": "1",
            "server_url": "https://github.com", "api_url": "https://api.github.com", "graphql_url": "https://api.github.com/graphql", "job": key_name, "retention_days": "1" });
        run_event(&mut github, run);
        let workflow_name = github["workflow"].as_str().filter(|n| *n != path).map(str::to_string);
        let service = format!("{plane_url}/runner/{token}/");
        let vars: Vec<(String, String)> = serde_json::from_value(run["vars"].clone()).unwrap_or_default();
        let display = inst["name"].as_str().map(str::to_string);
        // Its token, which its actions use for the cache as a GitHub job's own (see `cache::local_claims`).
        let who = run["by"].as_str().filter(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))).unwrap_or("computer");
        let mut claims = cache::local_claims(run["cache"]["ns"].as_str().unwrap_or_default(), who, &reference, run["cache"]["default_branch"].as_str().unwrap_or("main"), &run_id.to_string(), &job_id.to_string());
        let secs = now / 1000;
        (claims["iss"], claims["aud"], claims["sub"]) = (plane_url.into(), "superci-cache".into(), format!("run:{run_id}").into());
        // (Good from now, said as well: BuildKit's cache client takes no token without `nbf`, and says of one that it
        // has no expiration time.)
        (claims["iat"], claims["nbf"], claims["exp"]) = (secs.into(), secs.into(), (secs + (self.longest_minutes("aws") as u64 + 60) * 60).into());
        let access_token = self.identity().await?.signing.jwt(&claims)?;
        let given = crate::runner_service::Given { workflow: &own_text, path: &path, job: key_name, secrets, vars: &vars, github, service: &service,
            access_token: &access_token, ids: crate::runner_service::Ids::new(1), matrix: inst["matrix"].clone(),
            strategy: values["strategy"].clone(), needs: serde_json::Value::Object(needs), display: display.clone(), inputs: if inst["inputs"].is_object() { inst["inputs"].clone() } else { run["inputs"].clone() } };
        // (Refused: a run made by a control plane from before its steps were checked as it was made. Nothing of the job
        // is written yet; its run ends it, saying why.)
        let message = crate::runner_service::job_message(&given).map_err(|e| format!("{JOB_REFUSED}{e}"))?;
        put_json(self.store, &format!("rjob:{token}"), &crate::runner_service::HandedJob { message, tree: run["tree"].as_str().map(str::to_string), parts: run["parts"].as_u64().unwrap_or(0) as u32, layered: run["layered"] == true, at_ms: now, job_id, ..Default::default() }).await?;
        let mut job = Job { job_id, run_id, repo: repository, state: "launching".into(), at_ms: now, label, name: display.as_deref().unwrap_or(key_name).to_string(), workflow_name, workflow: path, provider: "local".into(),
            local: Some(token.to_string()), queued_ms: Some(now), by: run["by"].as_str().map(str::to_string), no_spot: inst["off_spot"] == true, api_only: run["runners"] == "api", ..Default::default() };
        // (Its id is new, and the job is this request's alone: taken in the run's record, written over what was read.)
        self.store.put(&job_key(&job), crate::io::json(&job)).await?;
        self.index_claim(&job_key(&job), &job).await?;
        // (Written a moment ago as it is: not again before it starts, as `start_soon` would.)
        if self.timer.later(&format!("start {}", job_key(&job))) { return Ok(()) }
        self.start(plane_url, &mut job).await
    }

    /// `POST /runs/<id>/cancel`: a run from a computer stopped, as GitHub cancels a run: its jobs not started yet end
    /// cancelled; a job whose runner has it is told to stop, as GitHub tells it (its steps stop, and it ends cancelled);
    /// one whose machine has not begun it yet has its machine ended at once.
    async fn cancel_run(&self, path: &str, plane_url: &str, github_too: bool) -> Result<Response> {
        let Some(id) = path.trim_start_matches("/runs/").trim_end_matches("/cancel").parse::<u64>().ok() else { return Ok(nothing_here()) };
        let key = format!("run:{id}");
        // A GitHub run (none of this control plane's own): GitHub cancels it, asked with the App's token for its
        // repository; its jobs here end as GitHub tells (a machine whose job ended is ended). Only with a dashboard's
        // key: a run key cancels the runs it may start, from a computer, and no GitHub run.
        if self.store.get(&key).await?.is_none() {
            if !github_too { return Ok(nothing_here()) }
            let mut known = self.live_jobs().await?.into_iter().map(|(_, j)| j).collect::<Vec<_>>();
            known.extend(self.newest_jobs(200).await?);
            let Some(j) = known.into_iter().find(|j| j.run_id == id && j.provider.is_empty()) else { return Ok(nothing_here()) };
            let said = match self.github_for(&j).await {
                Some((app, token)) => github::cancel_run(self.http, &app.api(), &token, &j.repo, id).await,
                _ => Err("GitHub gave no token for its repository".into()),
            };
            return Ok(Response::json(&match said { Ok(()) => serde_json::json!({ "run_id": id.to_string(), "cancelled": true, "github": true }), Err(e) => serde_json::json!({ "error": e }) }))
        }
        let mut tries = 0;
        loop {
            if tries == 16 { return Err("the run kept changing while it was cancelled".into()) }
            tries += 1;
            let Some(was) = self.store.get(&key).await? else { return Ok(nothing_here()) };
            let mut run: serde_json::Value = serde_json::from_str(&was).map_err(|e| e.to_string())?;
            if run["jobs"].as_array().is_some_and(|jobs| jobs.iter().all(|j| j["state"] == "done")) { return Ok(Response::json(&serde_json::json!({ "run_id": id.to_string(), "cancelled": false, "over": true }))) }
            let now = self.clock.now_ms();
            let (mut told, mut ended) = (vec![], vec![]);
            for j in run["jobs"].as_array_mut().into_iter().flatten() {
                match j["state"].as_str() {
                    // (Waiting: left to `advance_run`, which ends it cancelled once what it needs has ended, unless
                    // its `if` says to run then.)
                    Some("pending") => {}
                    Some("started") => {
                        let (Some(token), Some(job_id)) = (j["token"].as_str().map(str::to_string), j["job_id"].as_str().and_then(|i| i.parse::<u64>().ok())) else { continue };
                        // (Its runner has until the grace time and a little more: then its machine is ended.)
                        j["cancel_by"] = (now + CANCEL_MS).into();
                        told.push((token, job_id));
                    }
                    _ => {}
                }
            }
            run["cancelled"] = true.into();
            if !self.store.swap(&key, Some(&was), run.to_string()).await? { continue }
            for (token, job_id) in told {
                let mut nothing_ran = false;
                crate::runner_service::change(self.store, &format!("rjob:{token}"), |handed| {
                    nothing_ran = false;
                    if handed.result.is_some() { return false }
                    if handed.taken { handed.cancel = true } else {
                        // Not taken yet: nothing ran; its machine goes now, and its secrets with it.
                        handed.result = Some("cancelled".into());
                        forget_secrets(handed);
                        nothing_ran = true;
                    }
                    true
                }).await?;
                if nothing_ran { ended.push(job_id) }
            }
            for job_id in &ended {
                if let Some(mut rec) = get_json::<Job>(self.store, &format!("job:{job_id}")).await? {
                    self.stop_machine(plane_url, &rec).await;
                    self.withdraw_runner(&mut rec).await;
                    (rec.state, rec.began) = ("cancelled".into(), true);
                    rec.ended_ms.get_or_insert(now);
                    self.settle(plane_url, &mut rec).await;
                    self.keep(&format!("job:{job_id}"), &rec).await?;
                }
            }
            if let Err(e) = self.advance_run(plane_url, id).await { let _ = self.store.put_until(&format!("run-error:{id}"), e, now + 2 * 86_400_000).await; }
            self.timer.wake_in(CANCEL_MS).await?;
            return Ok(Response::json(&serde_json::json!({ "run_id": id.to_string(), "cancelled": true, "over": false })))
        }
    }

    /// `GET /runs/<id>/artifacts`: a run from a computer's artifacts (each one's name and size), or with `name`, links
    /// to read that one's pieces, in order. Whoever may look may fetch them, as at GitHub.
    async fn run_artifacts(&self, path: &str, url: &url::Url, plane_url: &str) -> Result<Response> {
        let Some(id) = path.trim_start_matches("/runs/").trim_end_matches("/artifacts").parse::<u64>().ok() else { return Ok(nothing_here()) };
        if get_json::<serde_json::Value>(self.store, &format!("run:{id}")).await?.is_none() { return Ok(nothing_here()) }
        let run = id.to_string();
        let Some(name) = url.query_pairs().find(|(k, _)| k == "name").map(|(_, v)| v.into_owned()) else {
            let all = cache::artifacts(self.store, &run).await?;
            return Ok(Response::json(&serde_json::json!({ "artifacts": all.iter().map(|(n, e)| serde_json::json!({ "name": n, "size": e.size, "made": e.made })).collect::<Vec<_>>() })));
        };
        let Some((_, entry)) = cache::artifact(self.store, &run, &name, true).await? else { return Ok(Response::text(404, &format!("the run has no artifact {name}"))) };
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(Response::text(409, "this control plane has no AWS account")) };
        let (creds, now) = (self.aws_creds(plane_url, &a).await?, self.clock.now_ms());
        let (bucket, prefix) = (cache::bucket(&self.config.plane_id, &entry.region), entry.prefix(&cache::artifact_ns(&run)));
        let pieces = entry.pieces.iter().map(|(p, size)| Ok(serde_json::json!({ "url": aws::presign("GET", &aws::s3_url(&bucket, &entry.region, &format!("{prefix}/{p}")), &creds, &entry.region, cache::LINK_SECONDS, now)?, "size": size }))).collect::<Result<Vec<_>>>()?;
        Ok(Response::json(&serde_json::json!({ "name": name, "size": entry.size, "pieces": pieces })))
    }

    /// `GET /runs/<id>/log?job=<i>&log=<n>`: a whole log the run's `i`th job's runner sent (a step's), as text.
    async fn run_log(&self, path: &str, url: &url::Url) -> Result<Response> {
        let Some(id) = path.trim_start_matches("/runs/").trim_end_matches("/log").parse::<u64>().ok() else { return Ok(nothing_here()) };
        let Some(run) = get_json::<serde_json::Value>(self.store, &format!("run:{id}")).await? else { return Ok(nothing_here()) };
        let q = |k: &str| url.query_pairs().find(|(n, _)| n == k).and_then(|(_, v)| v.parse::<u64>().ok());
        // A step still going (`step`): what its machine sent of its pages so far, whole lines only.
        let step = url.query_pairs().find(|(k, _)| k == "step").map(|(_, v)| v.into_owned());
        if let (Some(i), Some(step)) = (q("job"), step) {
            let Some(job) = run["jobs"][i as usize]["job_id"].as_str() else { return Ok(nothing_here()) };
            // (None sent, and `lines` asked: the lines its runner sent of it as it went, some dropped.)
            let text = match self.step_pages(job, &step).await? {
                Some(t) if !t.is_empty() => Some(t),
                _ if url.query_pairs().all(|(k, _)| k != "lines") => None,
                _ => match run["jobs"][i as usize]["token"].as_str() {
                    Some(token) => { let lines: Vec<String> = self.store.list(&format!("rline:{token}:")).await?.into_iter().map(|(_, v)| crate::runner_service::feed(&v)).filter(|(s, _, _)| s.as_deref() == Some(step.as_str())).flat_map(|(_, _, l)| l).collect(); (!lines.is_empty()).then(|| lines.join("\n")) }
                    None => None,
                },
            };
            return Ok(match text { Some(t) => Response::new(200, "text/plain; charset=utf-8", t.into_bytes()), None => nothing_here() })
        }
        let (Some(i), Some(n)) = (q("job"), q("log")) else { return Ok(Response::text(400, "say which job and which log")) };
        let Some(token) = run["jobs"][i as usize]["token"].as_str() else { return Ok(nothing_here()) };
        Ok(Response::new(200, "text/plain; charset=utf-8", self.log_text(token, n).await?))
    }

    /// How a run from a computer goes: each job's name, state, how it ended, its machine, and the lines its runner
    /// wrote after the count given for it in `after` (one count for each job, in order, comma between; the answer
    /// gives them back as `next`); and the run's own state and result once all its jobs are over.
    async fn run_status(&self, path: &str, url: &url::Url) -> Result<Response> {
        let Some(id) = path.trim_start_matches("/runs/").parse::<u64>().ok() else { return Ok(nothing_here()) };
        let Some(run) = get_json::<serde_json::Value>(self.store, &format!("run:{id}")).await? else { return Ok(nothing_here()) };
        let after: Vec<u64> = url.query_pairs().find(|(k, _)| k == "after").map(|(_, v)| v.split(',').map(|n| n.parse().unwrap_or(0)).collect()).unwrap_or_default();
        let mut out = vec![];
        for (i, j) in run["jobs"].as_array().into_iter().flatten().enumerate() {
            let from = after.get(i).copied().unwrap_or(0);
            let (mut lines, mut next) = (vec![], from);
            let record = match j["job_id"].as_str().and_then(|i| i.parse::<u64>().ok()) { Some(jid) => get_json::<Job>(self.store, &format!("job:{jid}")).await?, None => None };
            // Its lines since then, each post with its step and where in that step's log it begins; and its steps,
            // with the number of each one's whole log (for what the runner did not send as it went).
            let (mut posts, mut steps) = (vec![], vec![]);
            if let Some(token) = j["token"].as_str() {
                // (So much at most in one answer, the rest at the next ask from `next`: a runtime's answer holds
                // six MB, and a run that is followed from its start, or read after it ended, can have more.)
                let mut bytes = 0;
                for (k, v) in self.store.list(&format!("rline:{token}:")).await? {
                    let n = k.rsplit(':').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
                    if n <= from { continue }
                    if bytes > RUN_LINES_BYTES { break }
                    bytes += v.len();
                    let (step, start, those) = crate::runner_service::feed(&v);
                    lines.extend(those.iter().cloned());
                    posts.push(serde_json::json!({ "step": step, "start": start, "lines": those }));
                    next = next.max(n);
                }
                let handed = get_json::<crate::runner_service::HandedJob>(self.store, &format!("rjob:{token}")).await?.unwrap_or_default();
                steps = handed.steps.iter().filter(|s| s["type"] != "Job").map(|s| serde_json::json!({ "id": s["id"], "name": s["name"], "state": s["state"], "result": s["result"], "order": s["order"], "log": s["log"], "start": s["start"], "finish": s["finish"] })).collect();
            }
            // How its start went, once it is running: its record and what its machine said (see `MachineStart`).
            let mut start = serde_json::Value::Null;
            if let Some(r) = record.as_ref().filter(|r| r.started_ms.is_some()) {
                start = serde_json::to_value(Job { hello: None, local: None, ..r.clone() }).unwrap_or_default();
                if let Some(m) = get_json::<serde_json::Value>(self.store, &format!("hello:{}", r.job_id)).await? { start["machine"] = m }
            }
            // Its image being made, before its first step.
            let image = match record.as_ref().filter(|r| r.state == "running" && steps.is_empty()) { Some(r) => image_making(self.store, r).await?, None => None };
            out.push(serde_json::json!({ "start": start, "image": image, "job_id": record.as_ref().map(|r| r.job_id.to_string()), "name": j["name"].as_str().or(j["key"].as_str()), "state": record.as_ref().map(|r| r.state.clone()).unwrap_or_else(|| j["state"].as_str().unwrap_or_default().to_string()),
                "result": j["result"], "error": record.as_ref().and_then(|r| r.error.clone()), "machine": record.as_ref().and_then(|r| r.machine_type.clone()), "lines": lines, "next": next, "posts": posts, "steps": steps,
                // What its machine cost, and how long the job ran.
                "usd": record.as_ref().map(|r| job_usd(r, self.clock.now_ms())), "took_ms": record.as_ref().and_then(|r| Some(r.ended_ms.unwrap_or(self.clock.now_ms()).saturating_sub(r.started_ms?))),
                // Started again (AWS took back its first machine): which job that was, and why.
                "restarted": j["restarted"] }));
        }
        let jobs = run["jobs"].as_array().cloned().unwrap_or_default();
        let over = jobs.iter().all(|j| j["state"] == "done");
        let result = over.then(|| if jobs.iter().any(|j| j["result"] == "failure") { "failure" } else if jobs.iter().any(|j| j["result"] == "cancelled") { "cancelled" } else { "success" });
        Ok(Response::json(&serde_json::json!({ "run_id": id.to_string(), "over": over, "result": result, "jobs": out })))
    }

    /// A call of the runner of a run from a computer, at `/runner/<token>/…`: its checkout and working tree, or
    /// one of GitHub's runner's own calls (see `runner_service::answer`). When it takes its job, the job has begun;
    /// when it says how the job ended, the job has ended (as GitHub's events say of other jobs).
    async fn for_runner(&self, req: &Request, plane_url: &str, url: &url::Url) -> Result<Response> {
        let rest = url.path().trim_start_matches("/runner/");
        let (token, sub) = rest.split_once('/').unwrap_or((rest, ""));
        if token.len() < 16 || !token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') { return Ok(nothing_here()) }
        // A job's lines as its runner writes them: kept at once, nothing else read or written (a run that prints
        // fast sends a hundred lines at a time, one post after another, and waits for each).
        if req.method == "POST" && sub.contains("TimeLineWebConsoleLog/") { return self.lines_in(token, sub, req).await }
        let key = format!("rjob:{token}");
        let Some(before) = get_json::<crate::runner_service::HandedJob>(self.store, &key).await? else { return Ok(nothing_here()) };
        if sub == "superci/checkout.tar.gz" {
            return Ok(Response::new(200, "application/gzip", crate::runner_service::checkout_tarball(&format!("{plane_url}/runner/{token}/superci/tree"), before.parts, before.layered)))
        }
        if sub == "superci/tree" {
            let part = url.query_pairs().find(|(k, _)| k == "part").and_then(|(_, v)| v.parse::<u32>().ok()).unwrap_or(0);
            let Some(tree) = &before.tree else { return Ok(nothing_here()) };
            // (Still on its way from the computer: asked for again in a moment.)
            let since = self.store.get(&format!("rtree-later:{tree}")).await?.and_then(|at| at.trim_matches('"').parse::<u64>().ok());
            if since.is_some_and(|at| self.clock.now_ms() < at + 900_000) { return Ok(Response::text(425, "the computer is still sending the working tree")) }
            // (In the bucket: a link there, for a while.)
            if let Some(kept) = self.store.get(&format!("rtree-s3:{tree}:{part:05}")).await? {
                let now = self.clock.now_ms();
                let (region, object) = tree_place(kept.trim_matches('"'), tree, part);
                let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(Response::text(409, "this control plane has no AWS account")) };
                let creds = self.aws_creds(plane_url, &a).await?;
                let link = aws::presign("GET", &aws::s3_url(&cache::bucket(&self.config.plane_id, &region), &region, &object), &creds, &region, cache::LINK_SECONDS, now)?;
                return Ok(Response::new(302, "text/plain", Vec::new()).with_header("location", &link))
            }
            let mut bytes = vec![];
            for (_, piece) in self.store.list(&format!("rtree:{tree}:{part:05}:")).await? {
                use base64::Engine;
                bytes.extend(base64::engine::general_purpose::STANDARD.decode(piece.trim_matches('"')).map_err(|e| e.to_string())?);
            }
            return Ok(Response::new(200, "application/octet-stream", bytes))
        }
        // A log's content: into the bucket where there is one (a log of many MB never goes through the store).
        if let Some(n) = Some(sub).filter(|s| s.contains("Logfiles/")).and_then(|s| s.split('?').next()).and_then(|s| s.trim_end_matches('/').rsplit('/').next()).and_then(|n| n.parse::<u64>().ok()).filter(|_| ["POST", "PUT"].contains(&req.method.as_str())) {
            let now = self.clock.now_ms();
            if let Some((region, creds)) = self.tree_bucket(plane_url, now).await? {
                let seq = self.store.list(&format!("rlog:{token}:{n:04}:")).await?.len();
                let object = format!("runs/{token}/log-{n:04}-{seq:04}");
                let put = aws::s3(self.http, "PUT", &aws::s3_url(&cache::bucket(&self.config.plane_id, &region), &region, &object), &region, &creds, req.body.clone(), &[], now).await?;
                if done(put.status) {
                    self.store.put_until(&format!("rlog:{token}:{n:04}:{seq:04}"), format!("s3:{region}"), now + crate::runner_service::KEPT_MS).await?;
                    return Ok(Response::new(200, "application/json", ""))
                }
            }
        }
        if sub == "completejob" && before.result.is_none() { self.without_steps(token, before.job_id, &serde_json::from_slice(&req.body).unwrap_or_default()).await? }
        let full = url[url::Position::BeforePath..].to_string();
        let path = full.trim_start_matches(&format!("/runner/{token}")).to_string();
        let res = crate::runner_service::answer(self.store, token, req, &path).await?;
        let mut after = get_json::<crate::runner_service::HandedJob>(self.store, &key).await?.unwrap_or_default();
        // (Noted until it has been, not only as the runner first says it: a request that failed after the runner's
        // word was kept would leave the job running forever, as the runner, asking again, says nothing new.)
        if after.taken && !after.noted_taken {
            self.started(plane_url, after.job_id, Some(&after.runner)).await?;
            after.noted_taken = true;
            if after.result.is_none() || after.noted_end { crate::runner_service::change(self.store, &key, |h| { h.noted_taken = true; true }).await?; }
        }
        if !after.noted_end {
            if let Some(result) = &after.result {
                let conclusion = match result.as_str() { "succeeded" => "success", "failed" => "failure", "canceled" | "cancelled" => "cancelled", other => other }.to_string();
                if let Some(job) = get_json::<Job>(self.store, &format!("job:{}", after.job_id)).await? {
                    let ev = github::JobEvent { action: "completed".into(), job_id: job.job_id, run_id: job.run_id, attempt: 1, created_ms: job.queued_ms, started_ms: None, repo: job.repo.clone(), installation_id: 0,
                        runner_name: Some(after.runner.clone()), conclusion: Some(conclusion), name: job.name.clone(), workflow: job.workflow.clone(), label: job.label.clone(), spec: Ok(Spec::default()), public: false, repo_id: None, branch: None, default_branch: None };
                    self.completed(plane_url, &ev).await?;
                    // (It teaches estimates, as a GitHub job that ends does: where it ran, and its time there.)
                    // (As it is now it has ended: its end and its machine's CPUs.)
                    let ended = get_json::<Job>(self.store, &format!("job:{}", after.job_id)).await?.unwrap_or(job.clone());
                    self.learn_ended(&ended, ev.conclusion.as_deref()).await;
                    // (The run it is a job of moves on: the jobs that needed it may start.)
                    if let Err(e) = self.advance_run(plane_url, job.run_id).await { let _ = self.store.put_until(&format!("run-error:{}", job.run_id), e, self.clock.now_ms() + 2 * 86_400_000).await; }
                }
                // (Its secrets go with the job: nothing of them is kept once it has ended.)
                // (In the job as it is by now: its runner goes on telling how its steps went while the above is done.)
                crate::runner_service::change(self.store, &key, |h| { forget_secrets(h); h.noted_taken |= after.noted_taken; h.noted_end = true; true }).await?;
            }
        }
        if res.header("x-superci-hold").is_some() { self.timer.hold(crate::runner_service::HOLD_MS).await }
        Ok(res)
    }

    /// A run from a computer's job that ends with no step to say why (its image could not be made): that, and the end of
    /// what was said of the making (what comes with the word of its end, which nothing is told after; else what its
    /// machine said before), kept as a step of its own with its log, as GitHub shows a job's own error.
    async fn without_steps(&self, token: &str, job_id: u64, body: &serde_json::Value) -> Result<()> {
        let said = &body["annotations"][0];
        let Some(why) = said["message"].as_str() else { return Ok(()) };
        let now = self.clock.now_ms();
        let made = get_json::<serde_json::Value>(self.store, &image_said_at(&format!("job:{job_id}"))).await?.unwrap_or_default();
        let place = said["path"].as_str().map(|p| format!(" ({p} line {})", said["startLine"])).unwrap_or_default();
        let (title, log) = (said["title"].as_str().unwrap_or("SuperCI"), said["log"].as_str().or(made["log"].as_str()).filter(|l| !l.is_empty()).map(|l| format!("{}\n", l.trim_end())).unwrap_or_default());
        let at = aws::amz_iso(now);
        let text = format!("{log}{} ##[error]{title}{place}: {why}\n", at.replace('Z', ".0000000Z"));
        let handed = crate::runner_service::change(self.store, &format!("rjob:{token}"), |handed| {
            handed.logs += 1;
            // (Said once more, where the answer to it was lost: in the same one's place.)
            let id = handed.message["jobId"].clone();
            handed.steps.retain(|s| s["id"] != id);
            handed.steps.push(serde_json::json!({ "id": id, "type": "Task", "name": title, "state": "completed", "result": "failed", "order": if handed.steps.is_empty() { 1 } else { 1000 }, "log": handed.logs, "start": at, "finish": at }));
            true
        }).await?.unwrap_or_default();
        self.store.put_until(&format!("rlog:{token}:{:04}:0000", handed.logs), crate::crypto::b64(text.as_bytes()), now + crate::runner_service::KEPT_MS).await
    }

    /// A finished job ends the machine that ran it, found by the runner's name (GitHub may hand a job to any idle runner
    /// with the label). A job cancelled before any runner took it leaves its own machine idle: marked for the sweep.
    async fn completed(&self, plane_url: &str, ev: &github::JobEvent) -> Result<()> {
        let done = self.completed_there(plane_url, ev).await;
        if !self.config.sandbox_keys.is_empty() { if let Some(name) = &ev.runner_name { self.end_sandbox_of(name).await } }
        done
    }

    async fn completed_there(&self, plane_url: &str, ev: &github::JobEvent) -> Result<()> {
        let (job_id, runner) = (ev.job_id, ev.runner_name.as_deref());
        // (Ended on a runner of this control plane's, by its name, whether still known here or not: it ran.)
        let ran_here = runner.is_some_and(|r| r.starts_with(&format!("{}-", runner_prefix(self.config.name(), &self.config.plane_id))));
        // (Another SuperCI's: it failed the job for want of a place there, and the job is over all the same.)
        if let Some(name) = runner.filter(|r| failing_runner(r) && self.anothers(r).is_none()) { return self.failed_by_runner(name, job_id).await }
        // A job still waiting for room that ran on another job's runner, its beginning never told (GitHub's events
        // come in no set order, and a short job can end first): it takes that runner's machine now, as `started` does,
        // so the job the runner was started for gets a machine again rather than being left queued with none.
        if let Some(j) = self.by_runner(runner).await?.filter(|j| j.job_id != job_id) {
            if get_json::<Job>(self.store, &format!("job:{job_id}")).await?.is_some_and(|o| o.state == "waiting" && !o.seen_in_progress) && !j.seen_in_progress {
                self.started(plane_url, job_id, runner).await?;
            }
        }
        // (Only with a runner of this control plane's: with none, it is none below.)
        let (mut on_anothers, mut ran_by, mut app_id) = (None, None, None);
        // The record that holds this runner's machine: the one its name is kept with, or, the name forgotten, the job's
        // own while it says it runs on this runner; else that job would be shown running, its cost counted on, until
        // its longest time. (A sweep that took the runner back as idle, its short job over before GitHub told of its
        // beginning; or, before 0.29.0, one that ended the machine by an ended job's copy.)
        let holding = match self.by_runner(runner).await? {
            Some(j) => Some(j),
            None => get_json::<Job>(self.store, &format!("job:{job_id}")).await?.filter(|o| (o.state.as_str(), o.runner.as_deref()) == ("running", runner)),
        };
        if let (Some(name), Some(mut j)) = (runner, holding) {
            // (Another's: its machine ran this job, its beginning maybe never told. Its row lists this job.)
            if j.job_id != job_id { (on_anothers, ran_by, app_id, j.ran) = (Some(j.for_job.unwrap_or(j.job_id)), Some(j.job_id), j.app_id, Some(job_id)) }
            // Only the machine this runner is on: a record whose machine was put back under it (a start under way, from
            // a copy read before its job began on another's runner, wrote the machine it started) holds a machine that
            // runs whatever GitHub gave it, and is not ended for this runner's job. This runner's own machine goes off
            // by itself, its one job done (#200); at a sandbox provider it is deleted (see `end_sandbox_of`).
            if j.runner.as_deref() != Some(name) {}
            // (One that keeps its job's images goes off by itself once it has: ended later only if it has not.)
            else if j.keeps && self.config.records.provider_of(&j.cloud) == "aws" {
                self.store.put_until(&format!("keeping:{}", j.job_id), (self.clock.now_ms() + KEEPING_MS).to_string(), self.clock.now_ms() + 2 * KEEPING_MS).await?;
                self.timer.wake_in(KEEPING_MS).await?;
            } else { self.stop_machine(plane_url, &j).await; }
            j.state = "done".into();
            if j.job_id == job_id {
                (j.began, j.conclusion) = (true, ev.conclusion.clone());
                // (Its beginning not told yet, as GitHub sends its events in no set order: when GitHub says it began.)
                if j.started_ms.is_none() { j.started_ms = ev.started_ms }
            }
            j.ended_ms.get_or_insert(self.clock.now_ms());
            // AWS took its spot machine back: the job it was running is run again once its run has finished (GitHub
            // runs nothing again before), on an on-demand machine. Not one that passed anyway (the notice came as
            // it ended).
            // (A run from a computer's is started again by its run, at once: see `advance_run`.)
            if j.interrupted && j.rerun.is_none() && !matches!(ev.conclusion.as_deref(), Some("success" | "skipped" | "neutral")) {
                j.state = "failed".into();
                let (lost, again) = (lost_said(self.config.records.provider_of(&j.cloud)).0, self.again_said(&j).await);
                if j.provider == "local" {
                    j.error = Some(format!("{lost}; SuperCI starts the job again by itself, {again}"));
                } else {
                    j.error = Some(format!("{lost}; SuperCI runs the job again by itself, {again}, once its run has finished (GitHub runs a job again only then)"));
                    j.rerun = Some(Rerun { job_id, run_id: ev.run_id, repo: ev.repo.clone(), name: ev.name.clone(), state: "pending".into(), at_ms: self.clock.now_ms() });
                    self.timer.wake_in(60_000).await?;
                }
            }
            self.settle(plane_url, &mut j).await;
            self.keep(&format!("job:{}", j.job_id), &j).await?;
            // (Its runner forgotten only once the job's end is kept: the same end said again finds the job by it.)
            let _ = self.store.delete(&format!("runner:{name}")).await;
            self.next_in(&j).await?;
            if j.job_id == job_id { return Ok(()); }
        }
        if let Some(mut own) = get_json::<Job>(self.store, &format!("job:{job_id}")).await? {
            // How it ended is the job's own, whichever machine ran it.
            let said_before = own.conclusion.clone();
            own.conclusion = ev.conclusion.clone().or(said_before.clone());
            own.elsewhere = runner.filter(|r| self.anothers(r).is_some()).map(str::to_string);
            // (Run by another's machine, which lists it: noted on its own record, once.)
            let listed_before = own.ran_by;
            if own.ran_by.is_none() { own.ran_by = ran_by }
            self.fail_taken_back(&mut own).await;
            // Cancelled while waiting for room: nothing was started. (Noted too, for a sweep that listed it a moment
            // ago as waiting and is about to start it from that: it stops there, see `gone_key`.)
            if own.state == "waiting" {
                // Its coming machine was given to the job whose runner took its own (`for_job`, see `started`), and it
                // still waits for room: kept waiting for that job while it is still queued, its own job over all the
                // same. (Ended here, that job would be left queued with no machine coming.)
                let kept_for = match own.for_job.filter(|t| *t != job_id) {
                    Some(t) => get_json::<Job>(self.store, &format!("job:{t}")).await?.is_some_and(|t| !t.began),
                    None => false,
                };
                if kept_for {
                    own.began = true;
                    self.keep(&format!("job:{job_id}"), &own).await?;
                    return Ok(());
                }
                if runner.is_none() { let _ = self.store.put(&gone_key(&own), self.clock.now_ms().to_string()).await; }
                // (Unless its end names a runner of this control plane's it ran on, one no longer known: it ran, done.)
                own.state = if ran_here { "done" } else { "cancelled" }.into();
                own.began = true;
                own.ended_ms = Some(self.clock.now_ms());
                self.keep(&format!("job:{job_id}"), &own).await?;
                return Ok(());
            }
            // Ended before any runner took it (cancelled), with its machine still being asked for: noted for the start
            // that is under way, which stops there or ends the machine it has just been given (see `gone_key`).
            if own.state == "launching" && runner.is_none() { let _ = self.store.put(&gone_key(&own), self.clock.now_ms().to_string()).await; }
            if own.state == "launched" && !own.seen_in_progress {
                // It ran on another job's runner: that job, still queued, is what its own machine is for now. It
                // ran nowhere (cancelled before a runner took it): its machine is kept a moment for the next job, then
                // ended by the sweep once its runner is taken back from GitHub (which refuses while it runs a job).
                // (The same event delivered again finds the runner's name forgotten: what was noted stays.)
                match on_anothers {
                    Some(waiting) => { own.over = true; own.for_job.get_or_insert(waiting); }
                    None if own.over => {}
                    None if !ran_here => self.keep_idle(&mut own).await?,
                    // (Its end names a runner of this control plane's it ran on, one no longer known: it ran, done.)
                    None if self.take_back(plane_url, &mut own).await => own.state = "done".into(),
                    None => own.state = "orphan".into(),
                }
                own.began = true;
                self.keep(&format!("job:{job_id}"), &own).await?;
                self.timer.wake_in(60_000).await?;
            } else if !own.began {
                // Its record holds a machine busy with another job's work: its own job is over all the same.
                own.began = true;
                self.keep(&format!("job:{job_id}"), &own).await?;
            } else if own.conclusion != said_before || own.ran_by != listed_before {
                self.keep(&format!("job:{job_id}"), &own).await?;
            }
        } else if ran_here {
            // Ended on a runner of this control plane's (another job's, or one no longer known) before its queued
            // event came: kept as ended
            // (that event starts nothing for it), how it ended listed by that runner's row, or by its own.
            let now = self.clock.now_ms();
            let ended = Job { job_id, run_id: ev.run_id, repo: ev.repo.clone(), state: "done".into(), at_ms: now, installation_id: ev.installation_id, label: ev.label.clone(),
                name: ev.name.clone(), workflow: ev.workflow.clone(), app_id, attempt: Some(ev.attempt).filter(|a| *a > 0), queued_ms: ev.created_ms, repo_id: ev.repo_id,
                branch: ev.branch.clone(), default_branch: ev.default_branch.clone(), public: ev.public, began: true, conclusion: ev.conclusion.clone(), started_ms: ev.started_ms,
                ended_ms: Some(now), ran_by, ..Default::default() };
            self.keep(&format!("job:{job_id}"), &ended).await?;
        } else if runner.is_none() {
            // Ended before this control plane knew of it: GitHub sends a job's events side by side, and the end of
            // one cancelled as it was queued (a newer push took its place) can arrive first. Noted, so that its
            // queued event, a moment behind, starts nothing (see `gone_key`).
            let _ = self.store.put(&gone_key(&Job { job_id, ..Default::default() }), self.clock.now_ms().to_string()).await;
        }
        Ok(())
    }

    /// Every minute while machines are up: ends machines whose runner never got a job (10 min), orphans, and machines
    /// past the job time bound (they also power themselves off).
    pub async fn alarm(&self) -> Result<()> {
        *self.cache.live.borrow_mut() = None; // (Kept or not: read anew once a minute, so nothing missed stays so.)
        match self.settled(false).await? {
            Some(config) => ControlPlane { config: &config, ..*self }.alarm_settled().await,
            None => self.alarm_settled().await,
        }
    }

    async fn alarm_settled(&self) -> Result<()> {
        let done = self.sweep().await;
        *self.cache.sweeping.borrow_mut() = None;
        done
    }

    /// The machines at AWS that had time to come up and began no job, and have ended, as AWS says now: by their ids, each
    /// with why. One request for all of an account's in a region. Where AWS does not answer, none of them: a machine that
    /// never began its job is replaced after its 8 minutes either way.
    async fn gone_at_aws(&self, plane_url: &str, kept: &[(String, Job)], now: u64) -> BTreeMap<String, String> {
        let mut quiet: BTreeMap<(&str, Option<&str>), Vec<&str>> = BTreeMap::new();
        for (_, j) in kept {
            let waited = now.saturating_sub(j.launched_ms.unwrap_or(j.at_ms));
            let asks = j.state == "launched" && !j.seen_in_progress && waited > AWS_UP_MS && self.config.records.provider_of(&j.cloud) == "aws";
            if let Some(id) = j.machine_id.as_deref().filter(|_| asks) { quiet.entry((&j.cloud, j.region.as_deref())).or_default().push(id) }
        }
        let mut gone = BTreeMap::new();
        // (As many together as one filter may name.)
        for (&(cloud, region), ids) in quiet.iter().flat_map(|(at, ids)| ids.chunks(200).map(move |some| (at, some))) {
            let Ok(Some(a)) = self.aws_connection_of(cloud).await else { continue };
            let Ok(c) = self.aws_creds(plane_url, &a).await else { continue };
            gone.extend(aws::ended_machines(self.http, region.unwrap_or(&a.region), &c, ids, now).await.unwrap_or_default());
        }
        gone
    }

    /// The sweep: each job still cared for, looked at once (see `alarm`). What it reads of the live jobs and the spend
    /// it reads once (see `Cache::sweeping`); what another request writes meanwhile, the next sweep sees.
    async fn sweep(&self) -> Result<()> {
        let now = self.clock.now_ms();
        // The store's own upkeep: what an earlier layout left is moved, a little each minute; what has passed its end
        // goes, once an hour (where the store does not remove it by itself).
        let _ = self.store.migrate(500).await;
        if self.store.put_if_absent(&format!("upkeep:{}", now / 3_600_000), now.to_string()).await.unwrap_or(false) {
            let _ = self.store.put_until(&format!("upkeep:{}", now / 3_600_000), now.to_string(), now + 2 * 3_600_000).await;
            let _ = self.store.expire(now).await;
        }
        let plane_url = get_json::<String>(self.store, "plane_url").await?.unwrap_or_default();
        let (mut active, mut waiting) = (0, 0);
        // The jobs still cared for, once the indexes are built from the jobs kept before them (a batch at a time).
        let _ = self.reindex(150).await;
        // (And the runs of jobs counted before runs were, once the indexes are there.)
        if self.indexed().await {
            let _ = self.recount_runs(150).await;
            let _ = self.minutes_by_place(300).await;
            if self.index_runs(300).await.unwrap_or(false) { let _ = self.index_runs_gap(now, 300).await; }
        }
        // The places connected that the order never had, written into it (on an update, each CI's order as it was
        // shown: see `save_connected`).
        if let Ok(connected) = self.connected_places().await { let _ = self.save_connected(&connected).await; }
        // The labels answered to, kept; and the jobs that waited for one that is back, started before the live ones are
        // read, to be counted among them (see `gone_labels`). A store that cannot list fails the upkeep here, said.
        let _ = self.keep_labels().await;
        self.labels_back(&plane_url).await?;
        let kept = self.live_jobs().await?;
        // Counts that could not be added to their day's totals when their jobs were written, added now (after the jobs
        // are read, as the labels' map below: a store that cannot list fails the upkeep there, said, not in this part).
        let _ = self.add_parked(50).await;
        // Routes that never ended (see `routes_left`).
        let _ = self.routes_left().await;
        // The labels' map, as the order and vendors' room now say (after the jobs are read: a store that cannot list
        // fails the upkeep there, said, not in this best-effort part).
        let _ = self.refresh_label_rows().await;
        *self.cache.sweeping.borrow_mut() = Some(Sweeping { jobs: kept.clone(), ..Default::default() });
        // GitHub's jobs that still wait as far as it has said (with the runners that can take them), and the jobs
        // that machines still coming are for.
        let (mut queued, mut aimed): (Vec<(String, u64, String)>, Vec<u64>) = (vec![], vec![]);
        for (_, j) in &kept {
            if !j.provider.is_empty() { continue }
            if ["launching", "launched"].contains(&j.state.as_str()) && !j.seen_in_progress { aimed.push(j.for_job.unwrap_or(j.job_id)) }
            if queued_still(j, now) && ["launching", "launched", "running", "done"].contains(&j.state.as_str()) { queued.push((self.runners_of(j), j.job_id, j.repo.clone())) }
        }
        let (mut unsure, mut waits): (Vec<Job>, Vec<(String, bool)>) = (vec![], vec![]);
        // Jobs GitHub holds are asked after a few at a time, in turn (see `HELD_ASKED`).
        let (held, mut nth) = (kept.iter().filter(|(_, j)| j.state == "waiting" && j.held_by_github).count(), 0);
        let first = (now / 60_000) as usize * HELD_ASKED % held.max(1);
        // The machines at AWS that had time to come up and began nothing, and are gone already.
        let ended = self.gone_at_aws(&plane_url, &kept, now).await;
        // (One that cannot be looked at ends the look at the rest, but not the starts of the jobs that wait.)
        let looked: Result<()> = async {
        for (key, mut j) in kept {
            // Nothing more to do for it (time has passed since it was written): no longer among the live ones.
            if self.indexed().await && !needs_care(&j, now) {
                self.store.delete(&format!("live:{}", key.trim_start_matches("job:"))).await?;
                if let Some(live) = self.cache.live.borrow_mut().as_mut() { live.retain(|(k, _)| *k != key) }
                continue
            }
            // Waiting for room: tried again once the others were looked at (what ended made room), see `start_waiting`.
            if j.state == "waiting" {
                let asks = held <= HELD_ASKED || (nth + held - first) % held.max(1) < HELD_ASKED;
                nth += usize::from(j.held_by_github);
                waits.push((key, asks));
                continue
            }
            // A machine still coming, or up with nothing begun: as its record stands now, not as it was listed. (The jobs
            // before it were each asked about: a job may have begun on this machine meanwhile, whose record holds it
            // now, and another be coming in its place, see `started`.)
            if ["launching", "launched"].contains(&j.state.as_str()) { j = get_json::<Job>(self.store, &key).await?.unwrap_or(j) }
            // A start cut off midway (the runtime stopped while it waited on a cloud): placed again, twice at most.
            if j.state == "launching" {
                if now.saturating_sub(j.launched_ms.unwrap_or(j.at_ms)) < 120_000 { active += 1; continue }
                self.stop_machine(&plane_url, &j).await;
                if j.retries >= 2 {
                    j.state = "failed".into();
                    j.error = Some("its machine's start was cut off, three times".into());
                    j.ended_ms.get_or_insert(now);
                    self.keep(&key, &j).await?;
                } else {
                    j.retries += 1;
                    j.launched_ms = Some(now);
                    self.again(&plane_url, &key, &mut j, "its machine's start was cut off; trying again").await?;
                    active += 1;
                }
                continue;
            }
            // A job whose spot machine AWS took back: run again once its run has finished.
            if let Some(r) = j.rerun.clone().filter(|r| r.state == "pending") {
                if if j.on_gitea() { self.gitea_run_again(&mut j, r, now).await } else { self.run_again(&mut j, r, now).await } { self.keep(&key, &j).await? } else { active += 1 }
                continue;
            }
            // A job nothing here can run, whose run at Gitea is cancelled once the others of it are over.
            if let (Some(why), true) = (j.fail_pending.clone(), j.on_gitea()) { if self.gitea_given_up(&mut j, &why, now).await { active += 1 } continue }
            // A failed job GitHub still has queued, its failing runner not started yet: tried again, for half an hour.
            if let (Some(why), false) = (j.fail_pending.clone(), j.on_gitlab()) {
                if now.saturating_sub(j.ended_ms.unwrap_or(j.at_ms)) > 30 * 60_000 { j.fail_pending = None; self.keep(&key, &j).await?; continue }
                let queued = match self.github_for(&j).await {
                    Some((app, t)) => github::job_status(self.http, &app.api(), &t, &j.repo, j.job_id).await.map(|s| s == "queued").unwrap_or(true),
                    _ => false,
                };
                if queued { self.fail_fast(&plane_url, &mut j, &why).await; active += 1 } else { j.fail_pending = None; self.keep(&key, &j).await? }
                continue;
            }
            // A machine that is over, how its own job ended never told: GitHub is asked (see `over_untold`).
            if j.provider.is_empty() && over(&j) && j.conclusion.is_none() && j.ran_by.is_none() && j.at_ms + OVER_ASKED_MS <= now && before(now, j.ended_ms.unwrap_or(j.at_ms) + LIVE_AFTER_MS) { unsure.push(j.clone()) }
            // An AWS machine that ended a while ago: what it sent, once CloudWatch has counted it, added to its cost.
            if self.config.records.provider_of(&j.cloud) == "aws" && j.cost_from.is_some() && j.sent_gb.is_none() && j.ended_ms.is_some_and(|e| now > e + 12 * 60_000 && before(now, e + 2 * 86_400_000)) {
                if self.settle_sent(&plane_url, &mut j).await { self.keep(&key, &j).await?; }
                continue;
            }
            if !["launched", "running", "orphan"].contains(&j.state.as_str()) { continue; }
            // On one of your own computers: one that did not run it (not taken in time, or ended), or stopped answering, before its
            // job began: placed again, that runner last. Lost while it ran its job: run again once its run has
            // finished, as a spot machine taken back (see `completed`), and the computer told to stop it if it comes back.
            if self.config.records.provider_of(&j.cloud) == crate::hosts::PROVIDER {
                let standing = crate::hosts::standing(self.store, now, j.machine_id.as_deref().unwrap_or_default()).await?;
                if standing != crate::hosts::Standing::Fine && !j.seen_in_progress {
                    self.stop_machine(&plane_url, &j).await;
                    let why = if standing == crate::hosts::Standing::Lost { "its computer stopped answering" } else { "its computer did not run it" };
                    let runner = j.cloud.clone();
                    // Three times (where this runner is the only one, it is placed there again each time): failed, with
                    // why, and failed on GitHub (or GitLab) too while it still waits there, rather than queued for a day.
                    if j.retries >= 2 {
                        self.withdraw_runner(&j).await;
                        let failed = format!("{runner}: {why}, three times");
                        (j.state, j.error) = ("failed".into(), Some(failed.clone()));
                        j.ended_ms.get_or_insert(now);
                        self.keep(&key, &j).await?;
                        let waits = j.on_gitlab() || j.on_gitea() || match self.github_for(&j).await {
                            Some((app, t)) => github::job_state(self.http, &app.api(), &t, &j.repo, j.job_id).await.is_ok_and(|(status, _)| status == "queued"),
                            None => false,
                        };
                        if waits && j.for_job.is_none() { self.fail_fast(&plane_url, &mut j, &failed).await }
                        continue;
                    }
                    j.retries += 1;
                    // (Its start cleared what failed it before: this runner is the one.)
                    j.failed_at.push(j.cloud.clone());
                    self.again(&plane_url, &key, &mut j, &format!("{runner}: {why}; placed again")).await?;
                    active += 1;
                    continue;
                }
                // (GitHub notices a runner that is gone by itself; a run from a computer has only this control plane to: over
                // now, and started again by its run, as a preempted Function's. One its computer ended, or has no more since
                // it was started again, too: but not at its longest time, which is said below; nor cancelled with its run,
                // whose runner may end with its machine and no word of the job: its run ends that one, see `cancel_by`.)
                let local = j.provider == "local";
                let in_time = now.saturating_sub(j.launched_ms.unwrap_or(j.at_ms)) < self.machine_minutes(&j.cloud, &j.queue) as u64 * 60_000;
                let gone = standing == crate::hosts::Standing::Lost || (local && in_time && standing == crate::hosts::Standing::NotRun);
                if gone && !j.interrupted && !self.told_to_end(&j).await? {
                    self.stop_machine(&plane_url, &j).await;
                    j.interrupted = true;
                    if local {
                        let (lost, again) = lost_said(crate::hosts::PROVIDER);
                        let lost = if standing == crate::hosts::Standing::Lost { lost } else { "its computer does not run it any more" };
                        j.state = "failed".into();
                        j.error = Some(format!("{lost}; SuperCI starts the job again by itself, {again}"));
                        j.ended_ms.get_or_insert(now);
                    }
                    self.keep(&key, &j).await?;
                    // (Its run is moved on below.)
                    if local { continue }
                }
            }
            // A machine that never began its job (a container that did not start, a spot machine that did not boot):
            // placed again, twice at most, then the job fails with why (GitHub would otherwise keep it queued for a day).
            if j.state == "launched" && !j.seen_in_progress {
                let age = now.saturating_sub(j.launched_ms.unwrap_or(j.at_ms));
                let (wait, up_by) = if self.config.records.provider_of(&j.cloud) == "aws" { (8 * 60_000, AWS_UP_MS) } else { (3 * 60_000, 60_000) };
                // (One AWS says is gone is waited for no longer.)
                let dead = j.machine_id.as_ref().and_then(|id| ended.get(id));
                let late = before(wait, age) || dead.is_some();
                // (Its own job took the machine kept of a cancelled one, see `IDLE_KEPT_MS`: this one is for nobody, and
                // is asked about as soon as that long has gone by.)
                let spare = match j.for_job { Some(t) => get_json::<Job>(self.store, &format!("job:{t}")).await?.is_some_and(|t| t.idle_since.is_some()), None => false };
                let up_by = if spare { IDLE_KEPT_MS } else { up_by };
                if spare && age <= up_by { self.timer.wake_in(up_by + 1_000 - age).await? }
                // Once it has had time to come up and has begun nothing, GitHub is asked at every sweep whether the
                // job it is for still waits (one request): a machine nobody waits for is ended then, not minutes later.
                // (At once, when its job is known to have ended before any runner took it and the start missed the note.)
                let told_gone = self.store.get(&gone_key(&j)).await.ok().flatten().is_some();
                // (Its runner is taken back from GitHub, which refuses while it runs a job, and the machine ended: the
                // job is cancelled, as when the note is seen in time. Refused: as any machine nobody waits for, below.)
                if told_gone && j.for_job.is_none() && self.take_back(&plane_url, &mut j).await {
                    let _ = self.store.delete(&gone_key(&j)).await;
                    j.began = true;
                    self.keep(&key, &j).await?;
                    continue;
                }
                if late || told_gone || (age > up_by && j.provider.is_empty()) {
                    let place = cloud_name(&j.cloud).to_string();
                    // The job its machine is for: its own, or the one whose runner took its own (still queued, then, with
                    // no machine coming but this one).
                    let wanted = j.for_job.unwrap_or(j.job_id);
                    // Its own job ran on another job's runner, or is over: nothing of it failed here.
                    let elsewhere = j.over || j.for_job.is_some() || j.began;
                    // Only while GitHub still has the job queued (another runner may have taken it, or it was
                    // cancelled, and the event never came).
                    let (mut gone, mut on_runner) = ((j.failed_fast || j.over) && j.for_job.is_none(), None);
                    // (And whether it answered that the job still waits: not known, when it could not be asked.)
                    let mut waits_there = false;
                    // (Or that it holds its own job back from every runner, for now: see `github::held`.)
                    let mut held_there = false;
                    // (A GitHub job's App and token, asked for once.)
                    let github = if j.provider.is_empty() { self.github_for(&j).await } else { None };
                    if !gone && j.on_gitea() {
                        // (Gitea not answering: not known, and nothing said of the job for it.)
                        let stands = self.gitea_settle(&j, &plane_url).await.unwrap_or(gitea_jobs::Stands::Unknown);
                        if stands == gitea_jobs::Stands::Settled { active += 1; continue }
                        (gone, waits_there) = (stands == gitea_jobs::Stands::Gone, stands == gitea_jobs::Stands::Waits);
                    } else if !gone && j.on_gitlab() {
                        // GitLab has it on this machine's runner (the events that said so never came): as if told.
                        if self.gitlab_settle(&key, &mut j, now).await { if j.state == "running" { active += 1 } continue }
                        let status = match (self.gitlab_of(&j), j.project_id) { (Some(gl), Some(p)) => gitlab::job(self.http, gl, p, wanted).await.ok().map(|(_, s)| s), _ => None };
                        (gone, waits_there) = (status.as_deref().is_some_and(|s| s != "pending"), status.as_deref() == Some("pending"));
                    } else if !gone {
                        if let Some((app, t)) = &github {
                            if let Ok((status, runner)) = github::job_state(self.http, &app.api(), &t, &j.repo, wanted).await {
                                held_there = github::held(&status) && j.for_job.is_none();
                                (gone, on_runner, waits_there) = (status != "queued" && !held_there, runner, status == "queued");
                            }
                        }
                    }
                    // GitHub holds its job back from every runner (an approval to give, a timer to run out): nothing
                    // can take it, and the hold can last hours. Its machine is ended and the job waits with none, not
                    // failed: the sweep asks GitHub again each time, and the queued event GitHub sends once it lets the
                    // job go wakes it (see `launch`). Not counted as a machine that did not start.
                    if held_there {
                        self.release_held(&plane_url, &key, j, &github).await?;
                        active += 1;
                        continue;
                    }
                    if gone && j.provider.is_empty() {
                        // GitHub has that job on this very machine (the event that said so never came): begun, as if told.
                        if on_runner.is_some() && on_runner == j.runner {
                            self.started(&plane_url, wanted, j.runner.as_deref()).await?;
                            active += 1;
                            continue;
                        }
                        // On another runner of this control plane's (that event not come yet, or lost): begun there, as
                        // if told, so that runner's machine is known busy and this one is for that runner's job now.
                        if let Some(there) = on_runner.as_deref() {
                            // (Unless that runner's record has it already.)
                            if self.by_runner(Some(there)).await?.is_some_and(|r| if r.job_id == wanted { !r.seen_in_progress } else { r.ran != Some(wanted) }) {
                                self.started(&plane_url, wanted, Some(there)).await?;
                                active += 1;
                                continue;
                            }
                        }
                        // Its runner is busy all the same (what said so was lost): the machine is running a job.
                        let busy = match (&github, j.runner_id) {
                            (Some((app, t)), Some(id)) => github::runner_busy(self.http, &app.api(), &t, &Self::owner_of(app), &j.repo, id).await,
                            _ => Ok(false),
                        };
                        if busy.is_err() && !late { active += 1; continue }
                        if busy == Ok(true) {
                            (j.seen_in_progress, j.for_job) = (true, None);
                            j.state = "running".into();
                            j.started_ms.get_or_insert(now);
                            self.keep_of_machine(&key, &j).await?;
                            active += 1;
                            continue;
                        }
                        // The job it was for waits no more. Another that still waits with no machine coming for it
                        // (GitHub gives a job to any runner with its label, and three jobs can pass theirs around)
                        // gets this one.
                        queued.retain(|(_, id, _)| *id != wanted);
                        if wanted == j.job_id { j.began = true }
                        let mine = self.runners_of(&j);
                        // The newest first, and GitHub is asked of each (three at most): what was told can be stale.
                        let mut others: Vec<(u64, String)> = queued.iter().filter(|(runners, id, _)| *runners == mine && !aimed.contains(id)).map(|(_, id, repo)| (*id, repo.clone())).collect();
                        others.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                        let mut next = None;
                        for (id, repo) in others.into_iter().take(3) {
                            let Some((app, t)) = &github else { break };
                            match github::job_status(self.http, &app.api(), &t, &repo, id).await {
                                Ok(status) if status == "queued" => { next = Some(id); break }
                                Ok(_) => {
                                    queued.retain(|(_, q, _)| *q != id);
                                    if let Some(mut other) = get_json::<Job>(self.store, &format!("job:{id}")).await? { other.began = true; self.keep(&format!("job:{id}"), &other).await? }
                                }
                                Err(_) => {}
                            }
                        }
                        if let Some(next) = next {
                            aimed.push(next);
                            j.for_job = Some(next).filter(|n| *n != j.job_id);
                            gone = false;
                            if !late {
                                self.keep_of_machine(&key, &j).await?;
                                active += 1;
                                continue;
                            }
                        }
                    }
                    if gone {
                        // (Its runner taken back first: refused, GitHub has just given it a job, and it runs that.)
                        match self.let_go(&mut j).await {
                            Ok(false) => {
                                (j.seen_in_progress, j.for_job) = (true, None);
                                j.state = "running".into();
                                j.started_ms.get_or_insert(now);
                                self.keep_of_machine(&key, &j).await?;
                                active += 1;
                                continue;
                            }
                            Err(_) if !late => { active += 1; continue }
                            _ => {}
                        }
                        self.stop_machine(&plane_url, &j).await;
                        self.withdraw_runner(&j).await;
                        // Else its machine began nothing and its job waits no more (taken elsewhere or cancelled, untold).
                        // (GitHub naming the runner it ran on, it ran: how it ended comes with its end.)
                        j.state = if elsewhere || on_runner.is_some() { "done" } else { "swept" }.into();
                        j.for_job = None;
                        j.ended_ms.get_or_insert(now);
                        self.settle(&plane_url, &mut j).await;
                        self.keep_of_machine(&key, &j).await?;
                        continue;
                    }
                    if late {
                        // A workflow_dispatch may sit in GitHub's queue longer than the ordinary startup
                        // timeout. Preserve the runner until that dispatch ends or its one-use config expires.
                        if let Some(run) = j.carrier_run_id.filter(|_| age < label_rows::CARRIER_KEPT_MS) {
                            // A local run has no GitHub job. Look up the installation used for dispatch
                            // only when we need to check its carrier, never to query the local job id.
                            let finished = match self.app_for(&j.repo).await.ok() {
                                Some((app, t)) => github::carrier_finished(self.http, &app.api(), &t, &j.repo, run).await,
                                None => false,
                            };
                            if !finished { active += 1; continue }
                        }
                        // Its machine came up and its runner waits, and GitHub still has the job queued: GitHub has not
                        // handed the job out (as when its Actions are degraded), and another machine would wait the
                        // same. The machine is ended (it is paid while it waits) and the job held, with no machine,
                        // for `HELD_MS`; then one is started again. Not counted as a machine that did not start.
                        // (Its runner taken back from GitHub first, here and below: refused, it runs a job after all,
                        // one whose beginning was not told yet. Its machine is left to that job, and the job it is for
                        // waits for its events, as for any runner another job took.)
                        let given = |taken: Result<bool>| match taken { Ok(false) => true, Err(_) => age < 2 * wait, Ok(true) => false };
                        // (Nor is a runner whose machine is gone waiting, whatever GitHub still says of it.)
                        if dead.is_none() && waits_there && j.provider.is_empty() && j.for_job.is_none() && self.runner_waits(&j, &github).await {
                            if given(self.let_go(&mut j).await) { active += 1; continue }
                            self.stop_machine(&plane_url, &j).await;
                            j.held_until_ms = Some(now + HELD_MS);
                            self.unplace(&key, &mut j, &format!("GitHub had not handed this job to its runner {} minutes after its machine was started, though the runner was ready for it (GitHub may be slow to hand out jobs); a machine is started again in {} minutes",
                                age / 60_000, HELD_MS / 60_000)).await?;
                            active += 1;
                            continue;
                        }
                        if given(self.let_go(&mut j).await) { active += 1; continue }
                        self.stop_machine(&plane_url, &j).await;
                        // (Three machines that did not come up took 24 minutes. Those that are gone are known in two each:
                        // six of them, so that trouble at AWS that passes in some minutes fails no job it did not before.)
                        if j.retries >= if dead.is_some() { 5 } else { 2 } {
                            self.withdraw_runner(&j).await;
                            j.state = "failed".into();
                            let why = match dead {
                                Some(said) => format!("its machines at {place} were gone before they began it, six times ({place} says: {said})"),
                                None => format!("{place} did not start a machine for it, three times"),
                            };
                            j.error = Some(why.clone());
                            j.ended_ms.get_or_insert(now);
                            self.keep(&key, &j).await?;
                            // GitHub (or GitLab) still has it queued, and no machine is coming for it: failed there
                            // too, saying why, rather than left queued for a day.
                            if waits_there && j.for_job.is_none() { self.fail_fast(&plane_url, &mut j, &why).await }
                        } else {
                            j.retries += 1;
                            let why = match dead {
                                Some(said) => format!("its machine at {place} was gone before it began the job ({place} says: {said}); trying again"),
                                None => format!("{place} did not start its machine; trying again"),
                            };
                            self.again(&plane_url, &key, &mut j, &why).await?;
                            if j.state == "waiting" { waiting += 1 } else { active += 1 }
                        }
                        continue;
                    }
                }
            }
            // Its machine's age (a job may have waited long for room before it got one).
            let age = now.saturating_sub(j.launched_ms.unwrap_or(j.at_ms));
            let longest = self.machine_minutes(&j.cloud, &j.queue) as u64;
            let past = before((longest + 5) * 60_000, age);
            // (Kept a moment for the next job: not yet.)
            let kept = j.idle_since.map_or(0, |at| (at + IDLE_KEPT_MS).saturating_sub(now));
            if j.state == "orphan" && kept > 0 {
                self.timer.wake_in(kept).await?;
                active += 1;
                continue;
            }
            // (As it stands now, not as it was listed a moment ago: this very sweep may have found that it took a job.)
            if j.state == "orphan" && j.idle_since.is_some() {
                match get_json::<Job>(self.store, &key).await? { Some(fresh) if fresh.state == "orphan" => j = fresh, _ => { active += 1; continue } }
            }
            let stale = j.state == "orphan" || (!j.seen_in_progress && age > 10 * 60_000) || past;
            if !stale {
                if j.state == "running" && j.provider.is_empty() && j.started_ms.is_some_and(|at| at + OVER_ASKED_MS <= now) { unsure.push(j) }
                active += 1;
                continue;
            }
            // (One not past its time has its runner taken back first, as above: refused, it has just been given a job.)
            if !past && self.let_go(&mut j).await == Ok(false) {
                (j.seen_in_progress, j.for_job) = (true, None);
                j.state = "running".into();
                j.started_ms.get_or_insert(now);
                self.keep_of_machine(&key, &j).await?;
                active += 1;
                continue;
            }
            self.stop_machine(&plane_url, &j).await;
            self.withdraw_runner(&j).await;
            // (Said, when it is known: a job that ran past its longest time.)
            if j.state != "orphan" && past && j.error.is_none() {
                j.error = Some(format!("it ran past its longest time ({}), and its machine was ended", match (longest / 60, longest % 60) { (1, 0) => "1 hour".to_string(), (h, 0) => format!("{h} hours"), _ => format!("{longest} minutes") }));
            }
            // (Its job cancelled, not one whose machine began nothing.)
            j.state = if j.state == "orphan" && j.idle_since.is_some() { "cancelled" } else { "swept" }.into();
            j.ended_ms.get_or_insert(now);
            self.settle(&plane_url, &mut j).await;
            self.keep(&key, &j).await?;
        }
        Ok(())
        }.await;
        let started = self.start_waiting(&plane_url, waits).await;
        looked?;
        let (still_waiting, cared) = started?;
        (waiting, active) = (waiting + still_waiting, active + cared);
        let (left_waiting, left_active) = self.left_without(&plane_url, now).await?;
        (waiting, active) = (waiting + left_waiting, active + left_active);
        self.sweep_gitlab_runners(now).await?;
        self.sweep_gitea_runners(now).await?;
        for (s, k) in &self.config.sandbox_keys { self.sweep_sandboxes(now, *s, k).await? }
        // Notes that only matter for a while: spot interruptions (counted for the pause), jobs asked to run again and
        // not arrived.
        let mut notes = [("spot:interrupted:", SPOT_PAUSE.1 + SPOT_PAUSE.2), ("rerun:", 86_400_000), ("rerun-asked:", 7 * 86_400_000), ("gone:", 3_600_000), (PREEMPTED, PREEMPTED_KEPT_MS), (PREEMPTED_RERUN, PREEMPTED_KEPT_MS)].into_iter();
        loop {
            let Some((prefix, keep)) = notes.next() else { break };
            for (k, v) in self.store.list(prefix).await? { if v.trim_matches('"').parse::<u64>().is_ok_and(|at| now.saturating_sub(at) > keep) { self.store.delete(&k).await? } }
        }
        // A launch template left behind by a request for many spot pools (it could not be removed at the time):
        // removed now; given up on after a day.
        // (Each account's, its connection gone or not: given up on after a day all the same.)
        // (The first account's always; then each further one's, as long as there are any.)
        let mut further = self.config.records.accounts.iter().filter(|a| a.provider == "aws").map(|a| a.name.clone());
        let (mut left, mut account) = (vec![], "aws".to_string());
        loop {
            let notes = aws_notes(&account);
            for (k, at) in self.store.list(&format!("{notes}template:")).await? { left.push((account.clone(), notes.clone(), k, at)) }
            match further.next() { Some(next) => account = next, None => break }
        }
        for (account, notes, k, at) in left {
            let mut parts = k.trim_start_matches(&format!("{notes}template:")).splitn(2, ':');
            let (Some(region), Some(name)) = (parts.next(), parts.next()) else { continue };
            // (Not one of a moment ago: its removal may be on its way.)
            if at.parse::<u64>().is_ok_and(|at| before(now.saturating_sub(at), 30_000)) { continue }
            let connection = if account == "aws" { self.aws_connection().await } else { get_json::<AwsConnection>(self.store, &format!("aws:connection:{account}")).await };
            let removed = match connection { Ok(Some(a)) => match self.aws_creds(&plane_url, &a).await { Ok(c) => aws::delete_template(self.http, region, &c, name, now).await, Err(e) => Err(e) }, _ => Err("no AWS".into()) };
            if removed.is_ok() || at.parse::<u64>().is_ok_and(|at| now.saturating_sub(at) > 86_400_000) { self.store.delete(&k).await? }
        }
        // Runs from a computer with jobs still going: moved on (a job whose machine never came has ended).
        for (k, v) in self.store.list("run:").await? {
            let run: serde_json::Value = serde_json::from_str(&v).unwrap_or_default();
            if run["jobs"].as_array().is_some_and(|j| j.iter().any(|j| j["state"] != "done")) {
                if let Ok(id) = k.trim_start_matches("run:").parse::<u64>() { let _ = self.advance_run(&plane_url, id).await; }
            }
        }
        // What a run from a computer kept (its jobs' messages, lines, logs, working tree): gone after a day.
        for (k, v) in self.store.list("run:").await? {
            let run: serde_json::Value = serde_json::from_str(&v).unwrap_or_default();
            if run["at_ms"].as_u64().is_some_and(|at| now.saturating_sub(at) < 86_400_000) { continue }
            for token in run["jobs"].as_array().into_iter().flatten().filter_map(|j| j["token"].as_str()) {
                let mut kinds = [format!("rline:{token}:"), format!("rlog:{token}:")].into_iter();
                loop {
                    let Some(prefix) = kinds.next() else { break };
                    for (k, v) in self.store.list(&prefix).await? {
                        // (A log kept in the bucket goes from there too.)
                        if let Some(region) = v.trim_matches('"').strip_prefix("s3:") {
                            if let Some((_, creds)) = self.tree_bucket(&plane_url, now).await.ok().flatten() {
                                let (n, seq) = { let mut p = k.rsplit(':'); let seq = p.next().unwrap_or_default().to_string(); (p.next().unwrap_or_default().to_string(), seq) };
                                let _ = aws::s3(self.http, "DELETE", &aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, &format!("runs/{token}/log-{n}-{seq}")), region, &creds, vec![], &[], now).await;
                            }
                        }
                        self.store.delete(&k).await?
                    }
                }
                self.store.delete(&format!("rjob:{token}")).await?;
            }
            self.store.delete(&k).await?;
        }
        for (k, at) in self.store.list("rtree-at:").await? {
            if at.trim_matches('"').parse::<u64>().is_ok_and(|at| now.saturating_sub(at) < 86_400_000) { continue }
            self.forget_tree(&plane_url, k.trim_start_matches("rtree-at:")).await?;
        }
        // The cache: what goes (over a repository's limit, unused for a week, never finished), once an hour.
        if let Err(e) = self.sweep_cache(&plane_url, now).await { let _ = self.store.put("cache-sweep-error", e).await; }
        // The layer store: what the converter made, and once an hour what goes.
        if let Err(e) = self.sweep_layers(&plane_url, now).await { let _ = self.store.put("layers-sweep-error", e).await; }
        // Machines that kept their jobs' images and are still there a while after: ended now.
        for (k, v) in self.store.list("keeping:").await.unwrap_or_default() {
            if v.parse::<u64>().is_ok_and(|due| before(now, due)) { continue }
            if let Some(j) = get_json::<Job>(self.store, &format!("job:{}", k.trim_start_matches("keeping:"))).await.ok().flatten() { self.stop_machine(&plane_url, &j).await; }
            let _ = self.store.delete(&k).await;
        }
        let more = self.redeliver_failed().await;
        self.over_untold(&plane_url, unsure, now).await;
        self.untold_gitlab(&plane_url, now).await;
        self.untold_gitea(&plane_url, now).await;
        let moved_lately = self.untold(&plane_url, now).await;
        // Every 20 seconds while jobs wait for room; every minute while machines are up, events are still to be asked for
        // again, or just after a move here; every five otherwise (redeliveries, jobs not told of).
        self.timer.wake_in(if waiting > 0 { 20_000 } else if active > 0 || moved_lately || more { 60_000 } else { 300_000 }).await?;
        Ok(())
    }

    /// Has the jobs that wait tried again, some side by side (`STARTS_AT_ONCE`), the oldest placed first. How many wait
    /// on, and for how many something is to come. (`waits`: each job's record, and whether GitHub is asked after it this
    /// time, should it hold it.) Until the last start is over: one a provider keeps waiting (a machine that does not come
    /// up is given a minute) keeps no other job from a machine. After ten seconds another is started beside it, and what
    /// has room meanwhile is started here, as no other sweep runs beside this one.
    async fn start_waiting(&self, plane_url: &str, waits: Vec<(String, bool)>) -> Result<(usize, usize)> {
        let (mut came, mut failed) = (BTreeMap::<String, Looked>::new(), Ok(()));
        // (Those put off come after all others, once what AWS says to the one that asks for the same is known.)
        let (mut line, mut put_off): (VecDeque<(String, bool, bool)>, Vec<_>) = (waits.into_iter().map(|(key, asks)| (key, asks, true)).collect(), vec![]);
        // Those being started; the ones among them that take long; and the last one's word that it is placed.
        let (mut going, mut slow, mut last) = (HashSet::<String>::new(), HashSet::<String>::new(), None);
        let (takes_long, mut long) = mpsc::unbounded::<String>();
        let mut tries = FuturesUnordered::new();
        let began = self.clock.now_ms();
        loop {
            let unanswered = self.cache.sweeping.borrow().as_ref().is_some_and(|s| s.asked.values().any(|key| going.contains(key)));
            if line.is_empty() && going.len() == slow.len() && !unanswered { line.extend(std::mem::take(&mut put_off).into_iter().map(|(key, asks)| (key, asks, false))) }
            while going.len() - slow.len() < STARTS_AT_ONCE {
                let Some((key, asks, puts_off)) = line.pop_front() else { break };
                going.insert(key.clone());
                let (placed, next) = oneshot::channel();
                let (before, at, takes_long) = (last.replace(next), Line { placed: Some(placed), puts_off, put_off: false }, takes_long.clone());
                tries.push(async move {
                    let looked = async {
                        if let Some(before) = before { let _ = before.await; }
                        self.try_waiting(plane_url, self.clock.now_ms(), &key, asks, at).await
                    };
                    let looked = match select(pin!(looked), pin!(self.passed(TAKES_LONG_MS))).await {
                        Either::Left((looked, _)) => looked,
                        Either::Right(((), looked)) => { let _ = takes_long.unbounded_send(key.clone()); looked.await }
                    };
                    (key, asks, looked)
                });
            }
            if going.is_empty() { break }
            let all_begun = line.is_empty();
            let more = pin!(async { if all_begun { self.passed(LOOKS_AGAIN_MS).await } else { std::future::pending().await } });
            match select(tries.next(), select(long.next(), more)).await {
                Either::Left((tried, _)) => {
                    let (key, asks, looked) = tried.expect("one is going");
                    going.remove(&key);
                    slow.remove(&key);
                    match looked {
                        Ok(Looked::PutOff) => put_off.push((key, asks)),
                        Ok(looked) => { came.insert(key, looked); }
                        // (The others are tried all the same.)
                        Err(e) => failed = failed.and(Err(e)),
                    }
                }
                Either::Right((Either::Left((key, _)), _)) => { slow.extend(key.filter(|k| going.contains(k))); }
                Either::Right((Either::Right(_), _)) => {
                    if before(self.clock.now_ms(), began + LOOKS_AGAIN_FOR_MS) && self.timer.woken().await {
                        // (Not known now: the next sweep looks.)
                        if let Ok(now) = self.waiting_now(&going).await { (line, put_off) = (now, vec![]) }
                    }
                }
            }
        }
        let count = |of: fn(&Looked) -> bool| came.values().filter(|l| of(l)).count();
        failed.map(|()| (count(|l| matches!(l, Looked::Waits)), count(|l| matches!(l, Looked::Cared))))
    }

    /// Over once `ms` have passed; never where the runtime cannot wait (its `pause` is over at once).
    async fn passed(&self, ms: u64) {
        let from = self.clock.now_ms();
        self.timer.pause(ms).await;
        // (Half of it is enough: the two clocks may differ a little.)
        if before(self.clock.now_ms(), from + ms / 2) { std::future::pending().await }
    }

    /// The jobs that wait now, for a sweep still going (but those it is starting): read again, as what other requests wrote
    /// since it began, jobs that ended among them, made room it does not know of.
    async fn waiting_now(&self, going: &HashSet<String>) -> Result<VecDeque<(String, bool, bool)>> {
        let read = self.read_live().await?;
        let mut sweeping = self.cache.sweeping.borrow_mut();
        let Sweeping { jobs: known, asked: known_asked, .. } = std::mem::take(&mut *sweeping).unwrap_or_default();
        // (One this sweep wrote while the others were read stands as it wrote it.)
        let jobs: Vec<(String, Job)> = read.into_iter().map(|(k, j)| match known.iter().find(|(known, _)| *known == k) { Some((_, mine)) if mine.rev.get() > j.rev.get() => (k, mine.clone()), _ => (k, j) }).collect();
        let line = jobs.iter().filter(|(k, j)| j.state == "waiting" && !going.contains(k)).map(|(k, _)| (k.clone(), false, true)).collect();
        // (What is being asked for one of those started now, still so.)
        let asked = known_asked.into_iter().filter(|(_, key)| going.contains(key)).collect();
        *sweeping = Some(Sweeping { jobs, asked, ..Default::default() });
        Ok(line)
    }

    /// A waiting job tried again (GitHub keeps a job queued for up to a day). As it stands now, not as it was listed a
    /// moment ago: it may have been cancelled, or started by another request, since.
    async fn try_waiting(&self, plane_url: &str, now: u64, key: &str, asks: bool, mut line: Line) -> Result<Looked> {
        let Some(mut j) = get_json::<Job>(self.store, key).await?.filter(|j| j.state == "waiting") else { return Ok(Looked::Over) };
        if now.saturating_sub(j.at_ms) > 24 * 3_600_000 {
            j.state = "failed".into();
            j.error = Some(if j.held_by_github { "waited a day for GitHub to queue it" } else if j.runner_group.is_some() { "waited a day for the runner group to include its repository" } else { "waited a day for room" }.into());
            self.keep(key, &j).await?;
            return Ok(Looked::Over)
        }
        // Held while GitHub holds the job itself (see `held_by_github`): a machine only once GitHub queues it.
        // Begun on another job's runner or ended meanwhile, the events that said so lost: over here too.
        if j.held_by_github {
            if !asks && self.store.get(&let_go_key(j.job_id)).await?.is_none() { return Ok(Looked::Cared) }
            let status = match self.github_for(&j).await {
                Some((app, t)) => github::job_status(self.http, &app.api(), &t, &j.repo, j.job_id).await.ok(),
                None => None,
            };
            match status.as_deref() {
                // (Its hold cleared only over the record as read before GitHub was asked: a runner event that
                // began the job meanwhile wrote what stands, and no machine is started over it.)
                Some("queued") => {
                    // (Its wait for a machine begins now, however long GitHub held it.)
                    (j.held_by_github, j.queued_ms) = (false, Some(now));
                    if !self.keep_unchanged(key, &j).await? { return Ok(Looked::Cared) }
                }
                Some(s) if github::held(s) => { return Ok(Looked::Cared) }
                Some(s) => {
                    j.state = if s == "in_progress" { "done" } else { "cancelled" }.into();
                    (j.began, j.held_by_github) = (true, false);
                    j.ended_ms.get_or_insert(now);
                    // (Only over the record as read before GitHub was asked: a runner event that began the job
                    // meanwhile wrote what stands, and its machine with it.)
                    self.keep_unchanged(key, &j).await?;
                    return Ok(Looked::Over)
                }
                None => { return Ok(Looked::Cared) }
            }
        }
        // Held after GitHub kept it from a runner that waited for it: no machine yet (see `HELD_MS`).
        if let Some(t) = j.held_until_ms.filter(|t| before(now, *t)) { self.timer.wake_in(t - now).await?; return Ok(Looked::Cared) }
        j.held_until_ms = None;
        self.start_in(plane_url, &mut j, &mut line).await?;
        Ok(if line.put_off { Looked::PutOff } else if j.state == "waiting" { Looked::Waits } else { Looked::Over })
    }

    /// GitHub's jobs left with no machine: each one's own ran another job and is over, and none is coming for it. GitHub
    /// gives a job to any runner with its label, so jobs pass their machines around, and it tells of jobs it still holds
    /// back (a matrix's `max-parallel`): by the time one is let go, the machine meant for it can have run another. Each
    /// gets one again, once GitHub says that it still waits; before, it was left queued until GitHub gave it up, a day
    /// later. How many wait for room now, and how many have a machine coming.
    async fn left_without(&self, plane_url: &str, now: u64) -> Result<(usize, usize)> {
        // (The sweep's own list, with what it has written since.)
        let live = self.cache.sweeping.borrow().as_ref().map(|s| s.jobs.clone()).unwrap_or_default();
        let left = |j: &Job| j.provider.is_empty() && queued_still(j, now) && j.state == "done";
        // The machines still to come: which runners they are, and the job each is for.
        let coming: Vec<(String, u64)> = live.iter().filter(|(_, j)| j.provider.is_empty() && ["waiting", "launching", "launched"].contains(&j.state.as_str()) && !j.seen_in_progress)
            .map(|(_, j)| (self.runners_of(j), j.for_job.unwrap_or(j.job_id))).collect();
        let (mut waiting, mut active) = (0, 0);
        let mut keys = live.iter().filter(|(_, j)| left(j)).map(|(k, _)| k).take(OVER_ASKED);
        loop {
            let Some(key) = keys.next() else { break };
            // (As it stands now, not as it was listed a moment ago.)
            let Some(mut j) = get_json::<Job>(self.store, key).await?.filter(|j| left(j)) else { continue };
            // One is coming for it; or one comes for a job that waits no more, and is given to it once it is up (see
            // `sweep`).
            let mine = self.runners_of(&j);
            if coming.iter().any(|(runners, id)| *id == j.job_id || *runners == mine && !live.iter().any(|(_, o)| o.job_id == *id && queued_still(o, now))) { continue }
            let over_for = now.saturating_sub(j.ended_ms.unwrap_or(j.at_ms));
            if over_for < LEFT_MS { active += 1; self.timer.wake_in(LEFT_MS - over_for).await?; continue }
            let Some((app, token)) = self.github_for(&j).await else { continue };
            match github::job_status(self.http, &app.api(), &token, &j.repo, j.job_id).await {
                Ok(status) if status == "queued" => {}
                // (Begun or over, what said so lost: how it ended is asked for by itself, see `over_untold`.)
                Ok(status) if !github::held(&status) => { j.began = true; self.keep_unchanged(key, &j).await?; continue }
                _ => continue,
            }
            // What the machine that is over cost stays in the job's cost; nothing else of it does. (A name of its own
            // for the new runner: what is still said of the first one is not of this one.)
            let spent = job_usd(&j, now);
            (j.earlier_usd, j.cost_usd, j.cost_from, j.sent_gb, j.sent_own_gb) = (spent, None, None, None, None);
            (j.usd_per_hour, j.waiting_usd_per_hour, j.launched_ms, j.started_ms, j.ended_ms) = (None, None, None, None, None);
            (j.runner, j.runner_id, j.machine_id, j.machine_type, j.computer, j.hello, j.notice) = (None, None, None, None, None, None, None);
            (j.seen_in_progress, j.ran, j.interrupted, j.cloud, j.runner_suffix) = (false, None, false, String::new(), format!("-b{}", now % 100_000));
            (j.state, j.error) = ("waiting".into(), Some("waiting: its runner took another job; a machine is started for it again".into()));
            // (Only over the record as read before GitHub was asked: an event may have begun the job meanwhile.)
            if !self.keep_unchanged(key, &j).await? { continue }
            self.start(plane_url, &mut j).await?;
            if j.state == "waiting" { waiting += 1 } else { active += 1 }
        }
        Ok((waiting, active))
    }

    /// Jobs that wait for a runner of this control plane and that GitHub never told it of: found by asking, and given
    /// a machine as if the event had come. GitHub sends each event once; one it loses (seen when its App's address
    /// changes in a move) is in no list of failed deliveries, so nothing else would ever start that job. Asked for
    /// the repositories that had a job here in the last day (ten at most) and, in turns, for those of the last two
    /// weeks (five at a time), every five minutes; in the quarter of an
    /// hour after a move here, at every sweep, and also for runs of which another job has started. Whether a move
    /// was that lately.
    async fn untold(&self, plane_url: &str, now: u64) -> bool {
        let moved_lately = get_json::<u64>(self.store, "claimed_at").await.ok().flatten().is_some_and(|at| now.saturating_sub(at) < 15 * 60_000);
        if self.config.app.is_none() { return moved_lately }
        if !moved_lately && get_json::<u64>(self.store, "untold_at").await.ok().flatten().is_some_and(|at| now.saturating_sub(at) < 5 * 60_000 - 5_000) { return false }
        let _ = put_json(self.store, "untold_at", &now).await;
        let kept = if self.indexed().await { self.store.list("repo:").await } else { self.store.list("job:").await };
        let Ok(kept) = kept else { return moved_lately };
        let mut jobs: Vec<Job> = kept.into_iter().filter_map(|(_, v)| serde_json::from_str::<Job>(&v).ok()).filter(|j| j.provider.is_empty() && now.saturating_sub(j.at_ms) < 14 * 86_400_000).collect();
        jobs.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
        // The repositories that had a job in the last day (ten at most), and five of the quieter ones of the last
        // two weeks, a different five each time: the first push after a weekend must not rest on one event alone.
        let (mut repos, mut quiet): (Vec<&Job>, Vec<&Job>) = (vec![], vec![]);
        for j in &jobs {
            if repos.iter().chain(&quiet).any(|r| r.repo == j.repo) { continue }
            if now.saturating_sub(j.at_ms) < 86_400_000 && repos.len() < 10 { repos.push(j) } else { quiet.push(j) }
        }
        let turn = (now / 300_000) as usize;
        for i in 0..quiet.len().min(5) { repos.push(quiet[(turn * 5 + i) % quiet.len()]) }
        for known in repos {
            let Some((app, token)) = self.github_for(known).await else { continue };
            let Ok(waiting) = github::waiting_jobs(self.http, &app.api(), &token, &known.repo, moved_lately).await else { continue };
            for (job, private) in waiting {
                // Told of already, or made a moment ago (its event may still be on its way).
                let Some(id) = job["id"].as_u64() else { continue };
                if matches!(self.store.get(&format!("job:{id}")).await, Ok(Some(_)) | Err(_)) { continue }
                if job["created_at"].as_str().and_then(aws::parse_iso_ms).is_none_or(|at| now.saturating_sub(at) < 45_000) { continue }
                let event = serde_json::json!({ "action": "queued", "workflow_job": job, "repository": { "full_name": known.repo, "private": private }, "installation": { "id": known.installation_id } });
                if let Some(ev) = github::our_job_among(&event, &self.config.labels(), &app.owner) { let _ = self.launch(plane_url, &ev, app).await; }
            }
        }
        moved_lately
    }

    /// GitHub's jobs that run here as far as it told, and that it has as over: the event that said so was lost. Ended as
    /// if it had come; else such a job would be shown running, its machine kept and its place taken, until its longest
    /// time. And a job whose machine is over with no word of its own end, for as long as it is among the live ones: its
    /// machine ran another's, or was swept, and what ran it is not known; else it would be listed as starting, or as
    /// one no machine ran. Asked every five minutes of those that old, twenty of them in turns.
    async fn over_untold(&self, plane_url: &str, mut unsure: Vec<Job>, now: u64) {
        if unsure.is_empty() || get_json::<u64>(self.store, "over_asked_at").await.ok().flatten().is_some_and(|at| before(now, at + OVER_ASKED_MS)) { return }
        let _ = put_json(self.store, "over_asked_at", &now).await;
        unsure.sort_by_key(|j| j.job_id);
        let turn = (now / OVER_ASKED_MS) as usize % unsure.len().div_ceil(OVER_ASKED);
        // (Installations GitHub gave no token for just now: their other jobs are left for the next time.)
        let mut refused = std::collections::HashSet::new();
        let mut asked = unsure.iter().skip(turn * OVER_ASKED).take(OVER_ASKED);
        loop {
            let Some(j) = asked.next() else { break };
            if refused.contains(&j.installation_id) { continue }
            // (Its machine may run another job than its own: that one, while it runs.)
            let id = j.ran.filter(|_| !over(j)).unwrap_or(j.job_id);
            let its = get_json::<Job>(self.store, &format!("job:{id}")).await.ok().flatten();
            let its = its.as_ref().unwrap_or(j);
            let Some((app, token)) = self.github_for(its).await else { refused.insert(j.installation_id); continue };
            let Ok(job) = github::job(self.http, &app.api(), &token, &its.repo, id).await else { continue };
            if job["status"] != "completed" { continue }
            let event = serde_json::json!({ "action": "completed", "workflow_job": job, "repository": { "id": its.repo_id, "full_name": its.repo, "private": !its.public, "default_branch": its.default_branch }, "installation": { "id": its.installation_id } });
            self.keep_record(&event).await;
            if let Some(ev) = github::our_job_among(&event, &self.config.labels(), &app.owner) { let _ = self.completed(plane_url, &ev).await; }
        }
    }

    /// GitLab's jobs that wait for a runner of this control plane and that GitLab never told it of (a job event GitLab
    /// did not send, or that did not arrive): found by asking each project whose jobs come here for its pending jobs,
    /// every few minutes, and given a machine as if the event had come. Which projects those are is asked less often.
    async fn untold_gitlab(&self, plane_url: &str, now: u64) {
        if self.config.gitlabs().next().is_none() { return }
        let asked = self.store.get("gitlab:untold").await.ok().flatten().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        if now.saturating_sub(asked) < 180_000 { return }
        let _ = self.store.put("gitlab:untold", now.to_string()).await;
        let mut gitlabs = self.config.gitlabs();
        loop {
            let Some(gl) = gitlabs.next() else { break };
            let known = format!("gitlab:enabled:{}", gl.id);
            let kept = get_json::<(Vec<(u64, String)>, u64)>(self.store, &known).await.ok().flatten();
            let projects = match kept {
                Some((p, at)) if now.saturating_sub(at) < 15 * 60_000 => p,
                _ => {
                    let Ok(all) = gitlab::projects(self.http, gl, &format!("{plane_url}/gitlab/webhook")).await else { continue };
                    // (One GitLab did not say this of: as it was.)
                    let was: Vec<u64> = kept.into_iter().flat_map(|(p, _)| p).map(|(id, _)| id).collect();
                    let on: Vec<(u64, String)> = all.into_iter().filter(|p| p.enabled || (p.unread && was.contains(&p.id))).map(|p| (p.id, p.path)).collect();
                    let _ = put_json(self.store, &known, &(on.clone(), now)).await;
                    on
                }
            };
            // The jobs it has machines for, as GitLab has them now (their events may not have come either).
            for (key, mut j) in self.live_jobs().await.unwrap_or_default() {
                if j.provider != "gitlab" || j.gitlab != gl.id || !active(&j) { continue }
                let _ = self.gitlab_settle(&key, &mut j, now).await;
            }
            for (project, path) in projects {
                let Ok(waiting) = gitlab::pending_jobs(self.http, gl, project).await else { continue };
                for job in waiting {
                    let Some(id) = job["id"].as_u64() else { continue };
                    if matches!(self.store.get(&format!("job:gl{}", gitlab::local(&gl.id, id))).await, Ok(Some(_)) | Err(_)) { continue }
                    // Made a moment ago: its event may still be on its way.
                    if job["created_at"].as_str().and_then(aws::parse_iso_ms).is_none_or(|at| now.saturating_sub(at) < 45_000) { continue }
                    let ev = gitlab::JobEvent { job_id: id, status: "pending".into(), project_id: project, project: path.clone(), pipeline_id: job["pipeline"]["id"].as_u64().unwrap_or(0),
                        name: job["name"].as_str().unwrap_or_default().to_string(), stage: job["stage"].as_str().unwrap_or_default().to_string(), runner_id: None,
                        git_ref: job["ref"].as_str().map(str::to_string), tag: job["tag"] == true, default_branch: None };
                    let _ = self.gitlab_job_event(gl, ev, plane_url).await;
                }
            }
        }
    }

    /// A GitLab job its machine's runner took, as GitLab has it now: begun (and what it runs for, kept with its runner
    /// for the cache there), or over. Whether it changed anything (GitLab's own events would have said so).
    async fn gitlab_settle(&self, key: &str, j: &mut Job, now: u64) -> bool {
        let (Some(gl), Some(project), Some(runner)) = (self.gitlab_of(j), j.project_id, j.runner_id) else { return false };
        let Ok(v) = gitlab::job_json(self.http, gl, project, j.job_id).await else { return false };
        if v["runner"]["id"].as_u64() != Some(runner) { return false }
        let status = v["status"].as_str().unwrap_or_default();
        let mut changed = false;
        // (Its times as GitLab kept them: when it began and ended, not when this was asked or a sweep first saw it.)
        let at = |k: &str| v[k].as_str().and_then(aws::parse_iso_ms);
        if let Some(t) = at("started_at") { changed |= j.started_ms.replace(t) != Some(t) }
        if !j.seen_in_progress && status != "pending" {
            (j.seen_in_progress, j.state) = (true, "running".into());
            j.started_ms.get_or_insert(at("started_at").unwrap_or(now));
            let at = format!("glrunner:{}", gitlab::local(&gl.id, runner));
            if let Ok(Some(mut r)) = get_json::<serde_json::Value>(self.store, &at).await {
                if r["running"].is_null() {
                    r["running"] = serde_json::json!({ "job": j.job_id, "project_id": project, "project": j.repo, "ref": v["ref"], "tag": v["tag"], "default_branch": null });
                    let _ = put_json(self.store, &at, &r).await;
                }
            }
            changed = true;
        }
        if let Some(state) = match status { "success" | "failed" => Some("done"), "canceled" => Some("cancelled"), _ => None } {
            j.state = state.into();
            j.conclusion = Some(gitlab_conclusion(status).into());
            j.ended_ms = at("finished_at").or(j.ended_ms).or(Some(now));
            if gitlab::delete_runner(self.http, gl, runner).await.is_ok() { let _ = self.store.delete(&format!("glrunner:{}", gitlab::local(&gl.id, runner))).await; }
            changed = true;
        }
        if changed { let _ = self.keep(key, &*j).await; }
        changed
    }

    /// An event GitHub could not hand over (this control plane restarted, its host let nothing in, its address led
    /// nowhere) would leave its job waiting forever: GitHub keeps it three days, and sends it again only when asked. So
    /// each since the last look is asked for, however long that is. One that fails once more is asked for again after
    /// GitHub got another through, `TRIES_AGAIN` times at most; while it gets none through, the newest alone is, every
    /// five minutes, which tells when it does. Whether some are still to be asked for.
    async fn redeliver_failed(&self) -> bool {
        let now = self.clock.now_ms();
        let mut more = false;
        for app in self.config.apps() {
            // Since when some may still be to be asked for. (Not known just now: the next time. None kept: half an hour.)
            let place = format!("undelivered:{}", app.id);
            let Ok(kept) = get_json::<u64>(self.store, &place).await else { continue };
            let since = kept.unwrap_or(now.saturating_sub(30 * 60_000)).max(now.saturating_sub(DELIVERIES_KEPT_MS));
            let Ok(token) = github::app_token(app, now) else { continue };
            let Ok((failed, handed)) = github::undelivered(self.http, app, &token, since).await else { continue };
            let marks: BTreeMap<String, String> = if failed.is_empty() { BTreeMap::new() } else {
                let Ok(marks) = self.store.list("redelivered:").await else { continue };
                marks.into_iter().collect()
            };
            // Those to ask for now, each with the mark it has and how many times it was asked for since others got in;
            // and those that wait for GitHub to get through at all, each with when it was asked for last.
            let (mut due, mut shut) = (vec![], vec![]);
            for f in &failed {
                let mark = marks.get(&format!("redelivered:{}", f.guid));
                match mark.map(|m| m.split(' ').filter_map(|n| n.parse::<u64>().ok()).collect::<Vec<_>>()).as_deref() {
                    None => due.push((f, mark, 0)),
                    Some([asked, id, times]) if *id != f.id => if handed.is_none_or(|at| at <= f.at_ms) { shut.push((f, mark, *times, *asked)) } else if *times < TRIES_AGAIN { due.push((f, mark, times + 1)) },
                    // (Asked for as it stands here: it came since, or is on its way.)
                    _ => {}
                }
            }
            let mut open: Vec<u64> = shut.iter().map(|(f, ..)| f.at_ms).collect();
            if due.is_empty() { due.extend(shut.pop().filter(|(_, _, _, asked)| now.saturating_sub(*asked) >= 5 * 60_000).map(|(f, mark, times, _)| (f, mark, times))) }
            let just = marks.values().filter(|m| m.split(' ').next().and_then(|at| at.parse::<u64>().ok()).is_some_and(|at| now.saturating_sub(at) < 60_000)).count();
            let later = due.split_off(due.len().min(ASKED_A_MINUTE.saturating_sub(just)));
            open.extend(later.iter().map(|(f, ..)| f.at_ms));
            // (Ten side by side. Once one is not taken, the others are left for the next time.)
            let mut refused = false;
            for some in due.chunks(10) {
                let taken = if refused { vec![false; some.len()] } else { futures::future::join_all(some.iter().map(async |(f, mark, times)| self.ask_again(app, &token, f, mark.map(String::as_str), *times).await)).await };
                refused |= taken.contains(&false);
                open.extend(some.iter().zip(taken).filter(|(_, taken)| !taken).map(|((f, ..), _)| f.at_ms));
            }
            more |= !later.is_empty() && !refused;
            let from = open.into_iter().min().unwrap_or(now).saturating_sub(LISTED_LATE_MS);
            if kept.is_none_or(|k| k + LISTED_LATE_MS <= from) { let _ = put_json(self.store, &place, &from).await; }
        }
        more
    }

    /// An event asked for again, and marked with when, by which of its deliveries, and how many times since others got in
    /// (one that comes with a mark is looked at before it starts a machine, see `began_before`). Whether GitHub took that; if
    /// not, its mark is as it was.
    async fn ask_again(&self, app: &App, token: &str, f: &github::Undelivered, was: Option<&str>, times: u64) -> bool {
        let now = self.clock.now_ms();
        let (key, until) = (format!("redelivered:{}", f.guid), now + DELIVERIES_KEPT_MS + 86_400_000);
        if !matches!(self.store.swap_until(&key, was, format!("{now} {} {times}", f.id), Some(until)).await, Ok(true)) { return false }
        if github::redeliver(self.http, app, token, f.id).await.is_ok() { return true }
        let _ = match was { Some(was) => self.store.put_until(&key, was.into(), until).await, None => self.store.delete(&key).await };
        false
    }
}

/// How long after a job was made its event is late: its job is asked after before a machine is started for it.
const TOLD_LATE_MS: u64 = 10 * 60_000;
/// How long GitHub keeps what it delivered, and how late it may list one.
const DELIVERIES_KEPT_MS: u64 = 3 * 86_400_000;
const LISTED_LATE_MS: u64 = 10 * 60_000;
/// How many events are asked for again in a minute at most, and how many times one is that fails again while others get
/// in. (GitHub takes 900 points a minute of one kind of call, and each of these is five:
/// docs.github.com/rest/using-the-rest-api/rate-limits-for-the-rest-api. Past that it would refuse the App's other calls.)
const ASKED_A_MINUTE: usize = 150;
const TRIES_AGAIN: u64 = 3;

/// Where the ref a machine's runner said is kept (before that, the code to say it with), and that a repository's jobs are
/// to say theirs: see `ControlPlane::ref_hook`.
fn ref_at(link: &str) -> String { format!("cacheref:{link}") }
fn ref_wanted_at(repo: u64) -> String { format!("refwanted:{repo}") }
/// How far a job's image is, said by the machine that makes it (`image-said`).
fn image_said_at(job: &str) -> String { format!("imagesaid:{job}") }

/// How far the image of a job that runs is, while it is being made.
async fn image_making(store: &dyn Store, job: &Job) -> Result<Option<serde_json::Value>> {
    Ok(get_json::<serde_json::Value>(store, &image_said_at(&job_key(job))).await?.filter(|m| m["over"] != true).map(without_log))
}
/// What was said of the making of an image, but for its log.
fn without_log(mut said: serde_json::Value) -> serde_json::Value {
    let _ = said.as_object_mut().map(|o| o.remove("log"));
    said
}

/// Keeps what a job's machine, or its computer, says of the making of its image: a week, as where an image could not be
/// made GitHub has no log of the job.
pub(crate) async fn image_said(store: &dyn Store, job: &str, body: &serde_json::Value, now: u64) -> Result<()> {
    let text = |k: &str, most: usize| body[k].as_str().unwrap_or_default().chars().take(most).collect::<String>();
    let about = serde_json::json!({ "image": text("image", 200), "line": body["line"].as_u64(), "of": body["of"].as_u64(), "said": text("said", 300), "log": text("log", 8_000), "over": body["over"] == true, "at": now });
    store.put_until(&image_said_at(job), about.to_string(), now + 7 * 86_400_000).await
}

/// A token's header, unchecked (null: it is no token).
fn token_header(token: &str) -> serde_json::Value {
    use base64::Engine;
    token.split('.').next().and_then(|h| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(h.trim_end_matches('=')).ok())
        .and_then(|h| serde_json::from_slice(&h).ok()).unwrap_or_default()
}

/// The cache (see `cache`): its routes for machines, its sweep, and `superci-cache` on each machine.
impl<'a> ControlPlane<'a> {
    /// Whether a region's bucket is set up and has this version's `superci-cache` for an architecture (looked at every
    /// ten minutes; the dashboard makes the bucket and puts the program there).
    async fn cache_ready(&self, region: &str, arch: &str, creds: &Credentials, now: u64) -> bool {
        let at = format!("{region} {arch}");
        if let Some((ready, _)) = self.cache.cache_ready.borrow().get(&at).filter(|(_, until)| before(now, *until)) { return *ready }
        let url = aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, &cache::program_key(arch));
        let ready = matches!(aws::s3(self.http, "HEAD", &url, region, creds, vec![], &[], now).await, Ok(r) if r.status == 200);
        self.cache.cache_ready.borrow_mut().insert(at, (ready, now + 600_000));
        ready
    }

    /// A machine's start-up script with `superci-cache` in it, when its region's bucket is ready, with the machine's
    /// own link to this control plane (until its longest job ends; its `program` sends it on to the bucket).
    /// With `images` (its Ubuntu's Docker keeps images in containerd), `superci-layers` too when the cache keeps
    /// Docker's images and its program is in the bucket: kept after the job, and with `setup` served from the store
    /// from the start (the second value says so; the third, that it keeps them).
    #[allow(clippy::too_many_arguments)]
    async fn with_cache(&self, user_data: String, region: &str, os: &str, arch: &str, images: bool, setup: bool, creds: &Credentials, plane_url: &str, runner: &str, job: &str, now: u64) -> (String, bool, bool) {
        // Which build of the program: by architecture, and Windows' of its own.
        // (AWS runs Linux and Windows alone: its capacity refuses any other before a machine is asked for.)
        let arch = match (os, arch) { ("windows", _) => "x86_64-windows", (_, "arm64") => "aarch64", _ => "x86_64" };
        // (Turned off in the dashboard: jobs use GitHub's cache.)
        if self.config.routing.cache.off || !plane_url.starts_with("https://") || !self.cache_ready(region, arch, creds, now).await { return (user_data, false, false) }
        let token = crate::crypto::random_token(18);
        let until = now + (self.longest_minutes("aws") as u64 + 30) * 60_000;
        if cache::add_machine(self.store, &token, &cache::Machine { region: region.to_string(), arch: arch.to_string(), until, runner: runner.to_string(), job: job.to_string(), image: false, ..Default::default() }).await.is_err() { return (user_data, false, false) }
        let link = format!("{plane_url}/cache/{token}");
        let with = if os == "windows" { aws::with_cache_windows(user_data.clone(), &link) } else if runner.starts_with("gl:") && user_data.contains("export GL_URL=") { aws::with_cache_gitlab(user_data.clone(), &link) } else { aws::with_cache(user_data.clone(), &link) }.unwrap_or(user_data);
        // (GitHub's jobs only: GitLab's machines start Docker otherwise. `images` is a Linux machine's only: see `start`.)
        let images = images && !runner.starts_with("gl:") && !self.config.routing.cache.images_off && self.layers_ready(region, arch, creds, now).await;
        let Some(Ok(kept)) = images.then(|| aws::with_keep(with.clone())) else { return (with, false, false) };
        match setup.then(|| aws::with_layers(kept.clone())) { Some(Ok(w)) => (w, true, true), _ => (kept, false, true) }
    }

    /// A machine's start-up script for a job with an image of its own (see `aws::with_image`), with a link of its own for
    /// that. Not where the region's bucket has no `superci-job`: nothing else can make the image.
    #[allow(clippy::too_many_arguments)]
    async fn with_image(&self, user_data: String, mut order: serde_json::Value, region: &str, spec: &Spec, creds: &Credentials, plane_url: &str, runner: &str, job: &str, now: u64) -> Result<String> {
        let arch = match (spec.os(), spec.arch()) { ("windows", _) => "x86_64-windows", (_, "arm64") => "aarch64", _ => "x86_64" };
        if !self.in_bucket(region, cache::job_key(arch), creds, now).await { return Err(format!("this region has no program for jobs with an image of their own yet: {} puts it there", way(To::Programs))) }
        let token = crate::crypto::random_token(18);
        let until = now + (self.longest_minutes("aws") as u64 + 30) * 60_000;
        cache::add_machine(self.store, &token, &cache::Machine { region: region.to_string(), arch: arch.to_string(), until, runner: runner.to_string(), job: job.to_string(), image: true, ..Default::default() }).await?;
        let link = format!("{plane_url}/cache/{token}");
        order["day"] = aws::build_of(order["build"].as_str().unwrap_or_default()).get(..8).unwrap_or_default().into();
        order["link"] = link.clone().into();
        aws::with_image(&user_data, &order, &link)
    }

    /// Whether a region's bucket has a program of this version (looked at as `cache_ready`).
    async fn in_bucket(&self, region: &str, key: String, creds: &Credentials, now: u64) -> bool {
        let at = format!("{region} {key}");
        if let Some((ready, _)) = self.cache.cache_ready.borrow().get(&at).filter(|(_, until)| before(now, *until)) { return *ready }
        let url = aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, &key);
        let ready = matches!(aws::s3(self.http, "HEAD", &url, region, creds, vec![], &[], now).await, Ok(r) if r.status == 200);
        self.cache.cache_ready.borrow_mut().insert(at, (ready, now + 600_000));
        ready
    }

    /// A machine's `superci-job`, with its own link: `image-program` on to this version's program in its region's bucket;
    /// `image` what is kept of its job's image, asked once; `image-keep` what it made of it, by its checksums, and where
    /// that goes; `image-kept` that it is there; `image-lost` that what it was given did not come whole; `image-said` how
    /// far it is (see `kept_images`).
    async fn image_route(&self, plane_url: &str, path: &str, req: Option<&Request>) -> Result<Response> {
        let now = self.clock.now_ms();
        let (token, what) = path.trim_start_matches("/cache/").split_once('/').unwrap_or_default();
        let Some(machine) = cache::machine(self.store, token, now).await?.filter(|m| m.image) else { return Ok(nothing_here()) };
        let body: serde_json::Value = match req { Some(r) => serde_json::from_slice(&r.body).map_err(|e| format!("not JSON: {e}"))?, None => serde_json::Value::Null };
        let said = |v: serde_json::Value| Ok(Response::json(&v));
        match what {
            "image-said" => {
                image_said(self.store, &machine.job, &body, now).await?;
                return said(serde_json::json!({ "ok": true }))
            }
            // (A control plane whose own runtime starts containers has the program with it.)
            "image-program" if !machine.place.is_empty() => {
                if let Some(c) = self.containers { if let Some(p) = c.program().await { return Ok(Response::new(200, "application/octet-stream", p)) } }
                if let Some(at) = &self.config.programs_at { return Ok(Response::redirect(&format!("{at}/{}", cache::job_key(&machine.arch))).with_status(302)) }
            }
            _ if !machine.place.is_empty() => return self.container_route(plane_url, token, &machine, what, &body, now).await,
            "image-kept" => return said(serde_json::json!({ "ok": kept_images::kept(self.store, token, &body).await? })),
            "image-lost" => return said(serde_json::json!({ "ok": kept_images::lost(self.store, token, &body, now).await? })),
            _ => {}
        }
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(nothing_here()) };
        let creds = self.aws_creds(plane_url, &a).await?;
        let link = |method: &str, region: &str, object: &str| aws::presign(method, &aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, object), &creds, region, cache::LINK_SECONDS, now).expect("a link to an object of SuperCI's");
        match what {
            // (A container is in none of the connection's regions: the first that has it.)
            "image-program" if !machine.place.is_empty() => {
                let mut regions = self.place_regions(&a, "aws", None).into_iter();
                loop {
                    let Some(region) = regions.next() else { return Ok(nothing_here()) };
                    if self.in_bucket(&region, cache::job_key(&machine.arch), &creds, now).await { return Ok(Response::redirect(&link("GET", &region, &cache::job_key(&machine.arch))).with_status(302)) }
                }
            }
            "image-program" => Ok(Response::redirect(&link("GET", &machine.region, &cache::job_key(&machine.arch))).with_status(302)),
            "image" => match kept_images::ask(self.store, token, &machine, &body, now).await? {
                Some((ask, layers)) => said(kept_images::answer(&ask, &layers, &|region, object| link("GET", region, object))),
                None => Ok(Response::json(&serde_json::json!({ "ok": false, "why": "this machine asked already" })).with_status(409)),
            },
            "image-keep" => match kept_images::keep(self.store, token, &machine, &body, now).await? {
                Ok((ask, entry)) => {
                    let prefix = entry.prefix(&ask.ns);
                    let urls = ask.pieces.iter().map(|(sum, _)| link("PUT", &entry.region, &format!("{prefix}/{sum}"))).collect::<Vec<_>>();
                    said(serde_json::json!({ "ok": true, "urls": urls }))
                }
                Err(why) => said(serde_json::json!({ "ok": false, "why": why })),
            },
            _ => Ok(nothing_here()),
        }
    }

    /// What a job's containers at a provider are told, but for what each is told of its own, and where the image they
    /// start from is: GitHub's small one, or the full one this control plane has its Cloudflare jobs run in. None: the
    /// one every job there is in.
    fn container_order(&self, provider: &str, spec: &Spec, image: &str, check: Option<&str>) -> (serde_json::Value, Option<String>) {
        // (A GitLab job on SuperCI's Ubuntu as it is.)
        let its = self.config.cloudflare_image.iter().find(|_| provider == "cloudflare" && !small(spec));
        if !spec.folder && !small(spec) { return (serde_json::json!({ "image": image, "check": check, "base": if spec.machine_image() == Some("ubuntu26") { "ubuntu-26.04" } else { "ubuntu-24.04" }, "build": "" }), its.cloned()) }
        let full = its.and_then(|at| crate::ours::full_at(at).map(|ubuntu| (at.clone(), ubuntu)));
        let (from, base) = match full { Some((at, ubuntu)) => (at, if ubuntu == "ubuntu26" { "ubuntu-26.04" } else { "ubuntu-24.04" }), None => (small_at(provider), "ubuntu-slim") };
        (serde_json::json!({ "image": image, "check": check, "base": base, "build": "" }), Some(from))
    }

    /// What a place's containers can run: Cloudflare's, an image on the full Ubuntu too, where that is what they are in.
    fn capacity_at(&self, place: &str) -> Capacity {
        let provider = self.config.records.provider_of(place);
        let mut c = capacity_of(provider);
        if provider == "cloudflare" { c.folders.extend(self.config.cloudflare_image.as_deref().and_then(crate::ours::full_at).map(String::from)) }
        c
    }

    /// Starts a job's first container (see `snapshots`): from the disk kept last for its image on its branch, or from
    /// nothing. The container's id.
    async fn first_container(&self, plane_url: &str, launch: &ContainerStart, jit: &str, job: &Job, image: &str, now: u64) -> Result<String> {
        let from = crate::snapshots::first(self.store, &launch.place, self.config.records.provider_of(&launch.place), &job.repo, image, &[job.branch.as_deref().unwrap_or_default(), job.default_branch.as_deref().unwrap_or_default()], now).await?;
        let jit = self.container_cache(plane_url, launch, jit, job, now).await;
        self.container(plane_url, launch, Some(&jit), from, now).await.map(|(id, _)| id)
    }

    /// A GitLab job's word for its container with the link to this control plane's cache (GitHub's jobs there use
    /// GitHub's), in the first of AWS's regions whose bucket is ready; the word as it is where there is none.
    async fn container_cache(&self, plane_url: &str, launch: &ContainerStart, jit: &str, job: &Job, now: u64) -> String {
        if job.provider != "gitlab" || self.config.routing.cache.off || !plane_url.starts_with("https://") { return jit.into() }
        let Ok(Some((region, _))) = self.tree_bucket(plane_url, now).await else { return jit.into() };
        let (token, until) = (crate::crypto::random_token(18), now + (launch.minutes as u64 + 30) * 60_000);
        let runner = format!("gl:{}", gitlab::local(&job.gitlab, job.runner_id.unwrap_or_default()));
        match cache::add_machine(self.store, &token, &cache::Machine { region, arch: "x86_64".into(), until, runner, job: launch.job.clone(), ..Default::default() }).await {
            Ok(()) => crate::gitlab_job::with_cache(jit, &format!("{plane_url}/cache/{token}")),
            Err(_) => jit.into(),
        }
    }

    /// Starts a container for a job with an image of its own, from a kept disk (`from`: where it is written down, and
    /// what it is) or from nothing: its id, and its own link's token. `jit`: the runner it takes the job with; None: it
    /// goes on with one that another took.
    async fn container(&self, plane_url: &str, launch: &ContainerStart, jit: Option<&str>, from: Option<(String, crate::snapshots::Snapshot)>, now: u64) -> Result<(String, String)> {
        if !plane_url.starts_with("https://") { return Err("this control plane has no address a job's machine could ask".into()) }
        let token = crate::crypto::random_token(18);
        let until = now + (launch.minutes as u64 + 30) * 60_000;
        cache::add_machine(self.store, &token, &cache::Machine { arch: "x86_64".into(), until, runner: launch.name.clone(), job: launch.job.clone(), image: true, place: launch.place.clone(), next: jit.is_none(), ..Default::default() }).await?;
        self.store.put_until(&launch_at(&token), crate::io::json(launch), until).await?;
        let (link, cloud) = (format!("{plane_url}/cache/{token}"), self.config.records.provider_of(&launch.place));
        let mut order = launch.order.clone();
        (order["link"], order["jit"], order["next"]) = (link.clone().into(), jit.unwrap_or_default().into(), jit.is_none().into());
        let machine = format!("{}, {} CPU, {} GB", if cloud == "modal" { "Modal" } else { "Cloudflare" }, launch.size.cpu, launch.size.ram_gb);
        let start = crate::docker::start_image(cloud, &machine, &format!("{link}/image-program"));
        let work = |from: Option<String>| Work::Image { order: order.to_string(), start: start.clone(), from };
        let id = match &from {
            None => self.contained(plane_url, launch, &work(None), jit.is_none()).await?,
            Some((at, s)) => match self.contained(plane_url, launch, &work(Some(s.id.clone())), jit.is_none()).await {
                Ok(id) => { crate::snapshots::used(self.store, cloud, at, s, now).await?; id }
                // (Its cloud has it no more, or cannot start from it: where one from nothing starts, it was that.)
                Err(e) => {
                    let id = self.contained(plane_url, launch, &work(None), jit.is_none()).await.map_err(|_| e)?;
                    crate::snapshots::gone(self.store, at).await?;
                    id
                }
            },
        };
        self.store.put_until(&container_at(&token), id.clone(), until).await?;
        Ok((id, token))
    }

    /// One container, by the control plane's own runtime or by a launcher.
    async fn contained(&self, plane_url: &str, launch: &ContainerStart, work: &Work, next: bool) -> Result<String> {
        // (A name of its own: Cloudflare knows a container by it.)
        let name = if next { format!("{}-next", launch.name) } else { launch.name.clone() };
        if launch.body.is_null() {
            let size = Size { gpu: launch.gpu.as_deref().and_then(|g| crate::spec::GPUS.iter().copied().find(|k| *k == g)), ..launch.size };
            let containers = self.containers.ok_or("no containers here")?;
            return match &launch.image { Some(i) => containers.start_from(&name, work, launch.minutes, size, i, None).await, None => containers.start(&name, work, launch.minutes, size).await }
        }
        let word = self.config.records.launcher_word(&launch.place);
        let launcher = self.config.launchers.iter().find(|a| a.cloud == word).ok_or_else(|| format!("{} is not connected any more", cloud_name(&launch.place)))?;
        let mut body = launch.body.clone();
        body["name"] = name.into();
        let v = self.launcher_call(plane_url, launcher, "/launch", with_work(body, work)).await.map_err(|e| {
            // (One from before these jobs looks for the runner's configuration.)
            if ["no runner configuration", "no Docker for GitLab"].iter().any(|old| e.contains(old)) { format!("the {} launcher is from before images of a repository's own: update it ({})", cloud_name(&launch.place), way(To::Launcher(None))) } else { e }
        })?;
        started_id(&v, &launch.place)
    }

    /// What a job's container asks at its own link (see `image_route` and `snapshots`). `image`: what is kept of the
    /// job's image, asked once; where its own disk has something else, or less than is kept, another container is started
    /// for the job. That one says at `image-door` the key it can be told things with, the first asks for it at
    /// `image-next` and leaves the job there sealed (`image-give`), and the other takes it (`image-take`) and says so
    /// (`image-taken`), which ends the first. `image-snap`: its disk is to be kept, asked until it is.
    async fn container_route(&self, plane_url: &str, token: &str, machine: &cache::Machine, what: &str, body: &serde_json::Value, now: u64) -> Result<Response> {
        let said = |v: serde_json::Value| Ok(Response::json(&v));
        let cloud = self.config.records.provider_of(&machine.place).to_string();
        let job = self.job_of_machine(machine).await?;
        let branch = job.as_ref().and_then(|j| j.branch.clone()).unwrap_or_default();
        match what {
            "image" => {
                let Some((ask, answer)) = crate::snapshots::ask(self.store, token, machine, &cloud, &branch, body, now).await? else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "this machine asked already" })).with_status(409)) };
                match answer {
                    crate::snapshots::Answer::Here { have } => said(serde_json::json!({ "ok": true, "go": "here", "have": have, "key": if ask.over { None } else { Some(&ask.key) } })),
                    crate::snapshots::Answer::Next { from } => {
                        let Some(launch) = get_json::<ContainerStart>(self.store, &launch_at(token)).await? else { return Ok(nothing_here()) };
                        match self.container(plane_url, &launch, None, from, now).await {
                            Ok((_, next)) => { self.store.put_until(&next_at(token), next, machine.until).await?; said(serde_json::json!({ "ok": true, "go": "next" })) }
                            Err(e) => said(serde_json::json!({ "ok": false, "why": e })),
                        }
                    }
                }
            }
            "image-door" if machine.next => { self.store.put_until(&format!("snapdoor:{token}"), body["key"].as_str().unwrap_or_default().chars().take(100).collect(), now + HANDED_MS).await?; said(serde_json::json!({ "ok": true })) }
            "image-next" | "image-give" => {
                let Some(next) = self.store.get(&next_at(token)).await? else { return Ok(nothing_here()) };
                if what == "image-next" { let door = self.store.get(&format!("snapdoor:{next}")).await?; return said(serde_json::json!({ "ok": true, "key": door, "taken": door.as_deref() == Some(TAKEN) })) }
                let n = body["n"].as_u64().filter(|n| *n < 64).ok_or("a piece without its number")?;
                self.store.put_until(&format!("snaphand:{next}:{n}"), body.to_string(), now + HANDED_MS).await?;
                said(serde_json::json!({ "ok": true }))
            }
            "image-take" if machine.next => said(serde_json::json!({ "ok": true, "piece": get_json::<serde_json::Value>(self.store, &format!("snaphand:{token}:{}", body["n"].as_u64().unwrap_or(0))).await? })),
            "image-taken" if machine.next => {
                let (Some(id), Some(mut job)) = (self.store.get(&container_at(token)).await?, job.filter(|j| j.runner.as_deref() == Some(machine.runner.as_str()))) else { return said(serde_json::json!({ "ok": false })) };
                for n in 0..body["of"].as_u64().unwrap_or(0).min(64) { self.store.delete(&format!("snaphand:{token}:{n}")).await?; }
                if job.machine_id.as_deref() == Some(id.as_str()) { return said(serde_json::json!({ "ok": true })) }
                // (Its start not written down yet: said again in a moment.)
                if job.machine_id.is_none() { return said(serde_json::json!({ "ok": false })) }
                self.store.put_until(&format!("snapdoor:{token}"), TAKEN.into(), now + HANDED_MS).await?;
                self.stop_machine(plane_url, &job).await;
                job.machine_id = Some(id);
                self.keep_job(&job).await?;
                said(serde_json::json!({ "ok": true }))
            }
            "image-snap" => {
                let Some(ask) = crate::snapshots::may(self.store, token, body).await? else { return said(serde_json::json!({ "ok": false, "why": "nothing is to be kept of this machine's" })) };
                let Some(id) = self.store.get(&container_at(token)).await? else { return said(serde_json::json!({ "ok": true, "done": false })) };
                let word = self.config.records.launcher_word(&machine.place);
                let kept = match self.containers.filter(|_| self.own_containers() && word == self.config.own_cloud) {
                    Some(c) => c.snapshot(&id).await,
                    None => match self.config.launchers.iter().find(|a| a.cloud == word) {
                        Some(a) => self.launcher_call(plane_url, a, "/snapshot", serde_json::json!({ "id": id })).await.map(|v| Some((v["snapshot"].as_str()?.to_string(), v["bytes"].as_u64().unwrap_or(0)))),
                        None => Err("it is not connected any more".into()),
                    },
                };
                match kept {
                    Ok(None) => said(serde_json::json!({ "ok": true, "done": false })),
                    Ok(made) => { crate::snapshots::over(self.store, token, machine, &cloud, &branch, &ask, made, crate::kept_images::Has::said(&body["has"]), self.clock.now_ms()).await?; said(serde_json::json!({ "ok": true, "done": true })) }
                    Err(e) => { crate::snapshots::over(self.store, token, machine, &cloud, &branch, &ask, None, Default::default(), now).await?; said(serde_json::json!({ "ok": false, "why": e })) }
                }
            }
            "image-lost" => said(serde_json::json!({ "ok": match crate::snapshots::may(self.store, token, body).await? { Some(ask) => crate::snapshots::over(self.store, token, machine, &cloud, &branch, &ask, None, Default::default(), now).await?, None => false } })),
            _ => Ok(nothing_here()),
        }
    }

    /// Whether a region's bucket has this version's `superci-layers` for an architecture (looked at as `cache_ready`).
    async fn layers_ready(&self, region: &str, arch: &str, creds: &Credentials, now: u64) -> bool {
        let at = format!("layers {region} {arch}");
        if let Some((ready, _)) = self.cache.cache_ready.borrow().get(&at).filter(|(_, until)| before(now, *until)) { return *ready }
        let url = aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, &cache::layers_key(arch));
        let ready = matches!(aws::s3(self.http, "HEAD", &url, region, creds, vec![], &[], now).await, Ok(r) if r.status == 200);
        self.cache.cache_ready.borrow_mut().insert(at, (ready, now + 600_000));
        ready
    }

    /// A machine's `superci-layers` (with its link): `layers` the script that fetches and runs it, `layers-program`
    /// on to this version's program in its region's bucket, `layers.json` the layer store's index (see `layers`),
    /// `layers-links` links to layers' files, `layers-propose` and `layers-uploaded` what it pulled that the store lacks.
    async fn layers_route(&self, plane_url: &str, path: &str, req: Option<&Request>) -> Result<Response> {
        let now = self.clock.now_ms();
        let (token, what) = path.trim_start_matches("/cache/").split_once('/').unwrap_or_default();
        let Some(machine) = cache::machine(self.store, token, now).await? else { return Ok(nothing_here()) };
        if self.config.routing.cache.images_off { return Ok(nothing_here()) }
        let link = format!("{plane_url}/cache/{token}");
        if what == "layers" { return Ok(Response::new(200, "text/x-shellscript", aws::layers_script(&link))) }
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else {
            // (Not connected to AWS: the index without links, which can then not be asked for either.)
            return if what == "layers.json" { self.layers_index(&machine, &link, None, now).await } else { Ok(nothing_here()) }
        };
        let creds = self.aws_creds(plane_url, &a).await?;
        if what == "layers.json" { return self.layers_index(&machine, &link, Some(&creds), now).await }
        let body = req.map(|r| r.body.as_slice()).unwrap_or_default();
        match what {
            "layers-program" => {
                let url = aws::s3_url(&cache::bucket(&self.config.plane_id, &machine.region), &machine.region, &cache::layers_key(&machine.arch));
                Ok(Response::redirect(&aws::presign("GET", &url, &creds, &machine.region, 600, now)?).with_status(302))
            }
            "layers-links" => self.layers_links(&machine, &link, &creds, body, now).await,
            "layers-propose" => self.layers_propose(&machine, &link, &creds, body, now).await,
            "layers-uploaded" => self.layers_uploaded(&machine, &creds, body, now).await,
            "layers-kept" => self.layers_kept(&machine, body, now).await,
            _ => Ok(nothing_here()),
        }
    }

    /// What the job on a machine may do in the cache, asked by its tools or for its layers (see `cache::branch_access`):
    /// a GitHub job's, by what GitHub said of it (for its tools, `tool` is the machine's link and the token GitHub
    /// signed for the job, as its actions showed it to `superci-cache`, empty when none did: see `cache::tool_access`);
    /// a run from a computer's, as its token would say it. Refused, why (inside); a store or a cloud that failed
    /// meanwhile, outside (the machine asks again).
    pub(crate) async fn machine_access(&self, machine: &cache::Machine, tool: Option<(&str, &str)>) -> Result<std::result::Result<cache::Access, String>> {
        // A GitLab machine: the job its runner took, as GitLab said when it began (none yet: nothing to write).
        if let Some(local) = machine.runner.strip_prefix("gl:") {
            let at = format!("glrunner:{local}");
            let Some(mut runner) = get_json::<serde_json::Value>(self.store, &at).await? else { return Ok(Err("its runner is not kept".into())) };
            // GitLab's word of the job it took has not come (or not yet): GitLab is asked which job the runner runs.
            if runner["running"].is_null() {
                let id = runner["id"].as_u64().unwrap_or_default();
                if let Some(gl) = self.gitlab_by(runner["gitlab"].as_str().unwrap_or_default()) {
                    if let Ok(Some(job)) = gitlab::runner_job(self.http, gl, id).await {
                        runner["running"] = serde_json::json!({ "job": job["id"], "project_id": job["project"]["id"], "project": job["project"]["path_with_namespace"], "ref": job["ref"], "tag": job["tag"], "default_branch": job["project"]["default_branch"] });
                        put_json(self.store, &at, &runner).await?;
                    }
                }
            }
            let r = &runner["running"];
            let (Some(project), Some(git_ref)) = (r["project_id"].as_u64(), r["ref"].as_str()) else { return Ok(Err("its job has not begun".into())) };
            let connection = runner["gitlab"].as_str().unwrap_or_default();
            let ns = cache::gitlab_ns(connection, project);
            if let Some(path) = r["project"].as_str().filter(|p| !p.is_empty()) { let _ = self.store.put_if_absent(&format!("cachename:{ns}"), path.to_string()).await; }
            return Ok(cache::ref_access(&ns, &if r["tag"] == true { format!("refs/tags/{git_ref}") } else { format!("refs/heads/{git_ref}") }, r["default_branch"].as_str().unwrap_or_default())
                .ok_or_else(|| "a branch SuperCI does not keep".to_string()))
        }
        // (After its job too, when its runner's record is gone: what a machine keeps is offered then.)
        let Some(job) = self.job_of_machine(machine).await? else { return Ok(Err("no job on this machine".into())) };
        if job.provider == "local" {
            let Some(run) = get_json::<serde_json::Value>(self.store, &format!("run:{}", job.run_id)).await? else { return Ok(Err("its run is not kept".into())) };
            let who = run["by"].as_str().filter(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))).unwrap_or("computer");
            let claims = cache::local_claims(run["cache"]["ns"].as_str().unwrap_or_default(), who, run["ref"].as_str().unwrap_or("refs/heads/main"), run["cache"]["default_branch"].as_str().unwrap_or("main"), &job.run_id.to_string(), &job.job_id.to_string());
            return Ok(cache::local_access(&claims))
        }
        if !job.provider.is_empty() { return Ok(Err("not a GitHub job".into())) }
        let (Some(repo), Some(branch)) = (job.repo_id, job.branch.as_deref()) else { return Ok(Err("GitHub did not say the job's repository and branch".into())) };
        let default = job.default_branch.as_deref().unwrap_or_default();
        let access = match tool {
            Some((link, token)) => {
                // (The token of this job's run alone: a machine may be given another job than its own.)
                let claims = if token.is_empty() { None } else { self.github_claims(token, self.clock.now_ms()).await.ok().and_then(|c| c.ok()) };
                let claims = claims.filter(|c| c["repository_id"] == repo.to_string() && c["run_id"] == job.run_id.to_string());
                let mut own = claims.and_then(|c| cache::github_access(&c).ok()).and_then(|a| a.writes_to().map(|s| s.name.clone()));
                let fork = self.from_fork(&job, repo).await?;
                // No action has shown it: what its runner said before the job's steps, if it was asked to. It is asked
                // from the repository's next job on (a Linux job on a computer always was).
                if own.is_none() && cache::maybe_default(branch, default) {
                    let said = self.store.get(&ref_at(link)).await?.and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok()).filter(|v| v["run"] == job.run_id.to_string());
                    own = said.and_then(|v| v["ref"].as_str().map(str::to_string));
                    if own.is_none() && self.store.get(&ref_wanted_at(repo)).await?.is_none() { self.store.put_until(&ref_wanted_at(repo), "yes".into(), self.clock.now_ms() + 90 * 86_400_000).await? }
                }
                cache::tool_access(repo, branch, default, own.as_deref(), fork)
            }
            None => cache::branch_access(repo, branch, default),
        };
        Ok(access.ok_or_else(|| "a branch SuperCI does not keep".to_string()))
    }

    /// A machine's part of `aws::ref_hook`, given once: for a job that may be on its default branch (another's ref
    /// changes nothing, see `cache::tool_access`), in a repository where a job had no token to show; on a computer, any
    /// that asks (a Linux job's start does, its runner has a hook there anyway; a macOS job's only in such a repository,
    /// see `start`). Else empty.
    async fn ref_hook(&self, machine: &cache::Machine, token: &str, link: &str, dir: &str) -> Result<String> {
        let Some(job) = get_json::<Job>(self.store, &machine.job).await?.filter(|j| j.provider.is_empty() && cache::maybe_default(j.branch.as_deref().unwrap_or_default(), j.default_branch.as_deref().unwrap_or_default())) else { return Ok(String::new()) };
        if !crate::hosts::is_cache_region(&machine.region) && self.store.get(&ref_wanted_at(job.repo_id.unwrap_or_default())).await?.is_none() { return Ok(String::new()) }
        let code = crate::crypto::random_token(18);
        let given = self.store.swap_until(&ref_at(token), None, format!("code {code}"), Some(machine.until + 86_400_000)).await?;
        Ok(if given { aws::ref_hook(link, dir, &code) } else { String::new() })
    }

    /// `POST /cache/<machine's link>/ref`: the run and ref of the job a machine's runner was given, said by its
    /// `aws::ref_hook` with the code it was given; the first word is kept, and no other is taken.
    async fn ref_said(&self, req: &Request, path: &str) -> Result<Response> {
        let token = path.trim_start_matches("/cache/").trim_end_matches("/ref");
        let Some(machine) = cache::machine(self.store, token, self.clock.now_ms()).await? else { return Ok(nothing_here()) };
        let said: HashMap<String, String> = url::form_urlencoded::parse(&req.body).into_owned().collect();
        let of = |k: &str| said.get(k).map(String::as_str).unwrap_or_default();
        let word = serde_json::json!({ "run": of("run"), "ref": of("ref") }).to_string();
        let kept = self.store.swap_until(&ref_at(token), Some(&format!("code {}", of("code"))), word, Some(machine.until + 86_400_000)).await?;
        Ok(if kept { Response::text(200, "ok") } else { nothing_here() })
    }

    /// Whether a GitHub job's run came from a fork, as GitHub's record of it says (asked once, and kept a week: a run
    /// does not change). None when GitHub does not say.
    async fn from_fork(&self, job: &Job, repo: u64) -> Result<Option<bool>> {
        let at = format!("fromfork:{repo}:{}", job.run_id);
        if let Some(kept) = self.store.get(&at).await? { return Ok(Some(kept == "yes")) }
        let Some((app, token)) = self.github_for(job).await else { return Ok(None) };
        let Ok(facts) = github::run_facts(self.http, &app.api(), &token, &job.repo, job.run_id).await else { return Ok(None) };
        self.store.put_until(&at, if facts.fork { "yes" } else { "no" }.to_string(), self.clock.now_ms() + 7 * 86_400_000).await?;
        Ok(Some(facts.fork))
    }

    /// The claims of a token GitHub signed for a job. Refused, why (inside); its keys not read meanwhile, outside.
    async fn github_claims(&self, token: &str, now: u64) -> Result<Result<serde_json::Value>> {
        let header = token_header(token);
        let keys = self.github_keys(header["kid"].as_str().unwrap_or_default(), now).await?;
        Ok(crate::crypto::verify_rs256_jwt(token, &keys, now / 1000).and_then(|claims| {
            if claims["iss"] != "https://token.actions.githubusercontent.com" { return Err("not a GitHub job's token".into()) }
            Ok(claims)
        }))
    }

    /// GitHub's keys for its jobs' tokens: kept a day, and fetched again for a key not among them (once a minute at most).
    async fn github_keys(&self, kid: &str, now: u64) -> Result<serde_json::Value> {
        let kept = self.cache.github_keys.borrow().clone();
        let kept = match kept { Some(k) => Some(k), None => get_json::<(serde_json::Value, u64)>(self.store, "github-keys").await.ok().flatten() };
        let has = |keys: &serde_json::Value| keys["keys"].as_array().is_some_and(|l| l.iter().any(|k| k["kid"] == kid));
        if let Some((keys, at)) = &kept {
            if (has(keys) && now.saturating_sub(*at) < 86_400_000) || now.saturating_sub(*at) < 60_000 { self.cache.github_keys.replace(Some((keys.clone(), *at))); return Ok(keys.clone()) }
        }
        let r = self.http.send(Request::new("GET", "https://token.actions.githubusercontent.com/.well-known/jwks")).await?;
        if r.status != 200 { return kept.map(|(k, _)| k).ok_or_else(|| format!("GitHub's keys: {}", r.status)) }
        let keys: serde_json::Value = serde_json::from_slice(&r.body).map_err(|e| format!("GitHub's keys: {e}"))?;
        let _ = put_json(self.store, "github-keys", &(keys.clone(), now)).await;
        self.cache.github_keys.replace(Some((keys.clone(), now)));
        Ok(keys)
    }

    /// What a job's token lets it do in the cache: GitHub's own token (signed with GitHub's keys), or one this control
    /// plane gave a run from a computer (signed with its own). Refused, why (inside); its keys not read meanwhile,
    /// outside (the machine asks again).
    async fn cache_access(&self, token: &str, plane_url: &str, now: u64) -> Result<std::result::Result<cache::Access, String>> {
        let header = token_header(token);
        if header.is_null() { return Ok(Err("not a job's token".into())) }
        if header["alg"] == "ES256" {
            let jwk = self.identity().await?.signing.public_jwk()?;
            return Ok(crate::crypto::verify_es256_jwt(token, &jwk, now / 1000).and_then(|claims| {
                if claims["iss"] != plane_url || claims["aud"] != "superci-cache" { return Err("not this control plane's token".into()) }
                cache::local_access(&claims)
            }))
        }
        Ok(self.github_claims(token, now).await?.and_then(|claims| cache::github_access(&claims)))
    }

    /// `GET /cache/<machine's link>/program`: on to this version's `superci-cache` for the machine, in its region's
    /// bucket (a link that does only that, for a few minutes).
    async fn cache_program(&self, plane_url: &str, path: &str) -> Result<Response> {
        let now = self.clock.now_ms();
        let token = path.trim_start_matches("/cache/").trim_end_matches("/program");
        // (A computer's cache node carries the program itself.)
        let Some(machine) = cache::machine(self.store, token, now).await?.filter(|m| !crate::hosts::is_cache_region(&m.region)) else { return Ok(nothing_here()) };
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(nothing_here()) };
        let creds = self.aws_creds(plane_url, &a).await?;
        let url = aws::s3_url(&cache::bucket(&self.config.plane_id, &machine.region), &machine.region, &cache::program_key(&machine.arch));
        Ok(Response::redirect(&aws::presign("GET", &url, &creds, &machine.region, 600, now)?).with_status(302))
    }

    /// `POST /cache/<machine's link>/<what>`, from `superci-cache` with the job's token: `lookup` (a key, restore keys
    /// and version: links to read the hit's pieces), `begin` (an entry to save), `sign` (links to write its pieces),
    /// `finish` (its pieces, in order). A machine's link works for its region until its longest job is over.
    async fn cache_route(&self, req: &Request, plane_url: &str, path: &str) -> Result<Response> {
        let now = self.clock.now_ms();
        let mut parts = path.trim_start_matches("/cache/").splitn(2, '/');
        let (token, what) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        let Some(machine) = cache::machine(self.store, token, now).await? else { return Ok(nothing_here()) };
        let body: serde_json::Value = serde_json::from_slice(&req.body).map_err(|e| format!("not JSON: {e}"))?;
        let refuse = |why: &str| Ok(Response::json(&serde_json::json!({ "ok": false, "why": why })).with_status(403));
        // The tools on the machine with no token of GitHub's (Turbo, Nx, Bazel): what the job on it may (see
        // `machine_access`); everything else, with the job's own token.
        let access = if what.starts_with("tool-") { self.machine_access(&machine, Some((token, body["token"].as_str().unwrap_or_default()))).await } else { self.cache_access(body["token"].as_str().unwrap_or_default(), plane_url, now).await };
        let mut access = match access? { Ok(a) => a, Err(e) => return refuse(&e) };
        // A transfer of its job's (see `history::Moved`), kept with the job its machine was started for.
        if what == "moved" {
            let Some(job_id) = machine.job.strip_prefix("job:").and_then(|id| id.parse::<u64>().ok()) else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "no job of GitHub's" })).with_status(404)) };
            let Ok(mut m) = serde_json::from_value::<crate::history::Moved>(body["moved"].clone()) else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "not a transfer" })).with_status(400)) };
            // (Where: a computer's own cache entries are on it, the rest in the region's bucket; see below.)
            m.from = if crate::hosts::is_cache_region(&machine.region) && m.kind == "cache" { "here" } else { "bucket" }.into();
            crate::history::moved(self.store, job_id, &m, now).await?;
            return Ok(Response::json(&serde_json::json!({ "ok": true })))
        }
        // A job on one of your own computers keeps its entries on that computer: their own namespace (another
        // computer's are not there), and in place of a link, the object's name, which its cache node serves.
        // A run's artifacts from one of your own computers are kept as a cloud machine's are, in this control plane's
        // bucket in its own region (read from anywhere later): the job's VM sends them straight there.
        let on_host = crate::hosts::is_cache_region(&machine.region);
        let (creds, region) = if on_host && !what.starts_with("artifact") {
            access.ns = format!("{}-{}", access.ns, machine.region);
            (None, machine.region.clone())
        } else {
            let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return refuse("this control plane has no AWS account") };
            (Some(self.aws_creds(plane_url, &a).await?), if on_host { a.region.clone() } else { machine.region.clone() })
        };
        let (key, version) = (body["key"].as_str().unwrap_or_default(), body["version"].as_str().unwrap_or_default());
        let link = |method: &str, region: &str, object: &str| match &creds {
            Some(creds) => aws::presign(method, &aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, object), creds, region, cache::LINK_SECONDS, now),
            None => Ok(format!("{}{object}", crate::hosts::CACHE_OBJECT)),
        };
        match what {
            "lookup" => {
                let restore: Vec<String> = body["restore_keys"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(str::to_string)).take(10).collect();
                // (A key or version GitHub would not take is found nowhere.)
                let Ok(Some(hit)) = cache::lookup(self.store, &access, key, &restore, version, now).await else { return Ok(Response::json(&serde_json::json!({ "hit": false }))) };
                let _ = cache::used(self.store, &hit, now).await;
                let prefix = hit.entry.prefix(&access.ns);
                let pieces = hit.entry.pieces.iter().map(|(p, size)| Ok(serde_json::json!({ "url": link("GET", &hit.entry.region, &format!("{prefix}/{p}"))?, "size": size }))).collect::<Result<Vec<_>>>()?;
                Ok(Response::json(&serde_json::json!({ "hit": true, "key": hit.key, "size": hit.entry.size, "pieces": pieces })))
            }
            "begin" => match cache::begin(self.store, &access, key, version, &machine.region, now).await {
                Ok(_) => Ok(Response::json(&serde_json::json!({ "ok": true }))),
                Err(cache::Refused::Exists) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": "exists" })).with_status(409)),
                Err(cache::Refused::NoWrite) => refuse("this job may only read the cache"),
                Err(cache::Refused::Bad(e)) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": e })).with_status(400)),
            },
            "sign" | "finish" => {
                let Some((at, entry)) = cache::begun(self.store, &access, key, version).await? else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "no entry being saved" })).with_status(404)) };
                if what == "sign" {
                    let Some(names) = cache::piece_names(&body["names"]) else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "piece names" })).with_status(400)) };
                    let prefix = entry.prefix(&access.ns);
                    let urls = names.iter().map(|n| link("PUT", &entry.region, &format!("{prefix}/{n}"))).collect::<Result<Vec<_>>>()?;
                    return Ok(Response::json(&serde_json::json!({ "ok": true, "urls": urls })))
                }
                let pieces: Vec<(String, u64)> = body["pieces"].as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_u64()?))).collect();
                let done = cache::finish(self.store, &at, &entry, pieces).await?;
                Ok(Response::json(&serde_json::json!({ "ok": true, "size": done.size })))
            }
            // A tool's artifact (Turbo's, Nx's, Bazel's): one piece, under its hash, kept as a cache entry of its kind.
            "tool-get" | "tool-begin" | "tool-sign" | "tool-finish" => {
                let tool = body["tool"].as_str().unwrap_or_default();
                if !["turbo", "nx", "bazelac", "bazelcas", "gitlab"].contains(&tool) { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "not a tool SuperCI keeps" })).with_status(400)) }
                let hash = body["hash"].as_str().unwrap_or_default();
                match what {
                    "tool-get" => {
                        let Ok(Some(hit)) = cache::lookup(self.store, &access, hash, &[], tool, now).await else { return Ok(Response::json(&serde_json::json!({ "hit": false }))) };
                        let _ = cache::used(self.store, &hit, now).await;
                        let prefix = hit.entry.prefix(&access.ns);
                        let pieces = hit.entry.pieces.iter().map(|(p, size)| Ok(serde_json::json!({ "url": link("GET", &hit.entry.region, &format!("{prefix}/{p}"))?, "size": size }))).collect::<Result<Vec<_>>>()?;
                        Ok(Response::json(&serde_json::json!({ "hit": true, "size": hit.entry.size, "pieces": pieces, "meta": hit.entry.meta })))
                    }
                    "tool-begin" => match cache::begin(self.store, &access, hash, tool, &machine.region, now).await {
                        Ok((_, entry)) => Ok(Response::json(&serde_json::json!({ "ok": true, "url": link("PUT", &entry.region, &format!("{}/p00000", entry.prefix(&access.ns)))? }))),
                        Err(cache::Refused::Bad(e)) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": e })).with_status(400)),
                        // (Else it exists, or its job may only read, see `cache::tool_access`: said the same, so that a
                        // tool goes on as with one already kept.)
                        Err(_) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": "exists" })).with_status(409)),
                    },
                    _ => {
                        let Some((at, entry)) = cache::begun(self.store, &access, hash, tool).await? else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "no entry being saved" })).with_status(404)) };
                        // More pieces of a large one.
                        if what == "tool-sign" {
                            let Some(names) = cache::piece_names(&body["names"]) else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "piece names" })).with_status(400)) };
                            let urls = names.iter().map(|n| link("PUT", &entry.region, &format!("{}/{n}", entry.prefix(&access.ns)))).collect::<Result<Vec<_>>>()?;
                            return Ok(Response::json(&serde_json::json!({ "ok": true, "urls": urls })))
                        }
                        let pieces: Vec<(String, u64)> = match body["pieces"].as_array() {
                            Some(list) => list.iter().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_u64()?))).collect(),
                            None => vec![("p00000".into(), body["size"].as_u64().unwrap_or(0))],
                        };
                        let done = cache::finish_with(self.store, &at, &entry, pieces, body["meta"].as_str().map(str::to_string)).await?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "size": done.size })))
                    }
                }
            }
            // A copy of a GitHub job's artifact (kept at GitHub all the same), where the job ran: a cache entry of
            // the run's, under `cache::copy_key`, so the run's later jobs there read it here instead of from GitHub.
            "copy-begin" | "copy-sign" | "copy-finish" | "copy-get" | "copy-delete" => {
                let Some(key) = cache::copy_key(&access, body["name"].as_str().unwrap_or_default()) else { return refuse("no copy is kept of this job's artifacts") };
                let v = cache::COPY_VERSION;
                match what {
                    "copy-begin" => match cache::begin(self.store, &access, &key, v, &region, now).await {
                        Ok(_) => Ok(Response::json(&serde_json::json!({ "ok": true }))),
                        Err(cache::Refused::Exists) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": "exists" })).with_status(409)),
                        Err(cache::Refused::NoWrite) => refuse("this job may only read the cache"),
                        Err(cache::Refused::Bad(e)) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": e })).with_status(400)),
                    },
                    "copy-sign" | "copy-finish" => {
                        let Some((at, entry)) = cache::begun(self.store, &access, &key, v).await? else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "no copy being kept" })).with_status(404)) };
                        if what == "copy-sign" {
                            let Some(names) = cache::piece_names(&body["names"]) else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "piece names" })).with_status(400)) };
                            let prefix = entry.prefix(&access.ns);
                            let urls = names.iter().map(|n| link("PUT", &entry.region, &format!("{prefix}/{n}"))).collect::<Result<Vec<_>>>()?;
                            return Ok(Response::json(&serde_json::json!({ "ok": true, "urls": urls })))
                        }
                        let pieces: Vec<(String, u64)> = body["pieces"].as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_u64()?))).collect();
                        let producer = body["producer"].as_str().filter(|id| !id.is_empty()).map(str::to_string);
                        let done = cache::finish_with(self.store, &at, &entry, pieces, producer).await?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "size": done.size })))
                    }
                    "copy-get" => {
                        // (A copy in another region's bucket is slower to read than GitHub's, and AWS charges for
                        // what crosses regions: there, GitHub's.)
                        let Ok(Some(hit)) = cache::lookup(self.store, &access, &key, &[], v, now).await else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "no copy here" })).with_status(404)) };
                        if hit.entry.region != region { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": format!("the copy is in {}", hit.entry.region) })).with_status(404)) }
                        let _ = cache::used(self.store, &hit, now).await;
                        let prefix = hit.entry.prefix(&access.ns);
                        let pieces = hit.entry.pieces.iter().map(|(p, size)| Ok(serde_json::json!({ "url": link("GET", &hit.entry.region, &format!("{prefix}/{p}"))?, "size": size }))).collect::<Result<Vec<_>>>()?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "size": hit.entry.size, "producer": hit.entry.meta, "pieces": pieces })))
                    }
                    // Deleted at GitHub: the copy goes too (its pieces by the folder's or the bucket's own age rule).
                    _ => {
                        let (n, _) = cache::remove(self.store, &access.ns, Some(&key), None).await?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "removed": n })))
                    }
                }
            }
            // A run from a computer's artifacts (a job of GitHub's keeps them at GitHub).
            "artifact-begin" | "artifact-sign" | "artifact-finish" | "artifacts" | "artifact-get" | "artifact-delete" => {
                let Some(run) = access.run.clone() else { return refuse("a job of GitHub's keeps its artifacts at GitHub") };
                let (name, ns) = (body["name"].as_str().unwrap_or_default(), cache::artifact_ns(&run));
                let missing = || Ok(Response::json(&serde_json::json!({ "ok": false, "why": "no such artifact" })).with_status(404));
                match what {
                    "artifact-begin" => match cache::begin_artifact(self.store, &run, name, &region, self.artifact_keeper(&access).await?, now).await {
                        Ok(_) => Ok(Response::json(&serde_json::json!({ "ok": true }))),
                        Err(cache::Refused::Bad(e)) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": e })).with_status(400)),
                        // (Its only other refusal: any job of a run may keep artifacts.)
                        Err(_) => Ok(Response::json(&serde_json::json!({ "ok": false, "why": "an artifact of this name exists in the run" })).with_status(409)),
                    },
                    "artifact-sign" => {
                        let Some((_, entry)) = cache::artifact(self.store, &run, name, false).await? else { return missing() };
                        let Some(names) = cache::piece_names(&body["names"]) else { return Ok(Response::json(&serde_json::json!({ "ok": false, "why": "piece names" })).with_status(400)) };
                        let urls = names.iter().map(|n| link("PUT", &entry.region, &format!("{}/{n}", entry.prefix(&ns)))).collect::<Result<Vec<_>>>()?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "urls": urls })))
                    }
                    "artifact-finish" => {
                        let Some((at, entry)) = cache::artifact(self.store, &run, name, false).await? else { return missing() };
                        let pieces: Vec<(String, u64)> = body["pieces"].as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_u64()?))).collect();
                        let done = cache::finish(self.store, &at, &entry, pieces).await?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "id": cache::artifact_id(&done), "size": done.size })))
                    }
                    "artifacts" => {
                        let all = cache::artifacts(self.store, &run).await?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "artifacts": all.iter().map(|(n, e)| serde_json::json!({ "name": n, "id": cache::artifact_id(e), "size": e.size, "made": e.made })).collect::<Vec<_>>() })))
                    }
                    "artifact-get" => {
                        let Some((_, entry)) = cache::artifact(self.store, &run, name, true).await? else { return missing() };
                        let pieces = entry.pieces.iter().map(|(p, size)| Ok(serde_json::json!({ "url": link("GET", &entry.region, &format!("{}/{p}", entry.prefix(&ns)))?, "size": size }))).collect::<Result<Vec<_>>>()?;
                        Ok(Response::json(&serde_json::json!({ "ok": true, "id": cache::artifact_id(&entry), "size": entry.size, "pieces": pieces })))
                    }
                    _ => {
                        let Some((at, entry)) = cache::artifact(self.store, &run, name, true).await? else { return missing() };
                        self.store.delete(&at).await?;
                        // (Its pieces in the bucket: an artifact is never kept on one's own computer, so creds are there.)
                        for (creds, (p, _)) in creds.iter().flat_map(|c| entry.pieces.iter().map(move |p| (c, p))) { let _ = aws::s3(self.http, "DELETE", &aws::s3_url(&cache::bucket(&self.config.plane_id, &entry.region), &entry.region, &format!("{}/{p}", entry.prefix(&ns))), &entry.region, creds, vec![], &[], now).await; }
                        Ok(Response::json(&serde_json::json!({ "ok": true, "id": cache::artifact_id(&entry) })))
                    }
                }
            }
            _ => Ok(nothing_here()),
        }
    }

    /// The cache as it stands: its settings, each repository with what it keeps (its name, as GitHub has it, found
    /// once), and with `?repo=` (`owner/name`, or its id `gh…`) that repository's entries.
    async fn caches(&self, url: &url::Url) -> Result<Response> {
        let now = self.clock.now_ms();
        // (The images made of repositories' folders are kept as entries too, and are no repository's.)
        let (made, all): (Vec<_>, Vec<_>) = cache::list(self.store, None).await?.into_iter().partition(|l| kept_images::is_set(&l.ns));
        let mut repos: std::collections::BTreeMap<String, (usize, u64, u64)> = Default::default();
        for l in &all { let r = repos.entry(l.ns.clone()).or_default(); r.0 += 1; r.1 += l.entry.size; r.2 = r.2.max(l.entry.used.max(l.entry.made)) }
        let mut named = vec![];
        for (ns, (entries, bytes, used)) in &repos { named.push(serde_json::json!({ "id": ns, "name": self.cache_repo_name(ns).await, "entries": entries, "bytes": bytes, "used_ms": used })) }
        named.sort_by_key(|r| std::cmp::Reverse(r["bytes"].as_u64().unwrap_or(0)));
        let settings = &self.config.routing.cache;
        // Docker's images: the layers kept, in every region, and their files' bytes.
        let (mut layers, mut layer_bytes) = (0u64, 0u64);
        for (_, v) in self.store.list("layer:").await? { if let Ok(l) = serde_json::from_str::<crate::layers::Layer>(&v) { layers += 1; layer_bytes += l.bytes() } }
        let mut out = serde_json::json!({ "on": !settings.off, "size_gb": settings.size_gb(), "days": settings.days(), "max_age_days": cache::MAX_AGE_DAYS, "repos": named, "now_ms": now,
            "images": { "on": !settings.images_off, "layers": layers, "bytes": layer_bytes } });
        if !made.is_empty() { out["own_images"] = serde_json::json!({ "images": made.len(), "bytes": made.iter().map(|l| l.entry.size).sum::<u64>() }) }
        if let Some(want) = url.query_pairs().find(|(k, _)| k == "repo").map(|(_, v)| v.to_string()) {
            let ns = named.iter().find(|r| r["id"] == want.as_str() || r["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&want))).and_then(|r| r["id"].as_str().map(str::to_string));
            let entries: Vec<serde_json::Value> = all.iter().filter(|l| Some(&l.ns) == ns.as_ref()).map(|l| serde_json::json!({ "key": l.key, "scope": l.scope, "version": l.version,
                "bytes": l.entry.size, "made_ms": l.entry.made, "used_ms": l.entry.used.max(l.entry.made), "region": l.entry.region })).collect();
            out["entries"] = entries.into();
            out["repo"] = ns.map(serde_json::Value::from).unwrap_or(serde_json::Value::Null);
        }
        Ok(Response::json(&out))
    }

    /// A repository's name for the cache's id of it (`gh<GitHub's id>`), asked of GitHub once and kept.
    async fn cache_repo_name(&self, ns: &str) -> Option<String> {
        let key = format!("cachename:{ns}");
        if let Ok(Some(name)) = self.store.get(&key).await { return Some(name) }
        let id = ns.strip_prefix("gh")?;
        let now = self.clock.now_ms();
        for app in self.config.apps() {
            for i in github::installations(self.http, app, now).await.unwrap_or_default() {
                let Ok(token) = self.installation_token(app, i.id).await else { continue };
                if let Ok(r) = github::repository_by_id(self.http, &app.api(), &token, id).await {
                    if let Some(name) = r["full_name"].as_str() { let _ = self.store.put(&key, name.to_string()).await; return Some(name.to_string()) }
                }
            }
        }
        None
    }

    /// `POST /caches/delete` (the dashboard's): a repository's entries taken out, all of them or those with `key`
    /// (in `scope` only, when given), and their pieces deleted from the bucket.
    async fn caches_delete(&self, req: &Request, plane_url: &str) -> Result<Response> {
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let repo = body["repo"].as_str().unwrap_or_default();
        let ns = if repo.starts_with("gh") || repo.starts_with("gl") || repo.starts_with("local-") { repo.to_string() } else {
            let mut found = None;
            for l in cache::list(self.store, None).await? { if self.cache_repo_name(&l.ns).await.is_some_and(|n| n.eq_ignore_ascii_case(repo)) { found = Some(l.ns); break } }
            match found { Some(n) => n, None => return Ok(Response::json(&serde_json::json!({ "removed": 0 }))) }
        };
        let (removed, gone) = cache::remove(self.store, &ns, body["key"].as_str(), body["scope"].as_str()).await?;
        self.delete_objects(plane_url, gone).await?;
        Ok(Response::json(&serde_json::json!({ "removed": removed, "repo": ns })))
    }

    /// A computer asks for work (see `hosts::hello`). Now and then it asks what this CI is called and what is left until
    /// jobs come to it, too (`lacks: true`, see `skips`); a Mac, which Xcodes it lacks.
    async fn host_hello(&self, req: &Request) -> Result<Response> {
        let key = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default();
        let r = crate::hosts::hello(self.store, self.clock.now_ms(), key, &req.body).await?;
        let asks: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let (xcodes, lacks) = (asks["xcodes"] == true, asks["lacks"] == true);
        if r.status != 200 || !(xcodes || lacks) { return Ok(r) }
        let mut said: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
        let id = said["host"].as_str().unwrap_or_default().to_string();
        let hosts = crate::hosts::all(self.store).await?;
        // (Not known just now: not said, and it keeps what it was told before.)
        for h in hosts.iter().filter(|h| lacks && h.id == id) {
            if let Ok(l) = self.lacks(&self.address(&req.url), h).await { (said["name"], said["lacks"]) = (self.config.name().into(), l.into()) }
        }
        if !xcodes { return Ok(Response::json(&said)) }
        said["xcodes"] = self.xcodes_wanted(&hosts, Some(&id)).await?.into();
        let behind: Vec<serde_json::Value> = crate::hosts::behind(&hosts, self.clock.now_ms()).into_iter().filter(|b| b["id"] == id).collect();
        if !behind.is_empty() { said["xcodes_behind"] = behind.into() }
        Ok(Response::json(&said))
    }

    /// The Xcodes jobs ask for that a Mac lacks (one Mac: that it lacks), each with what it holds up (see `xcodes`).
    async fn xcodes_wanted(&self, hosts: &[crate::hosts::Host], host: Option<&str>) -> Result<Vec<serde_json::Value>> {
        let live = self.live_jobs().await?;
        let waiting: Vec<(String, String, &Job)> = live.iter().filter(|(_, j)| j.state == "waiting").filter_map(|(k, j)| Some((j.no_xcode.clone()?, k.clone(), j))).collect();
        Ok(crate::xcodes::shown(&crate::xcodes::all(self.store).await?, hosts, &waiting, host, self.clock.now_ms()))
    }

    /// The jobs stopped for want of an Xcode, run again: all, or those one Mac stopped. Never by itself: a job that
    /// stopped two days ago should not start because somebody installed an Xcode. GitHub takes one request for a run at a
    /// time, so several of one run are asked for as its failed jobs.
    async fn xcode_again(&self, req: &Request, host: Option<&str>) -> Result<Response> {
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let version = body["version"].as_str().unwrap_or_default();
        let kept = crate::xcodes::one(self.store, version).await?.unwrap_or_default();
        let mut runs: BTreeMap<(String, u64), Vec<(String, Job)>> = BTreeMap::new();
        let mut done: Vec<(String, Option<String>)> = vec![];
        for s in kept.stopped.iter().filter(|s| s.again_ms.is_none() && host.is_none_or(|h| h == s.host)) {
            match get_json::<Job>(self.store, &s.job).await? {
                Some(j) => runs.entry((format!("{}{}", j.gitlab, j.repo), if j.on_gitlab() { j.job_id } else { j.run_id })).or_default().push((s.job.clone(), j)),
                None => done.push((s.job.clone(), Some("its record is gone".into()))),
            }
        }
        for ((_, run), jobs) in runs {
            let j = &jobs[0].1;
            let asked = if j.on_gitlab() {
                match (self.gitlab_of(j), j.project_id) { (Some(gl), Some(project)) => gitlab::retry_job(self.http, gl, project, j.job_id).await, _ => Err("its GitLab is no longer connected".into()) }
            } else {
                match self.github_for(j).await {
                    Some((app, token)) if jobs.len() == 1 => github::rerun_job(self.http, &app.api(), &token, &j.repo, j.job_id).await,
                    Some((app, token)) => github::rerun_failed_jobs(self.http, &app.api(), &token, &j.repo, run).await,
                    None => Err("GitHub is not connected".into()),
                }
            };
            done.extend(jobs.iter().map(|(key, _)| (key.clone(), asked.as_ref().err().map(|e| e.chars().take(300).collect()))));
        }
        crate::xcodes::again(self.store, version, &done, self.clock.now_ms()).await?;
        let refused: Vec<serde_json::Value> = done.iter().filter_map(|(k, e)| e.as_ref().map(|e| serde_json::json!({ "job": k, "why": e }))).collect();
        Ok(Response::json(&serde_json::json!({ "ok": refused.is_empty(), "again": done.len() - refused.len(), "refused": refused })))
    }

    /// `POST /images/forget` (the dashboard's): what is kept of an image, everywhere, is not used again: the next job
    /// that names it makes it.
    async fn images_forget(&self, req: &Request, plane_url: &str) -> Result<Response> {
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let (name, repo) = (body["name"].as_str().unwrap_or_default(), body["repo"].as_str().unwrap_or_default());
        let all = crate::all_images::all(self.store, &crate::hosts::all(self.store).await?).await?;
        let Some(image) = all.iter().find(|i| i.name == name && i.repo == repo && !i.ours) else { return Ok(Response::json(&serde_json::json!({ "error": format!("Nothing is kept of an image {name} here") })).with_status(404)) };
        let (gone, versions) = crate::all_images::forget(self.store, image).await?;
        self.delete_objects(plane_url, gone).await?;
        Ok(Response::json(&serde_json::json!({ "ok": true, "versions": versions })))
    }

    /// The pieces of entries that are no more, deleted from their regions' buckets.
    async fn delete_objects(&self, plane_url: &str, gone: Vec<(String, Vec<String>)>) -> Result<()> {
        if gone.is_empty() { return Ok(()) }
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(()) };
        let (creds, now) = (self.aws_creds(plane_url, &a).await?, self.clock.now_ms());
        for (region, object) in gone.iter().flat_map(|(r, o)| o.iter().map(move |o| (r, o))).take(2000) {
            let _ = aws::s3(self.http, "DELETE", &aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, object), region, &creds, vec![], &[], now).await;
        }
        Ok(())
    }

    /// Once an hour: entries that go (see `cache::evict`) taken out, their pieces deleted from the bucket (what is not,
    /// the bucket's own rule removes within `cache::BUCKET_DAYS`), and machines' links past their time forgotten.
    async fn sweep_cache(&self, plane_url: &str, now: u64) -> Result<()> {
        let last = self.store.get("cache-swept").await?.and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        if now.saturating_sub(last) < 3_600_000 { return Ok(()) }
        self.store.put("cache-swept", now.to_string()).await?;
        for (k, v) in self.store.list("cachem:").await? {
            if serde_json::from_str::<cache::Machine>(&v).map(|m| before(m.until, now)).unwrap_or(true) { self.store.delete(&k).await? }
        }
        let mut gone = cache::evict(self.store, now, &self.config.routing.cache).await?;
        // The artifacts of runs from a computer that are no longer kept.
        for (k, v) in self.store.list("artifact:").await? {
            let run = k.split(':').nth(1).unwrap_or_default().to_string();
            if self.store.get(&format!("run:{run}")).await?.is_some() { continue }
            self.store.delete(&k).await?;
            if let Ok(e) = serde_json::from_str::<cache::Entry>(&v) { gone.push((e.region.clone(), e.pieces.iter().map(|(p, _)| format!("{}/{p}", e.prefix(&cache::artifact_ns(&run)))).collect())) }
        }
        // (What your own computers keep, each removes itself: see superci-host's `cache`.)
        gone.retain(|(region, _)| !crate::hosts::is_cache_region(region));
        if gone.is_empty() { return Ok(()) }
        let Some(a) = self.aws_connection().await?.filter(|a| a.connected) else { return Ok(()) };
        let creds = self.aws_creds(plane_url, &a).await?;
        for (region, objects) in gone.iter().flat_map(|(r, o)| o.iter().map(move |o| (r, o))).take(500) {
            let _ = aws::s3(self.http, "DELETE", &aws::s3_url(&cache::bucket(&self.config.plane_id, region), region, objects), region, &creds, vec![], &[], now).await;
        }
        Ok(())
    }
}

/// An id for a run from a computer or one of its jobs: above every id GitHub or GitLab gives (2^52 and up), and
/// below 2^53, so a number in JavaScript holds it whole (GitHub's actions print a run's id from one); one of 2^52 at
/// random, so runs started together never share one.
fn local_id() -> u64 {
    let r = crate::crypto::random_bytes(8);
    (1u64 << 52) | (u64::from_le_bytes([r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]]) & ((1u64 << 52) - 1))
}

/// A launcher's request with what the machine runs (its runner's settings), added to what it is asked for.
/// What starts a job's container (see `ControlPlane::container`), kept by the container's link: another can then be
/// started in its place. (`body`: what its launcher is asked for; none: the control plane's own runtime starts it.
/// `gpu`: the size's, which reads back without one.)
#[derive(Serialize, Deserialize, Clone)]
struct ContainerStart { place: String, name: String, job: String, minutes: u32, size: Size, #[serde(default)] gpu: Option<String>, body: serde_json::Value, order: serde_json::Value, #[serde(default)] image: Option<String> }

/// Whether a job asks for GitHub's small image, itself or with one of a folder on it.
fn small(spec: &Spec) -> bool { spec.small() }
/// Whether a job on a computer of one's own has the cache there: not a GitLab job in Docker, whose runner has GitLab's;
/// and only by an address nobody listens in on.
fn has_cache(off: bool, gitlab: bool, on_machine: bool, plane_url: &str) -> bool { !off && (!gitlab || on_machine) && (plane_url.starts_with("https://") || crate::io::local_test_address(plane_url)) }

#[test]
fn a_job_on_ones_own_computer_has_its_cache_where_it_can() {
    let (safe, open) = ("https://ci.example.com", "http://ci.example.com");
    assert!(has_cache(false, false, false, safe) && has_cache(false, true, true, safe) && has_cache(false, false, false, "http://127.0.0.1:9"));
    for not in [(true, false, false, safe), (false, true, false, safe), (false, false, false, open)] { assert!(!has_cache(not.0, not.1, not.2, not.3), "{not:?}") }
}

/// Where a provider's containers have GitHub's small image from.
fn small_at(provider: &str) -> String { if provider == "cloudflare" { crate::ours::slim_in_pieces() } else { crate::ours::slim() } }

/// How long a job on its way from one container to another is kept (sealed).
const HANDED_MS: u64 = 10 * 60_000;
/// What a container that was handed its job has said last, in place of its key.
const TAKEN: &str = "taken";
fn launch_at(token: &str) -> String { format!("snaplaunch:{token}") }
fn container_at(token: &str) -> String { format!("snapbox:{token}") }
fn next_at(token: &str) -> String { format!("snapnext:{token}") }

fn with_work(body: serde_json::Value, work: &Work) -> serde_json::Value {
    work.json().as_object().into_iter().flatten().fold(body, |mut body, (k, v)| { body[k] = v.clone(); body })
}

/// Where a page a GitHub job's runner wrote as it went is kept in the bucket, by its mark in the store
/// (`glive:<job>:<page>:<where in it>`).
fn live_object(id: &str, mark: &str) -> String {
    let mut rest = mark.strip_prefix(&format!("glive:{id}:")).unwrap_or_default().split(':');
    let (file, at) = (rest.next().unwrap_or_default(), rest.next().unwrap_or_default());
    format!("live/{id}/{file}-{at}")
}

/// Where a part of a run's working tree is kept in the bucket.
fn tree_object(tree: &str, part: u32) -> String { format!("runs/{tree}/{part:05}") }

/// A tree's part as kept (`region|object`; the region alone before bases were kept).
fn tree_place(kept: &str, tree: &str, part: u32) -> (String, String) {
    match kept.split_once('|') { Some((region, object)) => (region.to_string(), object.to_string()), None => (kept.to_string(), tree_object(tree, part)) }
}

/// The name pattern of the image a machine boots, from the control plane's own (`runs-on-v2.2-ubuntu24-full-x64-*`):
/// the Ubuntu asked for, else as GitHub's `ubuntu-latest` is now (24.04, 26.04 from 2026-11-19); Linux x64 or arm64,
/// Linux with NVIDIA's drivers for GPUs, or Windows.
pub fn image_pattern(base: &str, spec: &Spec, now: u64) -> String {
    let ubuntu = spec.ubuntu(now);
    let base = base.replace("ubuntu24", ubuntu);
    if spec.os() == "windows" { base.replace(&format!("-{ubuntu}-full-"), "-windows25-full-") }
    else if spec.gpu.is_some() { base.replace(&format!("-{ubuntu}-full-"), &format!("-{ubuntu}-gpu-")) }
    else if spec.arch() == "arm64" { base.replace("-x64-", "-arm64-") } else { base }
}

#[cfg(test)]
mod price_tests {
    use super::*;

    #[test]
    fn every_size_band_of_every_price_table_holds_from_its_first_cpu_to_its_last() {
        // (Each band: most CPUs, its price; the last for any more.)
        let tables: [(&[(u32, f64)], fn(u32) -> f64); 4] = [
            (&[(2, 0.006), (4, 0.012), (8, 0.022), (16, 0.042), (32, 0.082), (64, 0.162), (u32::MAX, 0.252)], |c| github_usd_per_minute(c, false, 0)),
            (&[(2, 0.005), (4, 0.008), (8, 0.014), (16, 0.026), (32, 0.050), (u32::MAX, 0.098)], |c| github_usd_per_minute(c, true, 0)),
            (&[(2, 0.010), (4, 0.022), (8, 0.042), (16, 0.082), (32, 0.162), (64, 0.322), (u32::MAX, 0.552)], |c| github_windows_usd_per_minute(c, 0)),
            (&[(2, 1.0), (4, 2.0), (8, 3.0), (16, 6.0), (32, 12.0), (u32::MAX, 12.0)], |c| gitlab_usd_per_minute(c, 0) / 0.01),
        ];
        for (table, price) in tables {
            let mut first = 0;
            for (most, want) in table {
                assert!((price(first) - want).abs() < 1e-12 && (price(*most) - want).abs() < 1e-12, "{first}..={most}: {} {}", price(first), price(*most));
                first = most.saturating_add(1);
            }
        }
        // As GitHub and GitLab list them.
        assert_eq!((github_usd_per_minute(2, false, 0), github_usd_per_minute(33, false, 0), github_usd_per_minute(65, false, 0)), (0.006, 0.162, 0.252));
        assert_eq!((github_usd_per_minute(3, true, 0), github_usd_per_minute(33, true, 0), github_windows_usd_per_minute(64, 0)), (0.008, 0.098, 0.322));
        assert_eq!((gitlab_usd_per_minute(0, 0), gitlab_usd_per_minute(16, 0), gitlab_usd_per_minute(96, 0)), (0.01, 0.06, 0.12));
        assert_eq!(github_gpu_usd_per_minute(0), 0.052);
    }

    #[test]
    fn every_cloudflare_location_is_taken_and_any_other_leaves_the_one_before() {
        for (l, _) in CLOUDFLARE_LOCATIONS {
            let mut c = Config::new("p".into());
            c.read_settings(&[("CF_LOCATION".into(), l.into())]);
            assert_eq!(c.cloudflare_location, l);
        }
        let mut c = Config::new("p".into());
        c.read_settings(&[("CF_LOCATION".into(), "nowhere".into())]);
        assert_eq!(c.cloudflare_location, "enam");
    }

    #[test]
    fn every_cloud_has_its_name_and_any_other_is_said_as_it_is() {
        for (id, name) in CLOUD_NAMES { assert_eq!(cloud_name(id), name) }
        assert_eq!((cloud_name("aws"), cloud_name(AWS_ON_DEMAND), cloud_name("machine")), ("AWS", "AWS on-demand", "machine"));
    }

    #[test]
    fn an_older_superci_changing_the_order_alone_moves_the_default_queue_with_it() {
        let q = |name: &str, order: &[&str]| Queue { name: name.into(), order: order.iter().map(|w| w.to_string()).collect(), ..Default::default() };
        let before_routing = Routing { order: vec![Pool::of("aws"), Pool::of("modal")], ..Default::default() };
        let before_records = Records { queues: vec![q("standard", &["aws", "modal"]), q("gpu", &["modal"])], ..Default::default() };
        // modal taken out by an older SuperCI: standard follows; gpu, another queue, keeps it.
        let (mut routing, mut records) = (Routing { order: vec![Pool::of("aws"), Pool { off: true, ..Pool::of("modal") }], ..Default::default() }, before_records.clone());
        keep_default((&before_routing, &before_records), &mut routing, &mut records, "standard");
        assert_eq!((records.queues[0].order.clone(), records.queues[1].order.clone()), (vec!["aws".to_string()], vec!["modal".to_string()]));
        // No queue kept: a default other than standard is refused; standard, or none, taken as it is.
        let (mut routing, mut records) = (Routing { default_queue: Some("gpu".into()), ..Default::default() }, Records::default());
        assert_eq!(queues_refused((&Routing::default(), &Records::default()), &mut routing, &mut records, q("standard", &[])).as_deref(), Some("no queue is called gpu: the default is one of the queues"));
        routing.default_queue = None;
        assert_eq!(queues_refused((&Routing::default(), &Records::default()), &mut routing, &mut records, q("standard", &[])), None);
        // A first queue made the default at once: standard is not kept beside it (nothing goes to it).
        let (mut routing, mut records) = (Routing { order: vec![Pool::of("aws")], default_queue: Some("gpu".into()), ..Default::default() }, Records { queues: vec![q("gpu", &["aws"])], ..Default::default() });
        assert_eq!(queues_refused((&Routing::default(), &Records::default()), &mut routing, &mut records, q("standard", &["aws"])), None);
        assert_eq!(records.queues.iter().map(|q| q.name.as_str()).collect::<Vec<_>>(), ["gpu"]);
    }

    #[test]
    fn a_queues_rules_take_a_run_or_say_why_not() {
        use crate::github::RunFacts;
        let run = |event: &str, branch: &str, path: &str, fork: bool| RunFacts { event: event.into(), branch: branch.into(), sha: "abc".into(), path: path.into(), fork };
        let release = Allow { branches: vec!["main".into()], tags: vec!["v*".into()], events: vec!["push".into(), "release".into(), "merge_group".into()], workflows: vec![".github/workflows/release.yml".into()], repos: vec!["acme/*".into()], ..Default::default() };
        let said = |a: &Allow, f: &RunFacts, tag: Option<bool>| a.refuses("release", "acme/app", f, tag).unwrap_or_default();
        assert_eq!(release.refuses("release", "acme/app", &run("push", "main", ".github/workflows/release.yml", false), None), None);
        assert_eq!(release.refuses("release", "acme/app", &run("push", "v1.2.0", ".github/workflows/release.yml", false), Some(true)), None, "a tag");
        // (A merge queue's run: its base branch is what is matched.)
        assert_eq!(release.refuses("release", "acme/app", &run("merge_group", "gh-readonly-queue/main/pr-7-abc", ".github/workflows/release.yml", false), None), None);
        assert!(said(&release, &run("push", "v1.2.0", ".github/workflows/release.yml", false), Some(false)).contains("takes branches main and tags v* only, and this is of v1.2.0"), "a branch named like a tag");
        assert!(said(&release, &run("push", "main", ".github/workflows/release.yml", true), None).contains("takes no pull request from a fork"));
        assert!(said(&release, &run("pull_request", "main", ".github/workflows/release.yml", false), None).contains("takes push, release, merge_group runs only, and this is a pull_request run"));
        assert!(said(&release, &run("push", "feature", ".github/workflows/release.yml", false), None).contains("this is of feature"));
        assert!(said(&release, &run("push", "main", ".github/workflows/ci.yml", false), None).contains("takes .github/workflows/release.yml only, and this is .github/workflows/ci.yml"));
        assert!(release.refuses("release", "other/app", &run("push", "main", ".github/workflows/release.yml", false), None).unwrap_or_default().contains("takes jobs of acme/* only, and this is other/app"));
        assert!(said(&release, &run("pull_request_target", "main", ".github/workflows/release.yml", false), None).contains("takes no pull_request_target run"));
        // No rules: anyone but a fork's run, unless forks are taken too.
        let open = Allow::default();
        assert!(!open.has_rules() && release.has_rules());
        assert_eq!((open.refuses("q", "a/b", &run("pull_request_target", "x", "y", false), None), Allow { forks: true, ..Default::default() }.refuses("q", "a/b", &run("pull_request", "x", "y", true), None)), (None, None));
        assert!(open.refuses("q", "a/b", &run("pull_request", "x", "y", true), None).is_some());
        // Patterns.
        for (p, n, held) in [("v*", "v1", true), ("v*", "x1", false), ("release/*", "release/2026", true), ("*", "", true), ("a*b*c", "aXbYc", true), ("a*b*c", "aXc", false), ("main", "main", true), ("main", "mainx", false), ("*-rc", "1-rc", true), ("a*a", "a", false), ("*-rc", "1-rx", false), ("ab*", "a", false), ("a*bc*bc*d", "abcbcd", true), ("a*bc*bc*d", "abcd", false), ("*x*y*", "-y-x-", false)] {
            assert_eq!(glob(p, n), held, "{p} {n}");
        }
        // Any one rule alone is rules.
        for a in [Allow { repos: vec!["a/b".into()], ..Default::default() }, Allow { branches: vec!["m".into()], ..Default::default() }, Allow { tags: vec!["v".into()], ..Default::default() },
            Allow { events: vec!["push".into()], ..Default::default() }, Allow { workflows: vec!["w".into()], ..Default::default() }] { assert!(a.has_rules(), "{a:?}") }
        // Branches alone, or tags alone: each says only its own; a ref not known to be a tag or a branch is either.
        let branches = Allow { branches: vec!["main".into()], ..Default::default() };
        let tags = Allow { tags: vec!["v*".into()], ..Default::default() };
        assert_eq!(said(&branches, &run("push", "v1", "w", false), None), "release takes branches main only, and this is of v1");
        assert_eq!(said(&tags, &run("push", "main", "w", false), None), "release takes tags v* only, and this is of main");
        assert_eq!((tags.refuses("release", "acme/app", &run("push", "v1", "w", false), None), branches.refuses("release", "acme/app", &run("push", "main", "w", false), Some(false))), (None, None));
        // A fork's run where forks are taken, a repository the rules take: held by the others.
        let forks = Allow { forks: true, repos: vec!["acme/app".into()], ..Default::default() };
        assert_eq!(forks.refuses("q", "acme/app", &run("pull_request", "x", "w", true), None), None);
        // A GitLab job (no workflow file) in a queue naming workflows.
        assert_eq!(said(&Allow { workflows: vec!["w".into()], branches: vec!["main".into()], ..Default::default() }, &run("push", "main", "", false), None), "release takes the workflows w only, and a GitLab job has none");
    }

    /// A queue renamed keeps its names as it was, the latest first, none twice, the one it takes back not among them,
    /// and so many at most; sums kept by a name it had are its own, under its name now.
    #[test]
    fn a_renamed_queue_keeps_its_former_names_and_what_they_hold() {
        let q = Queue { name: "release".into(), order: vec!["aws".into()], max_jobs: Some(2), ..Default::default() };
        let r = renamed(&q, "deploy");
        assert_eq!((r.name.as_str(), r.was.clone(), r.order.clone(), r.max_jobs), ("deploy", vec!["release".to_string()], vec!["aws".to_string()], Some(2)));
        let r = renamed(&renamed(&r, "ship"), "release");
        assert_eq!((r.name.as_str(), r.was.clone()), ("release", vec!["ship".to_string(), "deploy".to_string()]));
        let many = (0..12).fold(q.clone(), |q, i| renamed(&q, &format!("r{i}")));
        assert_eq!((many.name.as_str(), many.was.len(), many.was[0].as_str()), ("r11", MAX_FORMER_NAMES, "r10"));
        let queues = vec![r.clone(), Queue { name: "standard".into(), ..Default::default() }];
        assert_eq!((now_named("deploy", &queues), now_named("release", &queues), now_named("gone", &queues)), ("release".to_string(), "release".to_string(), "gone".to_string()));
        let sums: HashMap<String, f64> = [("deploy", 1.0), ("ship", 2.0), ("release", 4.0), ("standard", 8.0), ("gone", 16.0)].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        assert_eq!(by_queue(&sums, &r), 7.0);
        let now = by_name_now(sums, &queues);
        assert_eq!((now.get("release"), now.get("standard"), now.get("gone"), now.get("ship")), (Some(&7.0), Some(&8.0), Some(&16.0), None));
    }

    #[test]
    fn minutes_are_said_as_a_person_says_them() {
        assert_eq!([1, 2, 60, 61, 90, 120, 125].map(minutes_said), ["1 minute", "2 minutes", "1 hour", "1 hour 1 minute", "1 hour 30 minutes", "2 hours", "2 hours 5 minutes"]);
    }

    #[test]
    fn queues_that_cannot_be_are_refused_as_written() {
        let q = |name: &str, order: &[&str]| Queue { name: name.into(), order: order.iter().map(|w| w.to_string()).collect(), allow: Allow { forks: true, ..Default::default() }, ..Default::default() };
        let routing = Routing { order: vec![Pool::of("aws")], ..Default::default() };
        let refused = |queues: Vec<Queue>, runners: Vec<RunnerRecord>| { let (mut r, mut rec) = (routing.clone(), Records { queues, runners, ..Default::default() }); queues_refused((&routing, &Records::default()), &mut r, &mut rec, q("standard", &["aws"])) };
        assert_eq!(refused(vec![q("standard", &["aws"]), q("gpu", &[]), q("gpu", &[])], vec![]).as_deref(), Some("gpu is named twice"));
        // A name it had: no queue's now, nor another's before, a name a queue could have; at most so many kept.
        let was = |name: &str, was: &[&str]| Queue { was: was.iter().map(|w| w.to_string()).collect(), ..q(name, &[]) };
        assert_eq!(refused(vec![q("standard", &["aws"]), was("gpu", &["cuda", "old"])], vec![]), None);
        // (As many as are kept, and no more: taken.)
        assert_eq!(refused(vec![q("standard", &["aws"]), was("gpu", &["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8"])], vec![]), None);
        for (queues, said) in [(vec![q("standard", &["aws"]), was("gpu", &["standard"])], "gpu: standard cannot be a name it had"), (vec![q("standard", &["aws"]), was("gpu", &["old"]), was("cpu", &["old"])], "cpu: old cannot be a name it had"),
            (vec![q("standard", &["aws"]), was("gpu", &["Old"])], "gpu: Old cannot be a name it had"), (vec![q("standard", &["aws"]), was("gpu", &["gpu"])], "gpu: gpu cannot be a name it had"),
            (vec![q("standard", &["aws"]), was("gpu", &["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9"])], "gpu: it keeps 8 former names at most")] {
            assert!(refused(queues.clone(), vec![]).is_some_and(|w| w.starts_with(said)), "{queues:?}: {:?}", refused(queues.clone(), vec![]));
        }
        // A further runner there is, one deleted (its record kept), one of every CI's not in the order.
        let there_record = || RunnerRecord { name: "modal-x".into(), account: "modal".into(), gone: false, on_demand: false, function: false };
        let gone = RunnerRecord { name: "modal-gpu".into(), gone: true, ..there_record() };
        let there = RunnerRecord { name: "modal-two".into(), gone: false, ..gone.clone() };
        assert_eq!(refused(vec![q("standard", &["aws"]), q("gpu", &["modal-gpu"])], vec![gone.clone()]).as_deref(), Some("gpu: no runner called modal-gpu"));
        // (One a queue had, by its name then: still its own, renamed; not another queue's.)
        let before = Records { queues: vec![q("standard", &["aws"]), q("gpu", &["modal-gpu"])], ..Default::default() };
        let after = |queue: Queue| { let (mut r, mut rec) = (routing.clone(), Records { queues: vec![q("standard", &["aws"]), queue], runners: vec![gone.clone()], ..Default::default() }); queues_refused((&routing, &before), &mut r, &mut rec, q("standard", &["aws"])) };
        assert_eq!((after(renamed(&q("gpu", &["modal-gpu"]), "cuda")), after(q("gpu", &["modal-gpu"]))), (None, None));
        assert_eq!(after(q("cuda", &["modal-gpu"])).as_deref(), Some("cuda: no runner called modal-gpu"));
        assert_eq!(after(q("gpu", &["modal-gpu", "modal-old"])).as_deref(), Some("gpu: no runner called modal-old"));
        assert_eq!(refused(vec![q("standard", &["aws"]), q("gpu", &["modal-two", "modal", "aws-on-demand"])], vec![there]), None);
        // (A further runner of another name looked at first: only its own word is it.)
        let other = RunnerRecord { name: "modal-other".into(), ..there_record() };
        assert_eq!(refused(vec![q("standard", &["aws"]), q("gpu", &["modal-two"])], vec![other.clone(), RunnerRecord { name: "modal-two".into(), ..there_record() }]), None);
        assert_eq!(refused(vec![q("standard", &["aws"]), q("gpu", &["modal-two"])], vec![other]).as_deref(), Some("gpu: no runner called modal-two"));
        // Workflows: with branches, or with tags, held; alone, refused.
        let wf = |b: &[&str], t: &[&str]| Queue { allow: Allow { workflows: vec!["w.yml".into()], branches: b.iter().map(|x| x.to_string()).collect(), tags: t.iter().map(|x| x.to_string()).collect(), ..Default::default() }, ..q("gpu", &["aws"]) };
        assert_eq!((refused(vec![q("standard", &["aws"]), wf(&["main"], &[])], vec![]), refused(vec![q("standard", &["aws"]), wf(&[], &["v*"])], vec![])), (None, None));
        assert!(refused(vec![q("standard", &["aws"]), wf(&[], &[])], vec![]).is_some_and(|w| w.starts_with("gpu: workflows hold only with branches or tags")));
        // Its machine: past its largest, refused; one some of its runners run, taken; one none runs, refused.
        let sized = |order: &[&str], cpu: u32, max: Option<u32>| Queue { machine: crate::spec::Spec { cpu: Some(cpu), ..Default::default() }, max_cpu: max, ..q("gpu", order) };
        let routing2 = Routing { order: vec![Pool::of("aws"), Pool::of("cloudflare")], ..Default::default() };
        let check = |queue: Queue| { let (mut r, mut rec) = (routing2.clone(), Records { queues: vec![q("standard", &["aws"]), queue], ..Default::default() }); queues_refused((&routing2, &Records::default()), &mut r, &mut rec, q("standard", &["aws"])) };
        assert_eq!(check(sized(&["aws"], 16, Some(8))).as_deref(), Some("gpu: its machine has 16 CPUs, more than its largest machine (8)"));
        assert_eq!((check(sized(&["aws"], 8, Some(8))), check(sized(&["cloudflare", "aws"], 16, None)), check(sized(&["cloudflare"], 8, None))), (None, None, None));
        assert_eq!(check(sized(&["cloudflare"], 16, None)).as_deref(), Some("gpu: none of its runners runs its machine (Cloudflare runs at most 8 CPU)"));
        // (Beside a runner service with no machine that large: refused all the same, said of the cloud alone.)
        let served = Routing { order: vec![Pool::of("cloudflare"), Pool::of("blacksmith")], ..Default::default() };
        let beside = |cpu: u32| { let (mut r, mut rec) = (served.clone(), Records { queues: vec![q("standard", &["cloudflare"]), sized(&["cloudflare", "blacksmith"], cpu, None)], ..Default::default() }); queues_refused((&served, &Records::default()), &mut r, &mut rec, q("standard", &["cloudflare"])) };
        assert_eq!((beside(16), beside(500).as_deref()), (None, Some("gpu: none of its runners runs its machine (Cloudflare runs at most 8 CPU)")));
        // macOS: on your own computers, or on GitHub's, alone or beside a cloud that has none; on clouds alone, refused.
        let mac = |order: &[&str]| {
            let queue = Queue { machine: crate::spec::Spec { os: Some("macos".into()), ..Default::default() }, ..q("mac", order) };
            let routing = Routing { order: ["aws", "github", "office"].map(Pool::of).to_vec(), ..Default::default() };
            let (mut r, mut rec) = (routing.clone(), Records { queues: vec![q("standard", &["aws"]), queue], runners: vec![RunnerRecord { name: "office".into(), account: "office".into(), ..there_record() }],
                accounts: vec![Account { name: "office".into(), provider: crate::hosts::PROVIDER.into(), cloud_id: None }], ..Default::default() });
            queues_refused((&routing, &Records::default()), &mut r, &mut rec, q("standard", &["aws"]))
        };
        assert_eq!([&["office"][..], &["aws", "office"], &["github"], &["aws", "github"]].map(mac), [None, None, None, None]);
        assert!(mac(&["aws"]).is_some_and(|w| w.starts_with("mac: none of its runners runs its machine (AWS runs")), "{:?}", mac(&["aws"]));
        let at_most = Queue { allow: Allow { branches: vec!["x".repeat(200)], ..Default::default() }, ..q("gpu", &["aws"]) };
        assert_eq!(refused(vec![q("standard", &["aws"]), at_most], vec![]), None);
        let long = Queue { allow: Allow { branches: vec!["x".repeat(201)], ..Default::default() }, ..q("gpu", &["aws"]) };
        assert!(refused(vec![q("standard", &["aws"]), long], vec![]).is_some_and(|w| w.starts_with("gpu: a rule is empty or longer than 200 characters")));
        // A queue kept by a newer SuperCI with what this one does not know: its jobs refused, said so.
        let mut config = Config::new("p".into());
        let mut newer = q("standard", &["aws"]);
        newer.allow.other.insert("teams".into(), serde_json::json!(["eu"]));
        config.records.queues = vec![newer];
        assert!(config.queue_for(None).unwrap_err().contains("has settings a newer SuperCI made"));
    }

    #[test]
    fn every_gpu_a_job_may_ask_for_has_its_modal_price_and_anything_else_costs_nothing() {
        for gpu in crate::spec::GPUS { assert!(modal_gpu_usd_per_hour(Some(gpu), 0) > 0.0, "{gpu}") }
        assert_eq!((modal_gpu_usd_per_hour(Some("a10g"), 0), modal_gpu_usd_per_hour(None, 0), modal_gpu_usd_per_hour(Some("v100"), 0)), (0.000275 * 3600.0, 0.0, 0.0));
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    /// The check a release runs before it moves the pins (scripts/image-check.yml) has a job on each kind pinned, and
    /// none on a kind not pinned: a kind added to the pins is checked, and the check does not drift from what jobs boot.
    #[test]
    fn the_image_check_boots_each_pinned_kind_of_image_once() {
        let workflow = crate::workflow::parse(include_str!("../../../scripts/image-check.yml")).unwrap();
        let jobs = workflow.get("jobs").unwrap().pairs();
        let mut kinds: Vec<String> = jobs.iter().map(|(name, job)| {
            let name = name.text().unwrap();
            let label = job.get("runs-on").and_then(|l| l.text()).unwrap_or_else(|| panic!("{name} has a label"));
            let spec = Spec::parse(label, "superci").unwrap().unwrap_or_else(|e| panic!("{name}: {e}"));
            aws::image_flavor(&image_pattern(&Config::new("p".into()).image_name, &spec, 0)).to_string()
        }).collect();
        kinds.sort();
        let mut pinned: Vec<String> = aws::IMAGE_BUILDS.iter().map(|(k, _)| k.to_string()).collect();
        pinned.sort();
        assert_eq!(kinds, pinned);
    }

    #[test]
    fn a_machine_boots_the_ubuntu_it_asks_for_else_ubuntu_latest_with_its_arch_gpu_or_windows() {
        let base = "runs-on-v2.2-ubuntu24-full-x64-*";
        let at = |label: &str, now: u64| image_pattern(base, &Spec::parse(label, "superci").unwrap().unwrap(), now);
        let after = crate::spec::UBUNTU_26_FROM_MS;
        assert_eq!((at("superci", after - 1), at("superci", after)), ("runs-on-v2.2-ubuntu24-full-x64-*".into(), "runs-on-v2.2-ubuntu26-full-x64-*".into()));
        assert_eq!(at("superci/arch=arm64/image=ubuntu24", after), "runs-on-v2.2-ubuntu24-full-arm64-*");
        assert_eq!(at("superci/gpu=t4", after), "runs-on-v2.2-ubuntu26-gpu-x64-*");
        assert_eq!(at("superci/os=windows", after), "runs-on-v2.2-windows25-full-x64-*");
    }
}

#[cfg(test)]
mod run_tests {
    use super::*;
    use crate::expression::{Contexts, Status};
    use serde_json::json;

    #[test]
    fn what_needed_jobs_say_is_their_results_and_outputs_and_a_calls_its_workflows() {
        let called: std::collections::BTreeMap<String, crate::workflow::Node> = [(".github/workflows/lib.yml".to_string(), crate::workflow::parse(
            "on:\n  workflow_call:\n    outputs:\n      v:\n        value: ${{ jobs.a.outputs.v }}\n      unsaid:\n        description: no value\n jobs: {}\n".replace("\n jobs", "\njobs").as_str()).unwrap())].into_iter().collect();
        let jobs = vec![
            json!({ "key": "build", "result": "success", "outputs": { "x": "1" } }),
            json!({ "key": "lib/a", "call": "lib", "job_key": "a", "source": ".github/workflows/lib.yml", "result": "success", "outputs": { "v": "7" } }),
            json!({ "key": "lib/b", "call": "lib", "job_key": "b", "source": ".github/workflows/lib.yml", "result": "failure" }),
            json!({ "key": "stopped", "result": "cancelled" }),
        ];
        let (needs, status, good) = needs_said(&jobs, &["build".into()], None, &called);
        assert_eq!((needs["build"].clone(), status, good), (json!({ "result": "success", "outputs": { "x": "1" } }), Status::Success, true));
        // A call: its workflow's outputs from its jobs' (one without a value says nothing), failed as one of them did.
        let (needs, status, good) = needs_said(&jobs, &["lib".into()], None, &called);
        assert_eq!((needs["lib"].clone(), status, good), (json!({ "result": "failure", "outputs": { "v": "7" } }), Status::Failure, false));
        let (_, status, _) = needs_said(&jobs, &["stopped".into(), "build".into()], None, &called);
        assert_eq!(status, Status::Cancelled);
        // A job none of whose jobs is in the run (its matrix had none): skipped, with no outputs. Within a call, its
        // own jobs are named as there.
        let (needs, _, good) = needs_said(&jobs, &["lib/none".into()], Some("lib"), &called);
        assert_eq!((needs["none"].clone(), good), (json!({ "result": "skipped", "outputs": {} }), false));
    }

    #[test]
    fn a_called_workflows_inputs_are_typed_as_it_says_and_one_that_cannot_be_read_is_refused() {
        let values = serde_json::Map::new();
        let c = Contexts { values: &values, status: Status::Success };
        let part = |inputs: &str| crate::workflow::parse(&format!("inputs:\n{inputs}")).unwrap();
        let with = |w: &str| crate::workflow::parse(w).unwrap();
        let p = part("  n:\n    type: number\n  b:\n    type: boolean\n  s:\n    default: ${{ 1 }}\n  ? [odd]\n  : x\n");
        assert_eq!(call_inputs(Some(&p), Some(&with("n: ' 3 '\nb: 'true'\nother:\n  a: map\n")), &c).unwrap(), json!({ "n": 3.0, "b": true, "s": "1" }));
        assert_eq!(call_inputs(Some(&p), Some(&with("n: three\n")), &c).unwrap()["n"], "three", "a number that is none is kept as given");
        assert!(call_inputs(Some(&part("  s:\n    default: ${{ ) }}\n")), None, &c).is_err(), "a default that is no expression");
        assert!(call_inputs(Some(&p), Some(&with("n: ${{ ) }}\n")), &c).is_err(), "a given value that is no expression");
        assert_eq!(call_inputs(Some(&part("  r:\n    required: true\n")), None, &c).unwrap_err(), "the called workflow's input r is required, and not given");
        assert_eq!(call_inputs(None, None, &c).unwrap(), json!({}));
    }

    #[test]
    fn a_read_keys_name_says_when_it_expires_and_a_runners_log_holds_its_job_message() {
        let hash = "a".repeat(64);
        assert!(read_key("READ_KEY_1800000000", &hash).is_none(), "no name after its time");
        assert_eq!(read_key("READ_KEY_1800000000_AGENT", &hash).map(|k| k.0), Some(1_800_000_000_000));
        assert_eq!(worker_message(b"[2026] Job message:\n {\"a\": 1}\nmore"), Some(json!({ "a": 1 })));
        assert_eq!((worker_message(b"no message here"), worker_message(b"Job message: none"), worker_message(b"Job message: {not json")), (None, None, None));
    }
}

#[cfg(test)]
mod keep_tests {
    use super::*;
    use serde_json::json;

    /// The store, in memory.
    #[derive(Default)]
    struct Mem(RefCell<std::collections::BTreeMap<String, String>>);
    #[async_trait::async_trait(?Send)]
    impl Store for Mem {
        async fn get(&self, k: &str) -> Result<Option<String>> { Ok(self.0.borrow().get(k).cloned()) }
        async fn put(&self, k: &str, v: String) -> Result<()> { self.0.borrow_mut().insert(k.into(), v); Ok(()) }
        async fn put_if_absent(&self, k: &str, v: String) -> Result<bool> { if self.0.borrow().contains_key(k) { return Ok(false) } self.0.borrow_mut().insert(k.into(), v); Ok(true) }
        async fn swap(&self, k: &str, was: Option<&str>, v: String) -> Result<bool> { crate::io::swap_in_two_steps(self, k, was, v).await }
        async fn delete(&self, k: &str) -> Result<()> { self.0.borrow_mut().remove(k); Ok(()) }
        async fn list(&self, p: &str) -> Result<Vec<(String, String)>> { Ok(self.0.borrow().iter().filter(|(k, _)| k.starts_with(p)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
    }
    struct Nowhere;
    #[async_trait::async_trait(?Send)]
    impl Http for Nowhere { async fn send(&self, r: Request) -> Result<Response> { panic!("nothing is asked of {}", r.url) } }
    struct At;
    impl Clock for At { fn now_ms(&self) -> u64 { 1_790_000_000_000 } }
    struct Never;
    #[async_trait::async_trait(?Send)]
    impl Timer for Never { async fn wake_in(&self, _ms: u64) -> Result<()> { Ok(()) } }

    /// A copy of a job read before another request wrote that a machine coming is for job 1 (`for_job`): written, it
    /// keeps that while the job has neither begun nor ended, and lets it go once it has either.
    #[test]
    fn a_copy_read_before_keeps_which_job_a_coming_machine_is_for_only_while_its_own_has_not_begun_or_ended() {
        let job = |extra: serde_json::Value| -> Job {
            let mut j = json!({ "job_id": 2, "run_id": 3, "repo": "acme/app", "state": "waiting", "at_ms": 1_789_999_000_000u64, "installation_id": 42, "cloud": "", "seen_in_progress": false, "label": "superci" });
            j.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(j).unwrap()
        };
        let (config, cache) = (Config::new("p".into()), Cache::default());
        let written = |copy: Job| {
            let store = Mem::default();
            store.0.borrow_mut().insert("job:2".into(), serde_json::to_string(&job(json!({ "for_job": 1, "began": true, "rev": 3 }))).unwrap());
            let plane = ControlPlane { store: &store, http: &Nowhere, clock: &At, timer: &Never, config: &config, cache: &cache, containers: None };
            futures::executor::block_on(plane.keep("job:2", &copy)).unwrap();
            let kept: Job = serde_json::from_str(&store.0.borrow()["job:2"]).unwrap();
            kept.for_job
        };
        assert_eq!(written(job(json!({ "rev": 1 }))), Some(1), "still waiting: kept");
        // Placed again by a request that read it before: kept too, by its copy as well, which is written again.
        {
            let store = Mem::default();
            store.0.borrow_mut().insert("job:2".into(), serde_json::to_string(&job(json!({ "for_job": 1, "began": true, "rev": 3 }))).unwrap());
            let plane = ControlPlane { store: &store, http: &Nowhere, clock: &At, timer: &Never, config: &config, cache: &cache, containers: None };
            let mut copy = job(json!({ "rev": 1, "state": "launched" }));
            futures::executor::block_on(plane.unplace("job:2", &mut copy, "its machine never came")).unwrap();
            let kept: Job = serde_json::from_str(&store.0.borrow()["job:2"]).unwrap();
            assert_eq!((kept.state.as_str(), kept.for_job, kept.began, copy.for_job, copy.began), ("waiting", Some(1), true, Some(1), true));
        }
        // Written again by the same request, as a start does several times: kept all the same.
        let store = Mem::default();
        store.0.borrow_mut().insert("job:2".into(), serde_json::to_string(&job(json!({ "for_job": 1, "began": true, "rev": 3 }))).unwrap());
        let plane = ControlPlane { store: &store, http: &Nowhere, clock: &At, timer: &Never, config: &config, cache: &cache, containers: None };
        let mut copy = job(json!({ "rev": 1 }));
        for state in ["launching", "waiting"] {
            copy.state = state.into();
            futures::executor::block_on(plane.keep_own("job:2", &mut copy)).unwrap();
            let kept: Job = serde_json::from_str(&store.0.borrow()["job:2"]).unwrap();
            assert_eq!((kept.state.as_str(), kept.for_job, kept.began, copy.for_job, copy.began), (state, Some(1), true, Some(1), true));
        }
        assert_eq!(written(job(json!({ "rev": 1, "state": "running", "seen_in_progress": true }))), None, "begun: let go");
        assert_eq!(written(job(json!({ "rev": 1, "state": "done", "ended_ms": 1_790_000_000_000u64 }))), None, "ended: let go");
    }

    /// GitHub, which answers everything with one status, and what it was asked.
    struct GitHub(u16, RefCell<Vec<String>>);
    #[async_trait::async_trait(?Send)]
    impl Http for GitHub { async fn send(&self, r: Request) -> Result<Response> { self.1.borrow_mut().push(format!("{} {}", r.method, r.url)); Ok(Response::text(self.0, "")) } }

    /// A job that was over before the machine started for it was written down (cancelled as it started, say): that
    /// machine is ended. Not once it runs another job, as its runner's name says here, or GitHub, which takes back no
    /// runner that runs one: it was ended under that job.
    #[test]
    fn a_machine_started_for_a_job_that_is_over_by_then_is_ended_unless_it_runs_another() {
        let job = |more: serde_json::Value| -> Job {
            let mut j = json!({ "job_id": 2, "run_id": 3, "repo": "acme/app", "at_ms": 1_789_999_000_000u64, "installation_id": 42, "cloud": "", "seen_in_progress": false, "label": "superci" });
            j.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value(j).unwrap()
        };
        let mut config = Config::new("p".into());
        config.app = Some(App { id: 1, slug: "acme".into(), pem: String::new(), webhook_secret: String::new(), owner: "acme".into(), owner_is_org: true, host: None });
        let over = serde_json::to_string(&job(json!({ "state": "cancelled", "ended_ms": 1_789_999_900_000u64, "rev": 3 }))).unwrap();
        let started = job(json!({ "state": "launched", "cloud": "machine", "machine_id": "mac/one", "runner": "superci-p-2", "runner_id": 5, "rev": 1 }));
        // (Its machine, on a computer: an offer there, gone once it is stopped.)
        let offer = json!({ "name": "one", "job": "2", "work": {}, "cpu": 2, "ram_gb": 4, "disk_gb": 8, "at_ms": 1, "counted_mb": 4096 }).to_string();
        for (runs, github, asked, left) in [("7", 204, 0, true), ("2", 422, 1, true), ("2", 204, 1, false)] {
            let store = Mem::default();
            for (k, v) in [("job:2", over.as_str()), ("runner:superci-p-2", runs), ("hwork:mac:one", offer.as_str())] { store.0.borrow_mut().insert(k.into(), v.into()); }
            let (cache, http) = (Cache::default(), GitHub(github, RefCell::default()));
            cache.tokens.borrow_mut().insert(42, ("t".into(), 1_800_000_000_000));
            let plane = ControlPlane { store: &store, http: &http, clock: &At, timer: &Never, config: &config, cache: &cache, containers: None };
            futures::executor::block_on(plane.keep("job:2", &started)).unwrap();
            assert_eq!((http.1.borrow().len(), store.0.borrow().contains_key("hwork:mac:one")), (asked, left), "its runner known by job {runs}, GitHub answering {github}: {:?}", http.1.borrow());
            assert_eq!(store.0.borrow()["job:2"], over, "the ended job's record stays as it is");
        }
    }

    /// A sweep that takes a job for left by its machine (its start cut off, it seems) and places it again, while that
    /// start goes on after all and writes the machine it got: the job keeps that one, and none is started beside it.
    #[test]
    fn a_job_placed_again_by_what_was_read_before_it_got_another_machine_keeps_that_one() {
        let job = |rev: u64, machine: Option<&str>, state: &str| -> Job {
            serde_json::from_value(json!({ "job_id": 2, "run_id": 3, "repo": "acme/app", "state": state, "at_ms": 1_789_999_000_000u64, "installation_id": 42, "cloud": "", "seen_in_progress": false, "label": "superci",
                "rev": rev, "machine_id": machine })).unwrap()
        };
        let (config, cache) = (Config::new("p".into()), Cache::default());
        for (holds, stands) in [(Some("new"), true), (None, false)] {
            let store = Mem::default();
            let was = serde_json::to_string(&job(3, holds, "launched")).unwrap();
            store.0.borrow_mut().insert("job:2".into(), was.clone());
            let plane = ControlPlane { store: &store, http: &Nowhere, clock: &At, timer: &Never, config: &config, cache: &cache, containers: None };
            futures::executor::block_on(plane.again("https://plane.example", "job:2", &mut job(1, None, "launching"), "its machine's start was cut off; trying again")).unwrap();
            assert_eq!(store.0.borrow()["job:2"] == was, stands, "holding {holds:?}: {}", store.0.borrow()["job:2"]);
        }
    }
}
