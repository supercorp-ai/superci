//! Where each job's time went: a record of every job GitHub says has ended, whatever ran it (a machine of SuperCI's, a
//! runner service, GitHub's own), from its `workflow_job` event alone: its wait, its steps' times, where it ran. What
//! its `superci-cache` moved (caches and artifacts: how much, how fast, from where) is kept beside it as it happens.
//! Kept 30 days, by the job's key (repository, workflow, job: a matrix leg's name says its leg), the newest last, for
//! placement to learn from (nothing runs anywhere only to learn), and shown with the job.

use crate::io::{get_json, Result, Store};
use serde::{Deserialize, Serialize};

/// How long a record is kept.
pub const KEPT_MS: u64 = 30 * 86_400_000;
/// The most transfers shown of one job (a job that moves more shows its first ones and counts the rest).
pub const MOVED_MAX: usize = 100;

/// One step: its name, how it ended, when it began after the job did, and how long it took (ms).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Step { pub name: String, #[serde(default, skip_serializing_if = "Option::is_none")] pub conclusion: Option<String>, pub at_ms: u64, pub ms: u64 }

/// A job's record.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Record {
    pub job_id: u64, pub run_id: u64, pub attempt: u32, pub repo: String, pub workflow: String, pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub conclusion: Option<String>,
    /// When GitHub made it, began it and ended it (ms).
    pub queued_ms: u64, pub started_ms: u64, pub ended_ms: u64,
    /// The runner it ran on, by name, and the labels it asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub runner: Option<String>,
    #[serde(default)] pub labels: Vec<String>,
    /// Where it ran when SuperCI started its machine: the runner's word, the computer or region, the machine's kind and
    /// CPUs.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub place: Option<Place>,
    #[serde(default)] pub steps: Vec<Step>,
    /// The most memory it used (MB), where its VM said (see `peak`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub memory_peak_mb: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Place {
    pub runner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub computer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub machine_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub cpu: Option<u32>,
}

/// One transfer of its `superci-cache`: a cache entry or an artifact, read or written, its size and time, and where
/// it was read from or written to, as the control plane knows it ("here": the computer's own disk; "bucket": the
/// region's).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Moved { pub kind: String, pub way: String, pub name: String, pub bytes: u64, pub ms: u64, #[serde(default)] pub from: String }

/// What a job's `superci-cache` moved, as it said (the first `MOVED_MAX`), and how many more it said.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Data { pub moved: Vec<Moved>, #[serde(default)] pub more: u64 }

/// A part of a key, its `/` and `%` written out: the parts stay apart whatever a workflow or job is named.
fn part(s: &str) -> String { s.replace('%', "%25").replace('/', "%2F") }

/// The key a job's records are kept under: `history:<repo>/<workflow>/<job>/`, then when it ended and its id.
pub fn prefix(repo: &str, workflow: &str, name: &str) -> String { format!("history:{}/{}/{}/", part(repo), part(workflow), part(name)) }

