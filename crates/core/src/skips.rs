//! What keeps jobs from this CI's own computers, said before any job runs. By queue: the computers its plain label goes
//! past, as they run another architecture or give a job too little, and where such a job goes instead (`skips`: the
//! dashboard's and the CLI's). By computer: what is left to set up until jobs come to it (`lacks`), which the app on it says.
use super::*;
use crate::archs::{lacking, past, size_short, Lack};
use crate::hosts::Host;
use crate::ways::{page, To};
use serde_json::{json, Value};

/// A queue's plain label, what it asks for, the queue's rows in order, and what becomes of such a job, by whose it is.
struct Plain { queue: String, label: String, spec: Spec, order: Vec<String>, kinds: Vec<Kind> }

/// Whose job it is: a private repository's, a public one's (GitHub's sizes go by that), or neither's to say (GitLab's).
/// Where it goes now (none: nowhere), and whether it never goes anywhere as things are set (it waits for somebody to change
/// that; or `fails`).
struct Kind { public: Option<bool>, to: Option<String>, never: bool, fails: bool }

impl Plain {
    /// Whether a row comes before another in the order (one that is none of its rows: after all).
    fn before(&self, row: &str, other: &str) -> bool { let at = |r: &str| self.order.iter().position(|o| o == r).unwrap_or(usize::MAX); at(row) < at(other) }
}

/// "jobs of this Mac": what a computer is called in its own app.
fn this(h: &Host) -> &'static str { match h.machine.os.as_str() { "macos" => "this Mac", "windows" => "this PC", _ => "this computer" } }

/// How many of the newest jobs say what kinds of repositories this CI's jobs are of.
const LATELY: usize = 16;

