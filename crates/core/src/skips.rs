//! What keeps jobs from this CI's own computers, said before any job runs. By queue: the computers its plain label goes
//! past for their architecture, and where such a job goes instead (`skips`: the dashboard's and the CLI's). By computer:
//! what is left to set up until jobs come to it (`lacks`), which the app on it says.
use super::*;
use crate::archs::{lacking, past, Lack};
use crate::hosts::Host;
use crate::ways::{page, To};
use serde_json::{json, Value};

/// A queue's plain label, what it asks for, where a job with it goes now (none: nowhere), whether it never goes anywhere as
/// things are set (it waits for somebody to change that; or `fails`), and the queue's rows in order.
struct Plain { queue: String, label: String, spec: Spec, to: Option<String>, never: bool, fails: bool, order: Vec<String> }

impl Plain {
    /// Whether a row comes before another in the order (one that is none of its rows: after all).
    fn before(&self, row: &str, other: &str) -> bool { let at = |r: &str| self.order.iter().position(|o| o == r).unwrap_or(usize::MAX); at(row) < at(other) }
}

/// "jobs of this Mac": what a computer is called in its own app.
fn this(h: &Host) -> &'static str { match h.machine.os.as_str() { "macos" => "this Mac", "windows" => "this PC", _ => "this computer" } }