/// A job's record from its `workflow_job` event, once it has ended (None: not ended, or not said in full).
pub fn of_event(payload: &serde_json::Value) -> Option<Record> {
    let job = &payload["workflow_job"];
    if payload["action"] != "completed" { return None }
    let at = |v: &serde_json::Value| v.as_str().and_then(crate::aws::parse_iso_ms);
    let (started_ms, ended_ms) = (at(&job["started_at"])?, at(&job["completed_at"])?);
    let steps = job["steps"].as_array().into_iter().flatten().filter_map(|s| {
        let (from, to) = (at(&s["started_at"])?, at(&s["completed_at"])?);
        Some(Step { name: s["name"].as_str()?.to_string(), conclusion: s["conclusion"].as_str().map(str::to_string), at_ms: from.saturating_sub(started_ms), ms: to.saturating_sub(from) })
    }).collect();
    Some(Record {
        job_id: job["id"].as_u64()?, run_id: job["run_id"].as_u64()?, attempt: job["run_attempt"].as_u64().unwrap_or(1) as u32,
        repo: payload["repository"]["full_name"].as_str()?.to_string(), workflow: job["workflow_name"].as_str().unwrap_or_default().to_string(), name: job["name"].as_str()?.to_string(),
        conclusion: job["conclusion"].as_str().map(str::to_string),
        queued_ms: at(&job["created_at"]).unwrap_or(started_ms), started_ms, ended_ms,
        runner: job["runner_name"].as_str().filter(|r| !r.is_empty()).map(str::to_string),
        labels: job["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(str::to_string)).collect(),
        place: None, steps, memory_peak_mb: None,
    })
}

/// Keeps a job's record, and where it is, by the job's id (the same end said again writes the same).
pub async fn keep(store: &dyn Store, r: &Record, now: u64) -> Result<()> {
    let key = format!("{}{:013}-{}", prefix(&r.repo, &r.workflow, &r.name), r.ended_ms, r.job_id);
    store.put_until(&key, crate::io::json(r), now + KEPT_MS).await?;
    store.put_until(&format!("historyjob:{}", r.job_id), key, now + KEPT_MS).await
}

/// A job's record, by its id, with what its `superci-cache` moved (the first `MOVED_MAX`, and how many more).
pub async fn of_job(store: &dyn Store, job_id: u64) -> Result<(Option<Record>, Option<Data>)> {
    let mut record = match store.get(&format!("historyjob:{job_id}")).await? { Some(key) => get_json::<Record>(store, &key).await?, None => None };
    // (Its memory's peak, said after its record was kept.)
    if let (Some(r), Some(mb)) = (record.as_mut(), get_json::<u64>(store, &format!("peak:{job_id}")).await?) { r.memory_peak_mb = Some(mb) }
    let mut all: Vec<Moved> = store.list(&format!("moved:{job_id}:")).await?.into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    if all.is_empty() { return Ok((record, None)) }
    let more = all.len().saturating_sub(MOVED_MAX) as u64;
    all.truncate(MOVED_MAX);
    Ok((record, Some(Data { moved: all, more })))
}

/// A transfer its `superci-cache` said, kept with the job's (each under its own key: two at once are both kept).
pub async fn moved(store: &dyn Store, job_id: u64, m: &Moved, now: u64) -> Result<()> {
    store.put_until(&format!("moved:{job_id}:{now:013}-{}", crate::crypto::random_id(8)), crate::io::json(m), now + KEPT_MS).await
}

/// The most memory a job used, as its VM said once it ended (a computer of your own's, where its VM can say), kept with
/// the job's (by its key's id: `job:` left off).
pub async fn peak(store: &dyn Store, job: &str, mb: u64, now: u64) -> Result<()> {
    store.put_until(&format!("peak:{job}"), mb.to_string(), now + KEPT_MS).await
}

/// How many of a job's last runs its memory and its length are foreseen from.
pub const PEAKS_SEEN: usize = 5;

/// The longest of a job's last `PEAKS_SEEN` runs (by its repository, workflow and name), from its start to its end
/// (ms), of those a runner took: GitHub gives one cancelled while it waited a start and an end too. None: no such run.
pub async fn longest(store: &dyn Store, repo: &str, workflow: &str, name: &str) -> Result<Option<u64>> {
    Ok(store.list_last(&prefix(repo, workflow, name), PEAKS_SEEN).await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Record>(&v).ok())
        .filter(|r| r.runner.is_some()).map(|r| r.ended_ms.saturating_sub(r.started_ms)).max())
}

/// The most memory a job (by its repository, workflow and name) is foreseen to use (MB): the highest its last
/// `PEAKS_SEEN` runs' VMs said; none, when none of them said.
pub async fn memory_peak(store: &dyn Store, repo: &str, workflow: &str, name: &str) -> Result<Option<u64>> {
    let ids: Vec<String> = store.list_last(&prefix(repo, workflow, name), PEAKS_SEEN).await?.into_iter()
        .filter_map(|(_, v)| serde_json::from_str::<Record>(&v).ok()).map(|r| format!("peak:{}", r.job_id)).collect();
    Ok(store.get_many(&ids).await?.into_iter().flatten().filter_map(|v| v.parse::<u64>().ok()).max())
}
