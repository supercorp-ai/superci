//! Rules over a CI that nothing in it can change: given by whoever runs its control plane (`Config::rules`), never kept
//! among its settings, so no key, label, queue or workflow loosens them. SuperCI has none of its own (`NoRules`).
//!
//! GitHub hands a waiting job to any runner with its label, whichever repository's job the runner was started for. So a rule
//! of some repositories alone asks more of their jobs than that they are placed well: every runner of their queue must be one
//! it allows (`refuses_queue`), or a machine started there for another repository's job could be given theirs.
use crate::plane::Config;
use crate::spec::Spec;

/// `repo` is the job's repository, everywhere: none for a run from a computer, whose repository is only what that computer
/// says. What is said (`Some`) is why not, as people read it.
pub trait Rules: Send + Sync {
    /// Why a job may not be on a machine of a provider's (`aws`, `machine`: your own computers), if so. A region (AWS's)
    /// or CPUs not given yet are not judged.
    fn refuses(&self, _repo: Option<&str>, _provider: &str, _region: Option<&str>, _cpu: Option<u32>) -> Option<String> { None }
    /// Why its label asks for more than it may have, if so.
    fn refuses_label(&self, _repo: Option<&str>, _spec: &Spec) -> Option<String> { None }
    /// Why a GitHub job may not use a queue at all, if so: `rows` are the queue's, each its provider and, at AWS, the
    /// regions it starts machines in for this label.
    fn refuses_queue(&self, _repo: &str, _queue: &str, _rows: &[(String, Vec<String>)]) -> Option<String> { None }
    /// The regions left of an AWS connection's for a job.
    fn regions(&self, _repo: Option<&str>, all: Vec<String>) -> Vec<String> { all }
    /// Why only what costs nothing starts, with what was spent this month and today, if so. `most`: what one more could
    /// come to (nothing: whether a limit is reached).
    fn spent(&self, _month: f64, _today: f64, _most: f64) -> Option<String> { None }
    /// Whether a runner must ask, before the job GitHub gave it, if that job may run there.
    fn asks(&self) -> bool { false }
    /// Whether a rule holds for a job that does not hold for each other job GitHub could give its runner instead: then a
    /// failing runner under its label could fail another repository's job, so its run is cancelled.
    fn is_own(&self, _repo: Option<&str>) -> bool { false }
}

pub struct NoRules;
impl Rules for NoRules {}

impl Config {
    /// What `Rules::refuses` says of a machine a job has, or is given.
    pub fn ruled_out(&self, repo: Option<&str>, cloud: &str, region: Option<&str>, cpu: Option<u32>) -> Option<String> { self.rules.refuses(repo, self.records.provider_of(cloud), region, cpu) }
}
