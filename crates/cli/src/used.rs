//! What a provider was used for this month, as the Providers list, its own page and `superci runners list` say it: the
//! minutes its jobs ran, what it gives for free and how much of that is gone, and what its jobs cost. All of it is as
//! the control plane counts it (its status).
use serde_json::Value;
use superci_core::vendors::{self, Vendor};
use superci_core::{catalog, hosts};

use crate::dashboard::{thousands, usd};
use crate::view::PlaneView;

/// The minutes its jobs ran, each job's rounded up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ran {
    Minutes(u64),
    /// Being added up: the days before an update come in over the minutes after it.
    Counting,
    /// The control plane is from before they were counted.
    Unsaid,
}

impl Ran {
    pub fn said(self) -> String { match self { Ran::Minutes(n) => format!("{} min", thousands(n as f64)), Ran::Counting => "Counting…".into(), Ran::Unsaid => "—".into() } }
}

/// The minutes of the jobs of each place `its` names.
pub fn ran(v: &PlaneView, its: impl Fn(&str) -> bool) -> Ran {
    match v.status.as_ref().and_then(|s| s.get("minutes")) {
        None => Ran::Unsaid,
        Some(Value::Object(by_place)) => Ran::Minutes(by_place.iter().filter(|(place, _)| its(place)).filter_map(|(_, n)| n.as_u64()).sum()),
        Some(_) => Ran::Counting,
    }
}

/// What it gives for free and how much of it is gone, in its own minutes or in dollars, for every account that has it
/// together: what one used past its own takes nothing of another's. (`once`: not each month, so what was used of it is
/// not this month's alone.)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Share { pub used: f64, pub of: f64, pub left: f64, pub dollars: bool, pub once: bool }

impl Share {
    /// How much of it is gone, from 0 to 1.
    pub fn gone(&self) -> f64 { 1.0 - self.left / self.of }
    pub fn left_said(&self) -> String { if self.dollars { usd(self.left) } else { thousands(self.left) } }
}

/// A provider's month.
#[derive(Debug, Clone, PartialEq)]
pub struct Month {
    pub ran: Ran,
    pub free: Option<Share>,
    /// What its jobs cost past what is free, in dollars, estimated.
    pub usd: f64,
    /// Computers of one's own: they cost nothing here.
    pub own: bool,
    /// Its bill, read this month, says that what its plan includes covers all of it.
    pub included: bool,
}

impl Month {
    /// The same in a row of some of its account's runners (`its`): the minutes theirs alone. What the account has for
    /// free and what its jobs cost, for all of its runners together: said in one of its rows (`all`), not in each.
    pub fn in_a_row_of(self, v: &PlaneView, its: &[&str], all: bool) -> Month {
        let ran = ran(v, |place| its.contains(&place));
        if all { Month { ran, ..self } } else { Month { ran, free: None, usd: 0.0, ..self } }
    }
    /// The figure it is known by: the free minutes used, of those there are each month, else the minutes its jobs ran.
    pub fn used_said(&self) -> String {
        match self.free { Some(f) if !f.dollars && !f.once => format!("{} / {} min", thousands(f.used), thousands(f.of)), _ => self.ran.said() }
    }
    /// What goes with it: what is left for free, else what it cost; nothing, where neither is known.
    pub fn rest_said(&self) -> String {
        if self.own { return "always free".into() }
        match self.free {
            Some(f) if f.left > 0.0 || self.usd <= 0.0 => format!("{} free left", f.left_said()),
            Some(_) => format!("≈ {} past free", usd(self.usd)),
            None if self.usd <= 0.0 => String::new(),
            None => format!("≈ {}{}", usd(self.usd), if self.included { ", included" } else { "" }),
        }
    }
}

