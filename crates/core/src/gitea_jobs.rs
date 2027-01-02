//! Gitea's jobs in the control plane (see `gitea`): what its events say of them, the runner each is registered, whether
//! the job a runner took may run, and what Gitea never told of.
//! (A submodule of `plane`: it uses the control plane's own.)

use super::*;
use crate::gitea::{self, Cancelled, Gitea, GiteaJob};

/// A runner registered for a job, by its id at Gitea, until it is taken out: `gtrunner:<connection's id>`.
pub(super) const RUNNERS: &str = "gtrunner:";
/// The repositories switched on, each connection's: asked for waiting jobs Gitea's events did not tell of.
pub(super) const REPOS: &str = "gitea:repos:";
/// How many times a job was queued again after it had ended (Gitea can keep its id then): each has a record of its own.
const TRIES: &str = "gitea:tries:";
/// How often Gitea is asked for those. It sends each event once, and never again.
const ASKED_MS: u64 = 180_000;
/// How long a run is looked at again that could not be cancelled, as others of its jobs ran, and one waited for to run its job again: six hours.
const GIVEN_UP_MS: u64 = 21_600_000;

/// How the job a machine is for stands at Gitea.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Stands { /** What an event had not said was done just now. */ Settled, /** For a runner. */ Waits, /** It is over, or on a runner elsewhere. */ Gone, Unknown }

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Runner { id: u64, /** The record of the job it was made for. */ job: String, gitea: String, repo: String, at_ms: u64 }

/// A Gitea job's place among the records, after `job:gt`: its connection, its id, and which time it was queued.
pub(super) fn record(connection: &str, id: u64, again: u32) -> String { format!("{}{}", gitlab::local(connection, id), if again > 0 { format!("-r{again}") } else { String::new() }) }

