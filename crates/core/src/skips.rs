//! What keeps jobs from this CI's own computers, said before any job runs. By queue: the computers its plain label goes
//! past for their architecture, and where such a job goes instead (`skips`: the dashboard's and the CLI's). By computer:
//! what is left to set up until jobs come to it (`lacks`), which the app on it says.
use super::*;
use crate::archs::{lacking, past, Lack};
use crate::hosts::Host;
use crate::ways::{page, To};
use serde_json::{json, Value};

/// A queue's plain label, what it asks for, where a job with it goes now (none: nowhere), whether it never goes anywhere as
/// things are set (it waits for somebody to change that, or fails), and the queue's rows in order.
struct Plain { queue: String, label: String, spec: Spec, to: Option<String>, never: bool, order: Vec<String> }

impl Plain {
    /// Whether a row comes before another in the order (one that is none of its rows: after all).
    fn before(&self, row: &str, other: &str) -> bool { let at = |r: &str| self.order.iter().position(|o| o == r).unwrap_or(usize::MAX); at(row) < at(other) }
}

/// "jobs of this Mac": what a computer is called in its own app.
fn this(h: &Host) -> &'static str { match h.machine.os.as_str() { "macos" => "this Mac", "windows" => "this PC", _ => "this computer" } }

impl ControlPlane<'_> {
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
            // (A place connected that the order never had is written into it by the next job: see `place`.)
            let order = match self.config.routing.with_connected(&connected).filter(|_| named.is_none()) { Some(o) => o.into_iter().filter(|p| !p.off).map(|p| p.cloud).collect(), None => q.order.clone() };
            let whose = newest.as_ref().map_or(("", false), |j| (j.repo.as_str(), j.public));
            let (to, never) = match self.place(None, &q, &spec, false, false, &SpotOut::default(), false, &[], Some(whose), None, Comes::Route).await? {
                Placement::Run(p, _) => (p.into_iter().next().map(|p| p.0), false),
                Placement::Wait(_, passed) => (None, passed.arch.is_some_and(|a| !a.soon)),
                _ => (None, true),
            };
            out.push(Plain { queue: q.name.clone(), label, spec, to, never, order });
        }
        Ok((out, newest.is_some()))
    }

    /// The computers each queue's plain label goes past, as they are of another architecture than it asks for: `[{ "queue",
    /// "label", "runner", "lack" (see `archs::Lack`), "said", "to" (where such a job goes now; null: nowhere), "never" (nor
    /// later, until somebody changes something), "first" (that comes after them in the order), "week" (jobs that went past
    /// them), "waits" (jobs that wait for them now), "fine" (somebody said so) }]`.
    pub(super) async fn skips(&self, hosts: &[Host], live: &[Job]) -> Result<Vec<Value>> {
        let runners = self.computer_runners();
        if hosts.is_empty() || runners.is_empty() { return Ok(vec![]) }
        let (now, queues) = (self.clock.now_ms(), self.config.queues());
        let went = past(self.store, now).await?;
        let mut out = vec![];
        for p in self.plain().await?.0 {
            for row in runners.iter().filter(|r| p.order.contains(r)) {
                let its: Vec<Host> = hosts.iter().filter(|h| h.runner == *row).cloned().collect();
                let Some(lack) = goes_past(row, &its, &p.spec, now) else { continue };
                let week = went.iter().find(|w| w["runner"] == row.as_str() && w["arch"] == lack.arch.as_str()).map_or(0, |w| w["week"].as_u64().unwrap_or(0));
                let waits = live.iter().filter(|j| j.state == "waiting" && j.no_arch.as_ref().is_some_and(|a| a.key() == lack.key()) && now_named(&j.queue, &queues) == p.queue).count();
                let first = p.to.as_deref().is_some_and(|to| p.before(row, to));
                out.push(json!({ "queue": p.queue, "label": p.label, "runner": row, "said": lack.said(), "to": p.to, "never": p.never, "first": first, "week": week, "waits": waits, "fine": self.config.routing.arch_fine.contains(&lack.key()), "lack": lack }));
            }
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
        if let Some(l) = goes_past(&h.runner, std::slice::from_ref(h), &p.spec, now).filter(|l| !l.soon && !self.config.routing.arch_fine.contains(&l.key())) {
            if !any || p.never || past(self.store, now).await?.iter().any(|w| w["runner"] == l.runner.as_str() && w["arch"] == l.arch.as_str()) {
                let title = format!("Jobs with runs-on: {} {}", p.label, if p.never { "wait".to_string() } else { format!("skip {this}") });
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

/// A row of computers a job goes past for their architecture alone: none of those that are on takes it as it is.
fn goes_past(row: &str, its: &[Host], spec: &Spec, now: u64) -> Option<Lack> {
    if its.iter().any(|h| h.on(now) && h.fit_job(spec, None).is_ok()) { return None }
    lacking(row, its, spec, None, now)
}