impl ControlPlane<'_> {
    /// A queue's rows, in order. (A place connected that the default queue's order never had is written into it by the next
    /// job: see `place`.)
    fn rows_of(&self, q: &Queue, connected: &[String]) -> Vec<String> {
        match self.config.routing.with_connected(connected).filter(|_| q.name == self.config.default_queue()) { Some(o) => o.into_iter().filter(|p| !p.off).map(|p| p.cloud).collect(), None => q.order.clone() }
    }

    /// A row of computers a job goes past for their architecture alone: it may go to them (its label names no other
    /// provider), and none of those that are on takes it as it is.
    pub(super) fn goes_past(&self, row: &str, its: &[Host], spec: &Spec) -> Option<Lack> {
        let now = self.clock.now_ms();
        if spec.cloud.as_deref().is_some_and(|c| !self.config.records.is_of(row, c)) || its.iter().any(|h| h.on(now) && h.fit_job(spec, None).is_ok()) { return None }
        lacking(row, its, spec, None, now)
    }

    /// Each queue's plain label, as a job with it would be placed now: by whoever the newest job was of, if there was one.
    async fn plain(&self) -> Result<(Vec<Plain>, bool)> {
        let newest = self.newest_jobs(1).await?.pop();
        let connected = self.connected_places().await?;
        let default = self.config.default_queue();
        let mut out = vec![];
        for q in self.config.queues_default_first() {
            let named = Some(q.name.clone()).filter(|n| *n != default);
            let label = named.as_ref().map_or_else(|| self.config.label.clone(), |n| format!("{}/queue={n}", self.config.label));
            let spec = self.config.machine_for(&Spec { queue: named.clone(), ..Default::default() });
            let order = self.rows_of(&q, &connected);
            let whose = newest.as_ref().map_or(("", false), |j| (j.repo.as_str(), j.public));
            let (to, never, fails) = match self.place(None, &q, &spec, false, false, &SpotOut::default(), false, &[], Some(whose), None, Comes::Route).await? {
                Placement::Run(p, _) => (p.into_iter().next().map(|p| p.0), false, false),
                Placement::Wait(_, passed) => (None, passed.arch.is_some_and(|a| !a.soon), false),
                _ => (None, true, true),
            };
            out.push(Plain { queue: q.name.clone(), label, spec, to, never, fails, order });
        }
        Ok((out, newest.is_some()))
    }

    /// The computers each queue's plain label goes past, as they are of another architecture than it asks for: `[{ "queue",
    /// "label", "runner", "lack" (see `archs::Lack`), "said", "to" (where such a job goes now; null: nowhere), "never" (nor
    /// later, until somebody changes something), "fails" (it does not wait for that), "first" (where it goes comes after them in
    /// the order), "week" (jobs that went past them), "waits" (jobs that wait for them now), "fine" (somebody said so) }]`.
    pub(super) async fn skips(&self, hosts: &[Host], live: &[Job]) -> Result<Vec<Value>> {
        let runners = self.computer_runners();
        if hosts.is_empty() || runners.is_empty() { return Ok(vec![]) }
        let (now, queues) = (self.clock.now_ms(), self.config.queues());
        let went = past(self.store, now).await?;
        let mut out = vec![];
        for p in self.plain().await?.0 {
            for row in runners.iter().filter(|r| p.order.contains(r)) {
                let its: Vec<Host> = hosts.iter().filter(|h| h.runner == *row).cloned().collect();
                let Some(lack) = self.goes_past(row, &its, &p.spec) else { continue };
                let week = went.iter().find(|w| w["runner"] == row.as_str() && w["arch"] == lack.arch.as_str()).map_or(0, |w| w["week"].as_u64().unwrap_or(0));
                let waits = live.iter().filter(|j| j.state == "waiting" && j.no_arch.as_ref().is_some_and(|a| a.key() == lack.key()) && now_named(&j.queue, &queues) == p.queue).count();
                let first = p.to.as_deref().is_some_and(|to| p.before(row, to));
                out.push(json!({ "queue": p.queue, "label": p.label, "runner": row, "said": lack.said(), "to": p.to, "never": p.never, "fails": p.fails, "first": first, "week": week, "waits": waits, "fine": self.config.routing.arch_fine.contains(&lack.key()), "lack": lack }));
            }
        }
        Ok(out)
    }

    /// The rows of computers a job goes past for their architecture, as its queue has them, and why: `[{ "row", "why" }]`.
    /// What it would take there is no part of its estimates (see `estimate_rows`).
    pub(super) async fn skipped(&self, j: &Job) -> Result<Vec<Value>> {
        let Some(Ok(label)) = self.config.parse(&j.label) else { return Ok(vec![]) };
        let spec = Spec { gitlab: j.on_gitlab(), ..self.config.machine_for(&label) };
        let Ok(queue) = self.config.queue_for(spec.queue.as_deref()) else { return Ok(vec![]) };
        let (mut out, order) = (vec![], self.rows_of(&queue, &self.connected_places().await?));
        for row in self.computer_runners().into_iter().filter(|r| *r != j.cloud && order.contains(r)) {
            if let Some(l) = self.goes_past(&row, &crate::hosts::of_runner(self.store, &row).await?, &spec) { out.push(json!({ "row": row, "why": l.said() })) }
        }
        Ok(out)
    }

    /// What is left until jobs come to a computer, what matters most first: `[{ "what": "github" | "off" | "arch" | "order",
    /// "title", "detail", "button", "page" }]`. `page`: where the button leads. With none, `arch`'s is a page of the app
    /// itself, and the others have no button: it is done in the dashboard, which `detail` says.
    pub(super) async fn lacks(&self, plane_url: &str, id: &str, hosts: &[Host]) -> Result<Vec<Value>> {
        let Some(h) = hosts.iter().find(|h| h.id == id) else { return Ok(vec![]) };
        let (name, this, now) = (self.config.name(), this(h), self.clock.now_ms());
        let (plain, any) = self.plain().await?;
        let lack = |what: &str, title: String, detail: String, button: &str, to: To| match page(to, plane_url) {
            Some(page) => json!({ "what": what, "title": title, "detail": detail, "button": button, "page": page }),
            None => json!({ "what": what, "title": title, "detail": format!("{detail} It is done in {name}'s dashboard.") }),
        };
        let mut out = vec![];
        // (Where a job was, one is connected. GitHub not saying just now is no news.)
        if self.config.gitlabs().next().is_none() && (self.config.app.is_none() || !any && self.installed_since(3_600_000).await == Some(false)) {
            out.push(lack("github", format!("{name} is not connected to GitHub yet"), "No jobs can come until it is.".into(), "Connect GitHub", To::CodeHost));
        }
        // (The first queue it is in: the default one, where it is in that.)
        let Some(p) = plain.iter().find(|p| p.order.contains(&h.runner)) else {
            out.push(lack("off", format!("No jobs are sent to {this}"), "Your computers are not in the order that jobs go by.".into(), "Change the order", To::Order(&self.config.default_queue())));
            return Ok(out)
        };
        // (Said while it is news: before the first job, and where one went past it or waits; not once somebody said it is fine.)
        if let Some(l) = self.goes_past(&h.runner, std::slice::from_ref(h), &p.spec).filter(|l| !l.soon && !self.config.routing.arch_fine.contains(&l.key())) {
            if !any || p.never || past(self.store, now).await?.iter().any(|w| w["runner"] == l.runner.as_str() && w["arch"] == l.arch.as_str()) {
                let title = format!("Jobs with runs-on: {} {}", p.label, if p.fails { "fail".to_string() } else if p.never { "wait".to_string() } else { format!("skip {this}") });
                let asks = format!("They ask for an {} machine, and {this}", l.arch);
                let detail = match &l.why {
                    Some(why) => format!("{asks} runs none yet: {why}."),
                    None if p.never => format!("{asks} runs {} ones. Nothing else is connected that can run them.", l.runs),
                    None => format!("{asks} runs {} ones.", l.runs),
                };
                out.push(if l.could && l.why.is_none() { json!({ "what": "arch", "title": title, "detail": detail, "button": format!("Run {} jobs too", l.arch) }) } else { lack("arch", title, detail, "Fix this", To::Computers) });
            }
        }
        if let Some(to) = p.to.as_deref().filter(|to| p.before(to, &h.runner)) {
            let to = crate::vendors::vendor(to).map_or_else(|| cloud_name(to), |v| v.name);
            out.push(lack("order", format!("{to} comes first"), format!("Jobs that {to} can take go there before {this}."), "Change the order", To::Order(&p.queue)));
        }
        Ok(out)
    }
}
