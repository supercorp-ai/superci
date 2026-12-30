//! Another SuperCI beside this one. GitHub gives a waiting job to any runner with its label, and every SuperCI has the
//! same label until somebody changes it: two of them on one organization, or in one repository, run each other's jobs,
//! and fail those they have no place for. Which machine took a job GitHub says by its runner's name, and every SuperCI
//! names its runners alike (see `runner_prefix`), so another's is known by it: no permission more, and nothing is said
//! of one that has a label of its own.
//! (A submodule of `plane`: it uses the control plane's own.)

use super::*;

/// Where it is kept which other one took a job of this one's last.
pub(super) const BESIDE: &str = "beside";
/// How long it is said after that job: gone within a day of the labels being told apart where the other is looked after.
const SAID_MS: u64 = 86_400_000;
/// How long after taking over from another control plane nothing is: that one's last machines may still take a job.
const TOOK_OVER_MS: u64 = 3_600_000;

/// Another SuperCI that took a job of this one's: how its machines' names begin, the job's label, and the job.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct Beside { runners: String, label: String, repo: String, job_id: u64, at_ms: u64 }

/// How a runner's name begins, and whose it is, when it is a SuperCI's: `<CI>-<control plane>-<job>`, a route job's
/// `<CI>-<control plane>-route-<job>`. None: somebody else's (`ci-linuxbuilder-1` too: GitHub's jobs have long numbers).
fn superci_runner(name: &str) -> Option<(&str, &str)> {
    let number = |s: &str| s.len() >= 10 && s.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = name.split('-').collect();
    let of_job = |rest: &[&str]| match rest { ["route", job, ..] | [job, ..] => number(job), [] => false };
    let at = (1..parts.len()).find(|i| parts[*i].len() == 12 && parts[*i].bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) && of_job(&parts[i + 1..]))?;
    let begins = parts[..=at].iter().map(|p| p.len() + 1).sum::<usize>() - 1;
    Some((&name[..begins], parts[at]))
}

impl<'a> ControlPlane<'a> {
    /// How a runner's name begins, when it is another SuperCI's.
    pub(super) fn anothers<'r>(&self, runner: &'r str) -> Option<&'r str> { superci_runner(runner).filter(|(_, id)| *id != self.config.plane_id).map(|(begins, _)| begins) }

    /// GitHub says a runner took a job labelled for this control plane: kept when it is another SuperCI's, and the job
    /// one this control plane was to run.
    pub(super) async fn taken_beside(&self, ev: &github::JobEvent) -> Result<()> {
        let Some(runners) = ev.runner_name.as_deref().and_then(|r| self.anothers(r)) else { return Ok(()) };
        // (Known here: queued here too. One still run by the control plane this one took over from is not, see `move_out`.)
        let known = self.store.get_many(&[format!("job:{}", ev.job_id), format!("route:{}", ev.job_id), "claimed_at".into()]).await?;
        let now = self.clock.now_ms();
        let took_over = known[2].as_deref().and_then(|at| at.parse::<u64>().ok()).is_some_and(|at| now.saturating_sub(at) < TOOK_OVER_MS);
        if took_over || known[..2].iter().all(Option::is_none) { return Ok(()) }
        let label = ev.label.split('/').next().unwrap_or_default().to_ascii_lowercase();
        put_json(self.store, BESIDE, &Beside { runners: runners.to_string(), label, repo: ev.repo.clone(), job_id: ev.job_id, at_ms: now }).await
    }

    /// The other one, while it still takes this one's jobs as far as is known (`kept`: what `BESIDE` holds): not once
    /// this control plane answers to that label no more.
    pub(super) fn beside(&self, kept: Option<String>) -> Option<Beside> {
        kept.and_then(|k| serde_json::from_str::<Beside>(&k).ok()).filter(|b| self.clock.now_ms().saturating_sub(b.at_ms) < SAID_MS && self.config.labels().contains(&b.label))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runner_is_a_superci_s_by_its_name() {
        for (name, whose) in [
            ("superci-em8uqfklv5o4-163336578946", Some(("superci-em8uqfklv5o4", "em8uqfklv5o4"))),
            ("acme-ci-0123456789ab-90000000077-b12345", Some(("acme-ci-0123456789ab", "0123456789ab"))),
            ("acmeci-em8uqfklv5o4-90000000077-x", Some(("acmeci-em8uqfklv5o4", "em8uqfklv5o4"))),
            ("acmeci-em8uqfklv5o4-route-163336578946", Some(("acmeci-em8uqfklv5o4", "em8uqfklv5o4"))),
            // (A CI called by a word as long as an id.)
            ("build-superfactory-em8uqfklv5o4-90000000077", Some(("build-superfactory-em8uqfklv5o4", "em8uqfklv5o4"))),
            // GitHub's own, other providers' and people's own machines.
            ("GitHub Actions 1000002449", None), ("runner-9f8e7d6c5b4a", None), ("build-box", None), ("acme-runner-set-x7k2p-runner-9zq4t", None), ("ci-linuxbuilder-1", None), ("acme-BUILDFACTORY-90000000077", None),
            ("superci-em8uqfklv5o4", None), ("superci-em8uqfklv5o4-", None), ("superci-em8uqfklv5o4-gl90000000077", None), ("superci-em8uqfklv5o4-route-", None), ("em8uqfklv5o4-90000000077", None), ("", None),
        ] { assert_eq!(superci_runner(name), whose, "{name}") }
    }
}