/// An account's month (a runner service's, by its word).
pub fn month(v: &PlaneView, account: &str, now: u64) -> Month {
    let records = v.records();
    let ran = ran(v, |place| records.account_of(place) == account);
    if let Some(x) = vendors::vendor(account) {
        let each: Vec<Value> = v.vendor_owners(x.word).into_iter().map(|(_, y)| y).collect();
        // (Past a trial by days, or a plan's own minutes, is not known: what its jobs come to at its prices is no cost yet.)
        let usd = if vendors::nothing_free(x, now) || vendors::past_known(x, now) { sum(&each, "past_usd") } else { 0.0 };
        return Month { ran, free: given(x, &each, now), usd, own: false, included: false }
    }
    let provider = records.provider_of(account);
    let cost = v.spend_account(account);
    let bill = v.status.as_ref().map(|s| s["bills"][account].clone()).unwrap_or_default();
    // (A credit each month, against everything the account used: as its bill said, or by SuperCI's own count since.)
    let credit = catalog::provider(provider).and_then(|p| p.monthly_credit(v.routing().account_plan.get(account).map(String::as_str), now));
    let free = credit.map(|of| { let used = bill["metered"].as_f64().unwrap_or(0.0).max(cost); Share { used, of, left: (of - used).max(0.0), dollars: true, once: false } });
    let usd = free.map_or(cost, |f| (f.used - f.of).clamp(0.0, cost));
    Month { ran, free, usd, own: provider == hosts::PROVIDER, included: provider == "cloudflare" && bill["billed"].as_f64().is_some_and(|b| b <= 0.0) }
}

fn sum(each: &[Value], key: &str) -> f64 { each.iter().filter_map(|y| y[key].as_f64()).sum::<f64>() + 0.0 }

/// What a runner service gives for free, where it is counted, each account's added up: by its minutes left, or by its
/// credit's (one each month that it stops at by itself: its jobs' cost taken from it).
fn given(x: &'static Vendor, each: &[Value], now: u64) -> Option<Share> {
    let credit = vendors::counted_credit(x, now).or_else(|| x.monthly_credit(None, now));
    // (What an account had and has left, less than nothing where it used more. A control plane from before it said how
    // many minutes were used: not known.)
    let all: Vec<(f64, f64)> = each.iter().filter_map(|y| match (y["left"].as_f64(), credit) {
        (Some(left), _) => y["used"].as_f64().map(|used| (used + left, left)),
        (None, Some(of)) => Some((of, y["credit_left"].as_f64().unwrap_or_else(|| of - y["usd"].as_f64().unwrap_or(0.0)))),
        (None, None) => None,
    }).collect();
    let of: f64 = all.iter().map(|(of, _)| of).sum();
    let share = Share { used: all.iter().map(|(of, left)| of - left).sum(), of, left: all.iter().map(|(_, left)| left.max(0.0)).sum(), dollars: each.iter().all(|y| y["left"].is_null()), once: vendors::given_once(x, now) };
    Some(share).filter(|s| s.of > 0.0)
}

#[cfg(test)]
mod tests {
    use superci_core::catalog::Cap;

    use super::*;

    /// What is free at one that stops by itself at a credit each month (none SuperCI sends jobs to yet): each account's
    /// credit less what its jobs cost. A runner service from before its used minutes were said: not known.
    #[test]
    fn a_credit_each_month_that_a_provider_stops_at_by_itself_is_what_its_jobs_cost_taken_from_it() {
        let now = crate::dashboard::now_ms();
        let avrea = vendors::vendor("avrea").unwrap();
        let stops: &'static Vendor = Box::leak(Box::new(Vendor { cap: Cap::StopsItself, ..*avrea }));
        let each = |of: &[Value]| of.to_vec();
        let costs = [3.5, 14.0].map(|usd| serde_json::json!({ "left": null, "credit_left": null, "usd": usd }));
        assert_eq!(given(stops, &each(&costs), now), Some(Share { used: 17.5, of: 24.0, left: 8.5, dollars: true, once: false }));
        // (One SuperCI counts: as the control plane says what is left.)
        assert_eq!(given(avrea, &each(&[serde_json::json!({ "left": null, "credit_left": 2.0, "usd": 9.0 })]), now), Some(Share { used: 10.0, of: 12.0, left: 2.0, dollars: true, once: false }));
        assert_eq!([given(stops, &[], now), given(vendors::vendor("namespace").unwrap(), &each(&costs), now), given(vendors::vendor("blacksmith").unwrap(), &each(&[serde_json::json!({ "left": 20.0 })]), now)], [None, None, None]);
    }
}