/// Whether a machine's word for its job's record (`gt`) can be one.
pub(super) fn can_be_record(s: &str) -> bool { !s.is_empty() && s.len() <= 60 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') }

/// Why a Gitea job cannot run anywhere yet, for what its label asks (none: it can).
pub(super) fn not_yet(spec: &Spec) -> Option<String> {
    let what = if spec.os() != "linux" { format!("{} machines", spec.os()) } else if spec.gpu.is_some() { "machines with a GPU".into() }
        else if spec.small() || spec.own_image().is_some() || spec.ready_image().is_some() { "machine images of one's own".into() } else { return None };
    Some(format!("Gitea jobs run in Docker on Linux machines for now, not on {what} (a job's image is its `container:`)"))
}

impl<'a> ControlPlane<'a> {
    pub(super) fn gitea_by(&self, id: &str) -> Option<&Gitea> { self.config.giteas().find(|g| g.id == id) }
    pub(super) fn gitea_of(&self, j: &Job) -> Option<&Gitea> { self.gitea_by(&j.gitea).filter(|_| j.on_gitea()) }

    /// The connection an event is signed by (each has a secret of its own).
    pub(super) fn gitea_signed(&self, req: &Request) -> Option<&Gitea> { self.config.giteas().find(|g| gitea::signed(&g.hook_secret, &req.body, req.header("x-gitea-signature"))) }

    /// A job's record as it stands: of the last time it was queued.
    async fn gitea_key(&self, connection: &str, id: u64) -> Result<(String, u32)> {
        let again = get_json::<u32>(self.store, &format!("{TRIES}{}", gitlab::local(connection, id))).await?.unwrap_or(0);
        Ok((format!("job:gt{}", record(connection, id, again)), again))
    }

    /// `POST /gitea/webhook`: a repository's job event, signed with its connection's secret.
    pub(super) async fn gitea_webhook(&self, req: &Request, plane_url: &str) -> Result<Response> {
        if self.config.giteas().next().is_none() { return Ok(nothing_here()) }
        let Some(g) = self.gitea_signed(req) else { return Ok(Response::text(401, "bad signature")) };
        put_json(self.store, &format!("gitea:last_event:{}", g.id), &self.clock.now_ms()).await?;
        let Some(ev) = gitea::job_event(&req.body) else { return Ok(Response::text(200, "ignored")) };
        self.gitea_job(g, ev, plane_url).await
    }

    /// A job as Gitea says it now: in an event, or asked for.
    async fn gitea_job(&self, g: &Gitea, ev: GiteaJob, plane_url: &str) -> Result<Response> {
        self.timer.wake_in(300_000).await?;
        match ev.status.as_str() {
            "queued" => self.gitea_queued(g, ev, plane_url).await,
            "in_progress" => self.gitea_began(g, ev, plane_url).await,
            "completed" => self.gitea_ended(g, ev, plane_url).await,
            // (`waiting`, `pending`: it waits for other jobs, or for an approval. Gitea says when it is queued.)
            _ => Ok(Response::text(200, "not waiting for a runner")),
        }
    }

    /// A job that waits for a runner: given a machine, when its one label is this control plane's. (One that names
    /// another label beside it is left alone: Gitea gives a runner every job whose labels are all among its own, so a runner
    /// with both would be given jobs that name the other alone.)
    async fn gitea_queued(&self, g: &Gitea, ev: GiteaJob, plane_url: &str) -> Result<Response> {
        let [label] = ev.labels.as_slice() else { return Ok(Response::text(200, "not ours")) };
        if self.config.parse(label).is_none() { return Ok(Response::text(200, "not ours")) }
        let (key, mut again) = self.gitea_key(&g.id, ev.id).await?;
        if let Some(before) = get_json::<Job>(self.store, &key).await? {
            // Known, unless Gitea said that it ended: then it is run again, under the id it had. Or its machine ran another
            // job to its end, and none comes for this one.
            let without = over(&before) && before.gitea_ran.is_some() && !self.live_jobs().await?.iter().any(|(_, j)| j.on_gitea() && j.gitea == g.id && j.for_job == Some(ev.id) && !over(j));
            if before.conclusion.is_none() && !without { return Ok(Response::text(200, "known")) }
            again += 1;
        }
        // As Gitea has it now (an event can be late, and says nothing that is taken on trust).
        let there = gitea::job(self.http, g, &ev.repo, ev.id).await?;
        if there.status != "queued" || there.labels != ev.labels { return Ok(Response::text(200, "not queued")) }
        self.gitea_claim(g, there, label, again, plane_url).await
    }

    /// A job that waits at Gitea, a record of it made and a machine asked for.
    async fn gitea_claim(&self, g: &Gitea, there: GiteaJob, label: &str, again: u32, plane_url: &str) -> Result<Response> {
        let (ev, key) = (&there, format!("job:gt{}", record(&g.id, there.id, again)));
        let mut job = Job { job_id: ev.id, run_id: there.run_id, repo: ev.repo.clone(), state: "launching".into(), at_ms: self.clock.now_ms(), label: label.to_string(),
            provider: "gitea".into(), gitea: g.id.clone(), gitea_again: again, name: there.name.clone(), web: there.page.clone(), ..Default::default() };
        // (What its run is for: shown with it, and its times are told apart by its workflow. Not known: it runs the same.)
        if let Ok((facts, _)) = gitea::run_facts(self.http, g, &ev.repo, there.run_id).await {
            job.workflow = gitea::workflow_path(&facts.path, &[]);
            job.branch = Some(facts.branch).filter(|b| !b.is_empty());
        }
        // (Noted as ended the time before, or before it was known here: it waits now.)
        self.store.delete(&gone_key(&job)).await?;
        // Claimed once, however many say it.
        if !self.store.put_if_absent(&key, crate::io::json(&job)).await? { return Ok(Response::text(200, "known")) }
        self.index_claim(&key, &job).await?;
        if again > 0 { self.store.put_until(&format!("{TRIES}{}", gitlab::local(&g.id, ev.id)), again.to_string(), self.clock.now_ms() + JOB_KEPT_MS).await? }
        self.gitea_sends(g, &ev.repo, true).await?;
        // Run again after AWS took its spot machine back: not on a spot machine this time.
        let after = rerun_key(&format!("gitea:{}:{}", g.id, ev.repo), there.run_id, &there.name);
        if self.store.get(&after).await?.is_some() {
            (job.no_spot, job.after_reclaim) = (true, true);
            self.store.delete(&after).await?;
        }
        self.start_soon(plane_url, &mut job).await?;
        Ok(Response::text(200, "ok"))
    }

    /// A job began on a runner. The record that follows a machine is the one of the job its runner was made for.
    async fn gitea_began(&self, g: &Gitea, ev: GiteaJob, plane_url: &str) -> Result<Response> {
        let Some(runner) = self.gitea_runner_of(g, &ev).await? else { return Ok(Response::text(200, "not on a runner of ours")) };
        let (key, _) = self.gitea_key(&g.id, ev.id).await?;
        let Some(mut j) = get_json::<Job>(self.store, &runner.job).await? else { return Ok(Response::text(200, "ok")) };
        if over(&j) { return Ok(Response::text(200, "ok")) }
        // Another job than the runner's own: this job's machine, still coming, is for the runner's job now. One that has
        // none (refused, given up on, or never told of) leaves that job with none: another is asked for.
        let (waits, told) = (j.for_job.unwrap_or(j.job_id), j.gitea_ran == Some(ev.id));
        let mut without = false;
        if runner.job != key {
            match get_json::<Job>(self.store, &key).await?.filter(|o| (active(o) || o.state == "waiting") && !o.seen_in_progress) {
                Some(mut own) => { own.for_job = Some(waits); self.keep(&key, &own).await? }
                None if !told && waits != ev.id => {
                    without = true;
                    j.error = Some(format!("Gitea gave its runner another job ({}), so SuperCI asked for another machine for this one", ev.name.chars().take(100).collect::<String>()));
                }
                None => {}
            }
            j.gitea_ran = Some(ev.id);
        }
        (j.for_job, j.state, j.seen_in_progress) = (None, "running".into(), true);
        j.started_ms.get_or_insert(ev.started_ms.unwrap_or(self.clock.now_ms()));
        self.keep(&runner.job, &j).await?;
        if without {
            let there = gitea::job(self.http, g, &j.repo, waits).await?;
            let (_, again) = self.gitea_key(&g.id, waits).await?;
            if there.status == "queued" && there.labels == [j.label.clone()] { return self.gitea_claim(g, there, &j.label, again + 1, plane_url).await }
        }
        Ok(Response::text(200, "ok"))
    }

    /// A job ended, on a runner or before any took it.
    async fn gitea_ended(&self, g: &Gitea, ev: GiteaJob, plane_url: &str) -> Result<Response> {
        let now = self.clock.now_ms();
        let (key, _) = self.gitea_key(&g.id, ev.id).await?;
        let runner = self.gitea_runner_of(g, &ev).await?;
        let conclusion = if ev.conclusion.is_empty() { "cancelled".to_string() } else { ev.conclusion.clone() };
        if let Some(r) = &runner {
            // (Gitea takes a runner made for one job out by itself once that is over: this makes sure.)
            if gitea::delete_runner(self.http, g, &r.repo, r.id).await.is_ok() { self.store.delete(&format!("{RUNNERS}{}", gitlab::local(&g.id, r.id))).await?; }
            if let Some(mut j) = get_json::<Job>(self.store, &r.job).await? {
                let lost = j.interrupted && conclusion == "failure";
                if !over(&j) { j.state = if conclusion == "cancelled" { "cancelled" } else if lost { "failed" } else { "done" }.into() }
                // (How another job ended that its runner was given is that job's.)
                if r.job == key { j.conclusion = Some(conclusion.clone()) } else { j.gitea_ran = Some(ev.id) }
                if let Some(at) = ev.started_ms { j.started_ms.get_or_insert(at); }
                j.ended_ms.get_or_insert(ev.ended_ms.unwrap_or(now));
                // Its machine taken back while it ran: the job it was running is run again once its run is over (see
                // `gitea_run_again`), at the next place in the order.
                if lost && j.rerun.is_none() {
                    let why = lost_said(self.config.records.provider_of(&j.cloud)).0;
                    j.error = Some(format!("{why}; SuperCI runs the job again once its run has finished"));
                    j.rerun = Some(Rerun { job_id: ev.id, run_id: ev.run_id, repo: ev.repo.clone(), name: ev.name.clone(), state: "pending".into(), at_ms: now });
                }
                self.settle(plane_url, &mut j).await;
                self.keep(&r.job, &j).await?;
            }
            if r.job == key { return Ok(Response::text(200, "ok")) }
        }
        // Its own record, when it ran on another's runner or on none.
        let Some(mut own) = get_json::<Job>(self.store, &key).await? else {
            // (Over before it was known here, its events side by side: its start, a moment behind, starts nothing.)
            if ev.runner_id.is_none() { self.store.put(&format!("gone:{}", key.trim_start_matches("job:")), now.to_string()).await? }
            return Ok(Response::text(200, "ok"))
        };
        own.conclusion = Some(conclusion);
        own.fail_pending = None;
        match (own.state.as_str(), &runner) {
            ("waiting", _) => (own.state, own.ended_ms) = ("cancelled".into(), Some(now)),
            // Its machine is still being asked for: the start under way finds its record ended, and ends what it was given.
            ("launching", None) => (own.state, own.began, own.ended_ms) = ("cancelled".into(), true, Some(now)),
            // Its machine is up, or comes, for nobody, or for the job whose runner took its own.
            ("launched" | "launching", _) if !own.seen_in_progress => match &runner {
                Some(r) => {
                    own.over = true;
                    if let Some(theirs) = get_json::<Job>(self.store, &r.job).await? { own.for_job.get_or_insert(theirs.job_id); }
                }
                None => own.state = "orphan".into(),
            },
            _ => {}
        }
        self.keep(&key, &own).await?;
        self.timer.wake_in(60_000).await?;
        Ok(Response::text(200, "ok"))
    }

    /// A job that lost its machine, its run over: run again. Whether that is settled.
    pub(super) async fn gitea_run_again(&self, j: &mut Job, mut r: Rerun, now: u64) -> bool {
        let after = rerun_key(&format!("gitea:{}:{}", j.gitea, r.repo), r.run_id, &r.name);
        let state = async {
            if now.saturating_sub(r.at_ms) > GIVEN_UP_MS { return Some("not run again: its run was still going six hours later".to_string()) }
            let Some(g) = self.gitea_of(j) else { return Some("not run again: its Gitea is not connected any more".into()) };
            match gitea::run_ended(self.http, g, &r.repo, r.run_id).await {
                Ok((Some(c), _)) if c == "success" => return Some("not run again: its run passed without it".into()),
                Ok((Some(_), Some(newer))) => return Some(format!("not run again: its branch has a newer run of its workflow ({newer}), which running this one again would cancel where the workflow cancels runs in progress")),
                Ok((Some(_), None)) => {}
                Err(e) if e.contains(": 404 ") => return Some("not run again: its run is gone".into()),
                // (Still going, or Gitea does not answer: asked again the next minute.)
                _ => return None,
            }
            // (Noted first: the job can be queued again before the answer is here.)
            put_json(self.store, &after, &now).await.ok()?;
            let Err(e) = gitea::rerun_job(self.http, g, &r.repo, r.run_id, r.job_id).await else { return Some("asked".into()) };
            let _ = self.store.delete(&after).await;
            [": 400 ", ": 403 ", ": 404 ", ": 409 ", ": 422 "].iter().any(|c| e.contains(c)).then(|| format!("not run again: {e}"))
        }.await;
        let Some(state) = state else { return false };
        let lost = lost_said(self.config.records.provider_of(&j.cloud)).0;
        j.error = Some(if state == "asked" { format!("{lost}; SuperCI ran the job again by itself, {}", self.again_said(j).await) } else { format!("{lost}; {state}").chars().take(300).collect() });
        r.state = state;
        j.rerun = Some(r);
        true
    }

    async fn gitea_runner_of(&self, g: &Gitea, ev: &GiteaJob) -> Result<Option<Runner>> {
        let Some(id) = ev.runner_id else { return Ok(None) };
        // (Of the repository the event is of: a runner is registered to one.)
        Ok(get_json::<Runner>(self.store, &format!("{RUNNERS}{}", gitlab::local(&g.id, id))).await?.filter(|r| r.repo.eq_ignore_ascii_case(&ev.repo)))
    }

    /// A runner for a job, registered here; what its machine is given. Whether a queue's rules are to be asked there too is
    /// said by `checked`: the link the machine asks with.
    pub(super) async fn gitea_runner(&self, job: &mut Job, name: &str, label: &str, spec: &Spec, checked: bool, plane_url: &str) -> Result<Work> {
        let g = self.gitea_of(job).ok_or("its Gitea is not connected any more")?;
        // (Registered on an earlier try that started no machine: taken out first.)
        if job.machine_id.is_none() { self.gitea_withdraw(job).await; }
        let r = gitea::register(self.http, g, &job.repo, name, label, gitea::job_image(spec.ubuntu(self.clock.now_ms()))).await?;
        let noted = put_json(self.store, &format!("{RUNNERS}{}", gitlab::local(&g.id, r.id)), &Runner { id: r.id, job: job_key(job), gitea: g.id.clone(), repo: job.repo.clone(), at_ms: self.clock.now_ms() }).await;
        // (One that could not be noted is nobody's to take out later: out at once.)
        if let Err(e) = noted { let _ = gitea::delete_runner(self.http, g, &job.repo, r.id).await; return Err(e) }
        (job.runner, job.runner_id) = (Some(name.to_string()), Some(r.id));
        job.check = checked.then(|| crate::crypto::random_token(18));
        let check = job.check.as_ref().map(|t| format!("{plane_url}/gitea/check?gt={}&t={t}", record(&job.gitea, job.job_id, job.gitea_again)));
        Ok(Work::Gitea { runner: r.file, check })
    }

    /// Takes a job's runner out at Gitea, if it has one.
    pub(super) async fn gitea_withdraw(&self, j: &Job) {
        let (Some(g), Some(id)) = (self.gitea_of(j), j.runner_id) else { return };
        if gitea::delete_runner(self.http, g, &j.repo, id).await.is_ok() { let _ = self.store.delete(&format!("{RUNNERS}{}", gitlab::local(&g.id, id))).await; }
    }

    /// Before the sweep ends a machine that has begun nothing (see `let_go`): not while its runner has a job, and its
    /// runner taken out first, so that it is given none.
    pub(super) async fn gitea_let_go(&self, j: &mut Job) -> Result<bool> {
        let (Some(g), Some(id)) = (self.gitea_of(j), j.runner_id) else { return Ok(true) };
        if gitea::runner_busy(self.http, g, &j.repo, id).await? == Some(true) { return Ok(false) }
        gitea::delete_runner(self.http, g, &j.repo, id).await?;
        self.store.delete(&format!("{RUNNERS}{}", gitlab::local(&g.id, id))).await?;
        j.runner_id = None;
        Ok(true)
    }

    /// Why a run may not use a queue (none: it may), from Gitea's own record of it. An error: Gitea did not say.
    pub(super) async fn gitea_refuses(&self, queue: &Queue, j: &Job, run: u64) -> Result<Option<String>> {
        if !queue.allow.has_rules() && queue.allow.forks { return Ok(None) }
        let g = self.gitea_of(j).ok_or("its Gitea is not connected any more")?;
        let (mut facts, tag) = gitea::run_facts(self.http, g, &j.repo, run).await?;
        facts.path = gitea::workflow_path(&facts.path, &queue.allow.workflows);
        Ok(queue.allow.refuses(&queue.name, &j.repo, &facts, Some(tag)))
    }

    /// `POST /gitea/check`: a machine of a queue with rules asks, before its runner reaches Docker, whether the job that
    /// took may run (see `gitea::GATE`). Which job that is, Gitea is asked, not the machine: `ok`, `no: ` and why, or
    /// anything else while it is not known (the machine asks again, and runs nothing meanwhile).
    pub(super) async fn gitea_check(&self, url: &url::Url) -> Result<Response> {
        let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
        let Some(j) = self.gitea_machine(&q).await? else { return Ok(nothing_here()) };
        if !j.check.as_deref().is_some_and(|c| q.get("t").is_some_and(|t| safe_eq(t.as_bytes(), c.as_bytes()))) { return Ok(nothing_here()) }
        let said = match self.gitea_may_run(&j).await {
            Ok(None) => "ok".to_string(),
            Ok(Some(why)) => format!("no: {}", why.replace(['\r', '\n'], " ")),
            Err(e) => format!("not known yet: {}", e.replace(['\r', '\n'], " ").chars().take(300).collect::<String>()),
        };
        Ok(Response::text(200, &said))
    }

    /// Why the job that `j`'s runner took may not run in `j`'s queue.
    async fn gitea_may_run(&self, j: &Job) -> Result<Option<String>> {
        let (Some(g), Some(runner)) = (self.gitea_of(j), j.runner_id) else { return Ok(Some("its Gitea is not connected any more".into())) };
        let took = gitea::runner_job(self.http, g, &j.repo, runner).await?.ok_or("Gitea does not say which job its runner took")?;
        let queue = match self.config.queue_for(Some(&j.queue)) { Ok(q) => q, Err(why) => return Ok(Some(why)) };
        let why = match self.config.pinned_elsewhere(&queue.name, &j.repo).or_else(|| self.config.ruled_out(Some(&j.repo), &j.cloud, j.region.as_deref(), j.cpu)) {
            Some(why) => Some(why),
            None => self.gitea_refuses(&queue, j, took.run_id).await?,
        };
        if let Some(why) = &why {
            let (key, _) = self.gitea_key(&g.id, took.id).await?;
            if let Some(mut its) = get_json::<Job>(self.store, &key).await? { its.refused = Some(why.clone()); self.keep(&key, &its).await? }
        }
        Ok(why)
    }

    /// The job a machine's link names (`gt`).
    pub(super) async fn gitea_machine(&self, q: &HashMap<String, String>) -> Result<Option<Job>> {
        match q.get("gt").filter(|r| can_be_record(r)) { Some(r) => get_json::<Job>(self.store, &format!("job:gt{r}")).await, None => Ok(None) }
    }

    /// A job nothing here can or may run: Gitea would keep it waiting. It cancels no single job, so the job's run is
    /// cancelled, once nothing else of that waits or runs; said with the job either way.
    pub(super) async fn gitea_give_up(&self, job: &mut Job, why: &str) {
        let Some(g) = self.gitea_of(job) else { return };
        let said = match gitea::cancel_run_of(self.http, g, &job.repo, job.run_id, job.job_id).await {
            Ok(Cancelled::Over) => { job.fail_pending = None; String::new() }
            Ok(Cancelled::Done) => { job.fail_pending = None; "; its run was cancelled at Gitea".into() }
            Ok(Cancelled::Never) => { job.fail_pending = None; "; it waits at Gitea until its run is cancelled there (SuperCI can from Gitea 28.0 on)".into() }
            Ok(Cancelled::Later) | Err(_) => { job.fail_pending = Some(why.to_string()); "; its run is cancelled at Gitea once nothing else of it runs".into() }
        };
        job.error = Some(format!("{}{said}", why.chars().take(600).collect::<String>()));
        let _ = self.keep(&job_key(job), &*job).await;
        if job.fail_pending.is_some() { let _ = self.timer.wake_in(60_000).await; }
    }

    /// One that waits for that in a sweep. Whether it still does.
    pub(super) async fn gitea_given_up(&self, j: &mut Job, why: &str, now: u64) -> bool {
        if now.saturating_sub(j.ended_ms.unwrap_or(j.at_ms)) > GIVEN_UP_MS { j.fail_pending = None; let _ = self.keep(&job_key(j), &*j).await; return false }
        self.gitea_give_up(j, why).await;
        j.fail_pending.is_some()
    }

    /// A job with a machine as Gitea has it now, where an event did not come: what it would have said is done.
    pub(super) async fn gitea_settle(&self, j: &Job, plane_url: &str) -> Result<Stands> {
        let Some(g) = self.gitea_of(j) else { return Ok(Stands::Unknown) };
        // (What its runner runs: this one, or the one it was given.)
        if j.seen_in_progress {
            let runs = gitea::job(self.http, g, &j.repo, j.gitea_ran.unwrap_or(j.job_id)).await?;
            if runs.status != "completed" { return Ok(Stands::Unknown) }
            self.gitea_job(g, runs, plane_url).await?;
            return Ok(if get_json::<Job>(self.store, &job_key(j)).await?.is_none_or(|j| over(&j)) { Stands::Settled } else { Stands::Gone })
        }
        // (Its runner took a job: this one, or another with the same label.)
        if let Some(runner) = j.runner_id {
            if let Some(took) = gitea::runner_job(self.http, g, &j.repo, runner).await? { self.gitea_job(g, took, plane_url).await?; return Ok(Stands::Settled) }
        }
        // The job its machine is for: its own, or the one whose runner took its own.
        let wanted = gitea::job(self.http, g, &j.repo, j.for_job.unwrap_or(j.job_id)).await?;
        let itself = wanted.id == j.job_id;
        match wanted.status.as_str() {
            "queued" => Ok(Stands::Waits),
            "completed" if itself && !j.over => { self.gitea_job(g, wanted, plane_url).await?; Ok(Stands::Settled) }
            // (On another runner of this control plane's: this machine is for that runner's job now.)
            "in_progress" if itself && self.gitea_runner_of(g, &wanted).await?.is_some() => { self.gitea_job(g, wanted, plane_url).await?; Ok(Stands::Settled) }
            "completed" | "in_progress" => Ok(Stands::Gone),
            _ => Ok(Stands::Unknown),
        }
    }

    /// What Gitea's events did not say: it sends each once. Every few minutes each repository switched on is asked for
    /// the jobs that wait, and each job with a machine for how it stands.
    pub(super) async fn untold_gitea(&self, plane_url: &str, now: u64) {
        if self.config.giteas().next().is_none() { return }
        let asked = self.store.get("gitea:untold").await.ok().flatten().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        if now.saturating_sub(asked) < ASKED_MS { return }
        let _ = self.store.put("gitea:untold", now.to_string()).await;
        for (_, j) in self.live_jobs().await.unwrap_or_default() {
            // (Another code host's is none of a Gitea's, see `gitea_settle`.)
            if !over(&j) && now.saturating_sub(j.at_ms) >= 45_000 { let _ = self.gitea_settle(&j, plane_url).await; }
        }
        let mut each = self.config.giteas();
        loop {
            let Some(g) = each.next() else { break };
            for repo in self.gitea_repos(g).await.unwrap_or_default() {
                let Ok(waiting) = gitea::jobs(self.http, g, &repo, Some("queued"), None).await else { continue };
                // (Made a moment ago: its event may still be on its way.)
                for job in waiting.into_iter().filter(|j| j.created_ms.is_none_or(|at| now.saturating_sub(at) >= 45_000)) { let _ = self.gitea_job(g, job, plane_url).await; }
            }
        }
    }

    /// Runners past their machine's longest time: taken out.
    pub(super) async fn sweep_gitea_runners(&self, now: u64) -> Result<()> {
        if self.config.giteas().next().is_none() { return Ok(()) }
        for (key, v) in self.store.list(RUNNERS).await? {
            let Ok(r) = serde_json::from_str::<Runner>(&v) else { continue };
            if now.saturating_sub(r.at_ms) < (MAX_JOB_MINUTES as u64 + 10) * 60_000 { continue }
            // (One whose connection is gone is only forgotten here.)
            if let Some(g) = self.gitea_by(&r.gitea) { if gitea::delete_runner(self.http, g, &r.repo, r.id).await.is_err() { continue } }
            self.store.delete(&key).await?;
        }
        Ok(())
    }

    /// The repositories of a connection that send their jobs here.
    async fn gitea_repos(&self, g: &Gitea) -> Result<Vec<String>> { Ok(get_json(self.store, &format!("{REPOS}{}", g.id)).await?.unwrap_or_default()) }

    /// Notes that a repository sends its jobs here, or no more.
    async fn gitea_sends(&self, g: &Gitea, repo: &str, on: bool) -> Result<()> {
        let at = format!("{REPOS}{}", g.id);
        for _ in 0..8 {
            let was = self.store.get(&at).await?;
            let mut all: Vec<String> = was.as_deref().and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
            if all.iter().any(|r| r.eq_ignore_ascii_case(repo)) == on { return Ok(()) }
            all.retain(|r| !r.eq_ignore_ascii_case(repo));
            if on { all.push(repo.to_string()) }
            if self.store.swap(&at, was.as_deref(), crate::io::json(&all)).await? { return Ok(()) }
        }
        Err(format!("{at} kept changing while it was written"))
    }

    /// `GET /gitea/repos?g=`: the repositories of a connection, each with whether its jobs come here.
    pub(super) async fn gitea_repos_listed(&self, url: &url::Url, plane_url: &str) -> Result<Response> {
        let which = url.query_pairs().find(|(k, _)| k == "g").map(|(_, v)| v.into_owned()).unwrap_or_default();
        let Some(g) = self.gitea_by(&which) else { return Ok(Response::text(409, "Gitea is not connected")) };
        let repos = gitea::repos(self.http, g, &hook(plane_url)).await?;
        let last = get_json::<u64>(self.store, &format!("gitea:last_event:{}", g.id)).await?;
        Ok(Response::json(&serde_json::json!({ "repos": repos, "last_event_ms": last })))
    }

    /// `POST /gitea/repos`: one repository's jobs sent here or not (`repo`, `enabled`); all of those that are, no more
    /// (`all_off`); or each of their webhooks given the connection's secret as it is now (`refresh`).
    pub(super) async fn gitea_repos_set(&self, req: &Request, plane_url: &str) -> Result<Response> {
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let Some(g) = self.gitea_by(body["gitea"].as_str().unwrap_or_default()) else { return Ok(Response::text(409, "Gitea is not connected")) };
        let change: Vec<(String, bool)> = if body["refresh"] == true || body["all_off"] == true { self.gitea_repos(g).await?.into_iter().map(|r| (r, body["all_off"] != true)).collect() } else {
            let Some(repo) = body["repo"].as_str().filter(|r| gitea::repo_path(r)) else { return Ok(Response::text(400, "which repository? (owner/name)")) };
            vec![(repo.to_string(), body["enabled"] == true)]
        };
        for (repo, on) in &change {
            gitea::set_repo(self.http, g, repo, &hook(plane_url), *on).await?;
            self.gitea_sends(g, repo, *on).await?;
        }
        Ok(Response::json(&serde_json::json!({ "changed": change.len() })))
    }

    /// Stopping SuperCI: Gitea's repositories stop sending their jobs here, and its runners are taken out. How many.
    pub(super) async fn leave_gitea(&self, plane_url: &str) -> Result<(usize, usize)> {
        let (mut repos, mut runners) = (0, 0);
        for g in self.config.giteas() {
            for repo in self.gitea_repos(g).await? {
                gitea::set_repo(self.http, g, &repo, &hook(plane_url), false).await?;
                self.gitea_sends(g, &repo, false).await?;
                repos += 1;
            }
        }
        for (k, v) in self.store.list(RUNNERS).await? {
            if let Ok(r) = serde_json::from_str::<Runner>(&v) { if let Some(g) = self.gitea_by(&r.gitea) { gitea::delete_runner(self.http, g, &r.repo, r.id).await?; runners += 1 } }
            self.store.delete(&k).await?;
        }
        Ok((repos, runners))
    }

    /// Moving here: each repository that sent its jobs to the control plane before sends them here instead.
    pub(super) async fn claim_gitea(&self, from: &str, plane_url: &str) -> Result<usize> {
        let mut moved = 0;
        for g in self.config.giteas() {
            for repo in self.gitea_repos(g).await? {
                gitea::set_repo(self.http, g, &repo, &hook(plane_url), true).await?;
                gitea::set_repo(self.http, g, &repo, &hook(from), false).await?;
                moved += 1;
            }
        }
        Ok(moved)
    }
}

fn hook(plane_url: &str) -> String { format!("{plane_url}/gitea/webhook") }