impl ControlPlane<'_> {
    /// A queue's rows, in order. (A place connected that the default queue's order never had is written into it by the next
    /// job: see `place`.)
    fn rows_of(&self, q: &Queue, connected: &[String]) -> Vec<String> {
        match self.config.routing.with_connected(connected).filter(|_| q.name == self.config.default_queue()) { Some(o) => o.into_iter().filter(|p| !p.off).map(|p| p.cloud).collect(), None => q.order.clone() }
    }

    /// A row of computers a job goes past only as they are set: it may go to them (its label names no other provider), and
    /// none of those that are on takes it as it is.
    pub(super) fn goes_past(&self, row: &str, its: &[Host], spec: &Spec, public: Option<bool>) -> Option<Lack> {
        let now = self.clock.now_ms();
        if spec.cloud.as_deref().is_some_and(|c| !self.config.records.is_of(row, c)) || its.iter().any(|h| h.on(now) && h.fit_job(spec, public).is_ok()) { return None }
        lacking(row, its, spec, public, now)
    }

    /// The kinds of repositories jobs are of lately, each with the newest one's: a private one's first, which asks for less
    /// where nothing names a size. With no job yet (the second is false): as a private one's.
    async fn kinds(&self) -> Result<(Vec<(String, Option<bool>)>, bool)> {
        let jobs: Vec<Job> = self.newest_jobs(LATELY).await?.into_iter().filter(|j| j.provider != "local").collect();
        let mut out: Vec<(String, Option<bool>)> = [Some(false), Some(true), None].into_iter().filter_map(|k| Some((jobs.iter().find(|j| j.sized_public() == k)?.repo.clone(), k))).collect();
        if jobs.is_empty() { out.push((String::new(), (self.config.gitlabs().next().is_none() && self.config.giteas().next().is_none()).then_some(false))) }
        Ok((out, !jobs.is_empty()))
    }

    /// A queue's plain label, as a job with it would be placed now.
    async fn plain(&self, q: &Queue, connected: &[String], kinds: &[(String, Option<bool>)]) -> Result<Plain> {
        let named = Some(q.name.clone()).filter(|n| *n != self.config.default_queue());
        let label = named.as_ref().map_or_else(|| self.config.label.clone(), |n| format!("{}/queue={n}", self.config.label));
        let spec = self.config.machine_for(&Spec { queue: named.clone(), ..Default::default() });
        let mut out = Plain { queue: q.name.clone(), label, spec, order: self.rows_of(q, connected), kinds: vec![] };
        for public in [Some(false), Some(true), None] {
            let Some((repo, _)) = kinds.iter().find(|(_, k)| *k == public) else { continue };
            let (to, never, fails) = match self.place(None, q, &out.spec, false, false, &SpotOut::default(), false, &[], Some((repo, public == Some(true))), public, Comes::Route).await? {
                Placement::Run(p, _) => (p.into_iter().next().map(|p| p.0), false, false),
                Placement::Wait(_, passed) => (None, passed.arch.is_some_and(|a| !a.soon), false),
                _ => (None, true, true),
            };
            out.kinds.push(Kind { public, to, never, fails });
        }
        Ok(out)
    }

    /// The computers each queue's plain label goes past, as they run another architecture than it asks for or give a job too
    /// little: `[{ "queue", "label", "runner", "lack" (see `archs::Lack`), "said", "to" (where such a job goes now; null:
    /// nowhere), "never" (nor later, until somebody changes something), "fails" (it does not wait for that), "first" (where it
    /// goes comes after them in the order), "week" (jobs that went past them), "waits" (jobs that wait for them now), "fine"
    /// (somebody said so) }]`. (Of a private repository's jobs where those go past them; else of a public one's: see
    /// `Small::public`.)
    pub(super) async fn skips(&self, hosts: &[Host], live: &[Job]) -> Result<Vec<Value>> {
        let runners = self.computer_runners();
        if hosts.is_empty() || runners.is_empty() { return Ok(vec![]) }
        let (now, queues) = (self.clock.now_ms(), self.config.queues());
        let (went, connected, (kinds, _)) = (past(self.store, now).await?, self.connected_places().await?, self.kinds().await?);
        let plain: Vec<Plain> = futures::stream::iter(self.config.queues_default_first()).then(|q| { let (connected, kinds) = (&connected, &kinds); async move { self.plain(&q, connected, kinds).await } }).try_collect().await?;
        Ok(plain.iter().flat_map(|p| runners.iter().filter(|r| p.order.contains(r)).map(move |r| (p, r))).filter_map(|(p, row)| {
            let its: Vec<Host> = hosts.iter().filter(|h| h.runner == *row).cloned().collect();
            let (kind, lack) = p.kinds.iter().find_map(|k| Some((k, self.goes_past(row, &its, &p.spec, k.public)?)))?;
            let week = went.iter().find(|w| w["runner"] == row.as_str() && w["arch"] == lack.what()).map_or(0, |w| w["week"].as_u64().unwrap_or(0));
            let waits = live.iter().filter(|j| j.state == "waiting" && j.no_arch.as_ref().is_some_and(|a| a.key() == lack.key()) && now_named(&j.queue, &queues) == p.queue).count();
            let first = kind.to.as_deref().is_some_and(|to| p.before(row, to));
            Some(json!({ "queue": p.queue, "label": p.label, "runner": row, "said": lack.said(), "to": kind.to, "never": kind.never, "fails": kind.fails, "first": first, "week": week, "waits": waits, "fine": self.config.routing.arch_fine.contains(&lack.key()), "lack": lack }))
        }).collect())
    }

    /// The rows of computers a job goes past as they are set, as its queue has them, and why: `[{ "row", "why" }]`. What it
    /// would take there is no part of its estimates (see `estimate_rows`).
    pub(super) async fn skipped(&self, j: &Job) -> Result<Vec<Value>> {
        let Some(Ok(label)) = self.config.parse_taken(&j.label) else { return Ok(vec![]) };
        let spec = Spec { gitlab: j.on_gitlab(), gitea: j.on_gitea(), ..self.config.machine_for(&label) };
        let Ok(queue) = self.config.queue_for(spec.queue.as_deref()) else { return Ok(vec![]) };
        let (mut out, order) = (vec![], self.rows_of(&queue, &self.connected_places().await?));
        for row in self.computer_runners().into_iter().filter(|r| *r != j.cloud && order.contains(r)) {
            if let Some(l) = self.goes_past(&row, &crate::hosts::of_runner(self.store, &row).await?, &spec, j.sized_public()) { out.push(json!({ "row": row, "why": l.said() })) }
        }
        Ok(out)
    }

    /// What is left until jobs come to a computer, what matters most first: `[{ "what": "github" | "off" | "arch" | "size" |
    /// "order", "title", "detail", "button", "page" }]`. `page`: where the button leads. With none, `arch`'s and `size`'s are
    /// pages of the app itself, and the others have no button: it is done in the dashboard, which `detail` says.
    pub(super) async fn lacks(&self, plane_url: &str, h: &Host) -> Result<Vec<Value>> {
        let (name, this, now) = (self.config.name(), this(h), self.clock.now_ms());
        let ((kinds, any), connected) = (self.kinds().await?, self.connected_places().await?);
        let lack = |what: &str, title: String, detail: String, button: &str, to: To| match page(to, plane_url) {
            Some(page) => json!({ "what": what, "title": title, "detail": detail, "button": button, "page": page }),
            None => json!({ "what": what, "title": title, "detail": format!("{detail} It is done in {name}'s dashboard.") }),
        };
        let mut out = vec![];
        // (Where a job was, one is connected. GitHub not saying just now is no news.)
        if self.config.gitlabs().next().is_none() && self.config.giteas().next().is_none() && (self.config.app.is_none() || !any && self.installed_since(3_600_000).await == Some(false)) {
            out.push(lack("github", format!("{name} is not connected to GitHub yet"), "No jobs can come until it is.".into(), "Connect GitHub", To::CodeHost));
        }
        // (The first queue it is in: the default one, where it is in that.)
        let Some(q) = self.config.queues_default_first().into_iter().find(|q| self.rows_of(q, &connected).contains(&h.runner)) else {
            out.push(lack("off", format!("No jobs are sent to {this}"), "Your computers are not in the order that jobs go by.".into(), "Change the order", To::Order(&self.config.default_queue())));
            return Ok(out)
        };
        let p = self.plain(&q, &connected, &kinds).await?;
        // (Said while it is news: before the first job, and where one went past it or waits; not once somebody said it is fine.)
        let lacks = p.kinds.iter().find_map(|k| Some((k, self.goes_past(&h.runner, std::slice::from_ref(h), &p.spec, k.public)?)));
        if let Some((k, l)) = lacks.filter(|(_, l)| !l.soon && !self.config.routing.arch_fine.contains(&l.key())) {
            if !any || k.never || past(self.store, now).await?.iter().any(|w| w["runner"] == l.runner.as_str() && w["arch"] == l.what()) {
                let whose = if l.small.is_some_and(|s| s.public == Some(true)) { "Public repositories' jobs with" } else { "Jobs with" };
                let title = format!("{whose} runs-on: {} {}", p.label, if k.fails { "fail".to_string() } else if k.never { "wait".to_string() } else { format!("skip {this}") });
                let none = if k.never && l.why.is_none() { " Nothing else is connected that can run them." } else { "" };
                let detail = match (&l.why, l.small.filter(|_| !l.other())) {
                    (_, Some(s)) => format!("They ask for {}, and {this} gives a job at most {}.{none}", s.asks_said(), size_short(s.gives)),
                    (Some(why), _) => format!("They ask for an {} machine, and {this} runs none yet: {why}.", l.arch),
                    (None, None) => format!("They ask for an {} machine, and {this} runs {} ones.{none}", l.arch, l.runs),
                };
                // (Where the app itself does it, its page of that: more for each job, x64 jobs too.)
                let here = if l.other() { Some(format!("Run {} jobs too", l.arch)).filter(|_| l.could && l.why.is_none()) } else { Some("Give jobs more".to_string()).filter(|_| l.small.is_some_and(|s| s.could)) };
                let what = if l.other() { "arch" } else { "size" };
                out.push(match here { Some(button) => json!({ "what": what, "title": title, "detail": detail, "button": button }), None => lack(what, title, detail, "Fix this", To::Computers) });
            }
        }
        // (Whose jobs go where is one answer where all are placed alike: else a private repository's.)
        if let Some(to) = p.kinds.iter().find_map(|k| k.to.as_deref()).filter(|to| p.before(to, &h.runner)) {
            let to = crate::vendors::vendor(to).map_or_else(|| cloud_name(to), |v| v.name);
            out.push(lack("order", format!("{to} comes first"), format!("Jobs that {to} can take go there before {this}."), "Change the order", To::Order(&p.queue)));
        }
        Ok(out)
    }
}
