//! What SuperCI may do at GitHub, each permission with what it is for: a page of its own under the control plane's
//! Permissions, and above it whatever is asked anew. An App is either an organization's own, which its owner changes, or
//! the one everybody's CI shares where this is served (`Place::shared_app`), which nobody changes from here. Either way
//! an owner of the account accepts at GitHub what an App asks for anew, and until then all it had goes on; what an App
//! stops asking for is gone at GitHub at once, with nothing to accept.
use super::*;
use superci_core::permissions::{github, github_label_rows, github_missing, Need};

/// One permission, as people read it: its name at GitHub (and as GitHub writes it, `id`), what it is for, and whether it
/// changes anything.
#[derive(Clone)]
struct May { id: String, name: String, why: String, writes: bool }

impl May {
    /// ("Actions (write)": its level is said beside it, in words.)
    fn of(n: Need) -> May { May { id: n.id.into(), name: n.what.rsplit_once(" (").map_or(n.what, |(name, _)| name).into(), why: n.why.into(), writes: n.writes } }
    /// One nothing here knows: `pull_requests` is "Pull requests".
    fn unknown(id: &str, level: &serde_json::Value) -> May {
        let (first, rest) = id.split_at(id.chars().next().map_or(0, char::len_utf8));
        May { id: id.into(), name: format!("{}{}", first.to_uppercase(), rest.replace('_', " ")), why: String::new(), writes: rank(level) == 2 }
    }
    fn level(&self) -> &'static str { if self.writes { "Read and write" } else { "Read only" } }
    fn row(&self) -> String {
        let why = if self.why.is_empty() { String::new() } else { format!("<small>{}</small>", esc(&self.why)) };
        format!(r#"<div class="set-row gp-row"><span><strong>{}</strong>{why}</span><span class="gp-may">{}</span></div>"#, esc(&self.name), self.level())
    }
}

/// A permission's level at GitHub, to compare: none, reading, changing.
fn rank(level: &serde_json::Value) -> u8 { match level.as_str() { Some("write" | "admin") => 2, Some("read") => 1, _ => 0 } }

/// Everything known here that an App may ask an account of that kind for: what jobs need, what is used where it is
/// there, and what the place this is served from asks for beside.
fn known(org: bool) -> Vec<May> { github(org).into_iter().chain(github_label_rows(org)).map(|(_, _, n)| n).chain(place::here().app_also(org)).map(May::of).collect() }

/// An App on an account.
pub(super) struct App<'a> {
    app: &'a serde_json::Value,
    /// Where it is installed; none: nowhere yet.
    on: Option<&'a serde_json::Value>,
    /// What this version uses and the App does not ask for: its owner adds it there. (Not of one everybody shares.)
    add: Vec<May>,
    /// What the account has still to accept: GitHub shows it all at once, so all of it is said.
    accept: Vec<May>,
    /// What it has and nothing here uses.
    unused: Vec<May>,
    /// Something of it is needed for jobs, not only used where it is there.
    needed: bool,
}

/// Every App of a control plane, on each account it is installed on. (Whatever GitHub has not said is not guessed at.)
pub(super) fn apps(st: &serde_json::Value) -> Vec<App<'_>> {
    let label_rows = st["routing"]["order"].as_array().is_some_and(|o| o.iter().any(|p| p["off"] != true && p["cloud"].as_str().and_then(superci_core::vendors::vendor).is_some()));
    let all = match st["apps"].as_array() { Some(a) => a.iter().collect(), None if st["app"].is_object() => vec![&st["app"]], None => vec![] };
    all.into_iter().flat_map(|app| {
        let on = installs_of(st, app);
        if on.is_empty() { vec![(app, None)] } else { on.into_iter().map(|i| (app, Some(i))).collect() }
    }).map(|(app, on)| {
        let org = app["org"] != false;
        let shared = place::here().shared_app(org).is_some();
        // (An older control plane says its one App's permissions apart.)
        let asks = if app["permissions"].is_object() { &app["permissions"] } else { &st["permissions"]["github_app"] };
        let used = known(org);
        let named = |(id, level): (&String, &serde_json::Value)| used.iter().find(|m| m.id == *id).cloned().unwrap_or_else(|| May::unknown(id, level));
        let lacks = |of: &serde_json::Value| -> Vec<May> { if !of.is_object() { return vec![] } github_missing(of, org, false).into_iter().chain(if label_rows { github_missing(of, org, true) } else { vec![] }).map(May::of).collect() };
        let add = if shared { vec![] } else { lacks(asks) };
        let accept = match (on.map(|i| &i["permissions"]).filter(|p| p.is_object()), asks.as_object()) {
            (Some(has), Some(asks)) => asks.iter().filter(|(id, level)| rank(level) > rank(&has[id.as_str()])).map(named).collect(),
            (Some(has), None) => lacks(has),
            _ => vec![],
        };
        let unused = if shared { vec![] } else { asks.as_object().into_iter().flatten().filter(|(id, _)| !used.iter().any(|m| m.id == **id)).map(named).collect() };
        let needed = add.iter().chain(&accept).any(|m| github(org).iter().any(|(id, _, _)| *id == m.id));
        App { app, on, add, accept, unused, needed }
    }).collect()
}

/// Where an account looks after an App it has: which repositories it is on, and taking it off.
pub(super) fn installed_at(host: Option<&str>, org: bool, i: &serde_json::Value) -> String {
    let web = github::web_base(host);
    if org { format!("{web}/organizations/{}/settings/installations/{}", i["account"].as_str().unwrap_or_default(), i["id"]) } else { format!("{web}/settings/installations/{}", i["id"]) }
}

/// Where an owner accepts what an App asks for anew.
fn accepted_at(host: Option<&str>, org: bool, i: &serde_json::Value) -> String { format!("{}/permissions/update", installed_at(host, org, i)) }

impl App<'_> {
    pub(super) fn id(&self) -> String { format!("gh-{}", self.on.and_then(|i| i["id"].as_u64()).or(self.app["id"].as_u64()).unwrap_or_default()) }
    fn host(&self) -> Option<&str> { self.app["host"].as_str() }
    fn org(&self) -> bool { self.app["org"] != false }
    fn slug(&self) -> &str { self.app["slug"].as_str().unwrap_or_default() }
    fn account(&self) -> &str { self.on.and_then(|i| i["account"].as_str()).or(self.app["owner"].as_str()).unwrap_or_default() }
    /// The App by what people know it as: the one everybody shares by its name, their own by its address at GitHub.
    fn name(&self) -> String { place::here().shared_app(self.org()).map(str::to_string).unwrap_or_else(|| format!("Your App {}", self.slug())) }
    fn settings(&self) -> String { format!("{}/permissions", app_settings_link(self.host(), self.app["owner"].as_str().unwrap_or_default(), self.slug(), self.org())) }
    /// What it does not have yet: first what an App of their own has to ask for.
    fn lacks(&self) -> &[May] { if self.add.is_empty() { &self.accept } else { &self.add } }
    /// What an Admin said not now to. None: a control plane of before keeps none.
    fn put_off(&self) -> Option<&Vec<serde_json::Value>> { self.on.and_then(|i| i["later"].as_array()) }
    /// Whether that is all that waits to be accepted.
    fn later(&self) -> bool { !self.needed && self.put_off().is_some_and(|off| self.accept.iter().all(|m| off.iter().any(|l| l == m.id.as_str()))) }
    /// Whether it is said where people look first: what jobs need, always; what GitHub waits for somebody to accept, until
    /// an Admin says not now. (What an organization could add to an App of its own is said on this page alone.)
    fn asks(&self) -> bool { self.needed || (!self.accept.is_empty() && !self.later()) }

    /// How it stands in a few words, for its row under Permissions, and whether something waits.
    pub(super) fn said(&self, several: bool) -> (String, bool) {
        let count = |n: usize| format!("{n} permission{}", if n == 1 { "" } else { "s" });
        if !self.add.is_empty() { return (format!("{}: {} to add in its App{}", self.account(), count(self.add.len()), if self.needed { "" } else { ", if you like" }), true) }
        if !self.accept.is_empty() { return (format!("{} has {} to accept", self.account(), count(self.accept.len())), true) }
        (match place::here().shared_app(self.org()) { Some(name) => format!("{name} on {}", self.account()), None => format!("{}App {}", if several { format!("{}: ", self.account()) } else { String::new() }, self.slug()) }, false)
    }

    /// Whom GitHub has asked: an organization's owners, any of whom may accept, or the account itself.
    fn asked(&self) -> String {
        let who = format!("<b>{}</b>", esc(self.account()));
        if self.org() { format!("GitHub has mailed the owners of {who}: any of them can accept.") } else { format!("GitHub has mailed {who} to accept.") }
    }
    /// What goes on without it: everything, or the jobs that need one of them.
    fn until(&self) -> String {
        let need: Vec<String> = self.lacks().iter().filter(|m| github(self.org()).iter().any(|(id, _, _)| *id == m.id)).map(|m| esc(&m.name)).collect();
        if need.is_empty() { "Until then everything works as before.".into() } else { format!("Jobs need {}.", need.join(" and ")) }
    }

    /// What it asks for anew, and where that is given.
    fn ask(&self) -> String {
        let lacks = self.lacks();
        if lacks.is_empty() { return String::new() }
        let until = self.until();
        let (said, steps) = match self.on.filter(|_| self.add.is_empty()) {
            Some(i) => {
                let at = accepted_at(self.host(), self.org(), i);
                let not_now = if self.asks() && !self.needed && self.put_off().is_some() {
                    format!(r#"<form method="post" action="/permissions/later"><input type="hidden" name="installation" value="{}"><input type="hidden" name="what" value="{}"><button class="button gp-not sm">Not now</button></form>"#, i["id"], esc(&lacks.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(",")))
                } else if self.later() { r#"<span class="note">Put off: no other page mentions it.</span>"#.into() } else { String::new() };
                (format!("{} {until}", self.asked()),
                    format!(r#"<div class="gp-do"><a class="button primary sm" href="{0}" target="_blank" rel="noopener">Accept on GitHub ↗</a><button type="button" class="button secondary sm" data-link="{0}" onclick="var b=this;navigator.clipboard.writeText(b.dataset.link).then(function(){{b.textContent='Copied'}},function(){{}})">Copy link for an owner</button>{not_now}</div>"#, esc(&at)))
            }
            // An App of their own that does not ask for it yet: added there first, and then GitHub has something to accept.
            None => {
                let place = lacks.iter().map(|m| match m.id.as_str() { "actions" => "Repository permissions → Actions → Read and write", "administration" => "Repository permissions → Administration → Read and write",
                    "organization_self_hosted_runners" => "Organization permissions → Self-hosted runners → Read and write", _ => "Organization permissions → Administration → Read-only" }).collect::<Vec<_>>().join("; ");
                (format!("This version of SuperCI can use {}. {until}", if lacks.len() == 1 { "it" } else { "them" }),
                    format!(r#"<ol class="pc-steps"><li><span>Add to your App</span><small class="note">{place}, then Save changes.</small><a class="button primary sm" href="{}" target="_blank" rel="noopener">Open App settings ↗</a></li><li><span>Accept</span><small class="note">GitHub then asks {} to accept.</small>{}</li></ol>"#, esc(&self.settings()), if self.org() { format!("an owner of {}", esc(self.account())) } else { esc(self.account()) },
                        self.on.map(|i| format!(r#"<a class="button secondary sm" href="{}" target="_blank" rel="noopener">Accept on GitHub ↗</a>"#, esc(&accepted_at(self.host(), self.org(), i)))).unwrap_or_default()))
            }
        };
        format!(r#"<section class="gp-ask"><h2>{}</h2><p>{said}</p><div class="gp-list">{}</div>{steps}</section>"#, if lacks.len() == 1 { "One more permission".to_string() } else { format!("{} more permissions", lacks.len()) }, lacks.iter().map(May::row).collect::<String>())
    }

    /// What it has: as the account accepted it, else as the App asks for it.
    fn has(&self) -> &serde_json::Value { self.on.map(|i| &i["permissions"]).filter(|p| p.is_object()).unwrap_or(&self.app["permissions"]) }

    /// All it may do now, and what of that nothing uses.
    fn may(&self, several: bool) -> String {
        let has = self.has();
        let rows = known(self.org()).into_iter().filter(|m| rank(&has[m.id.as_str()]) > 0).map(|m| May { writes: rank(&has[m.id.as_str()]) == 2, ..m }.row()).collect::<String>();
        let manage = self.on.map(|i| format!(r#"<a class="button secondary sm" href="{}" target="_blank" rel="noopener">Manage on GitHub ↗</a>"#, esc(&installed_at(self.host(), self.org(), i)))).unwrap_or_default();
        let may = if rows.is_empty() { r#"<p class="note">GitHub did not say. Look again in a minute.</p>"#.into() } else { format!(r#"<div class="gp-list">{rows}</div>"#) };
        let it = if self.unused.len() == 1 { "it" } else { "them" };
        let unused = if self.unused.is_empty() { String::new() } else {
            format!(r#"<section class="gp-sec"><div class="sec-head"><h2>Not used any more</h2><a class="button secondary sm" href="{}" target="_blank" rel="noopener">Open App settings ↗</a></div><p class="gp-say">SuperCI works the same without {it}. You can take {it} away in the App's settings.</p><div class="gp-list">{}</div></section>"#,
                esc(&self.settings()), self.unused.iter().map(May::row).collect::<String>())
        };
        format!(r#"<section class="gp-sec" id="{}"><div class="sec-head"><h2>What it may do{}</h2>{manage}</div>{may}</section>{unused}"#, self.id(), if several { format!(" on {}", esc(self.account())) } else { String::new() })
    }
}

/// The line on Overview and on the control plane's page while something waits, to the page that says what and why.
pub(super) fn notice(v: &PlaneView) -> String {
    apps(v.status.as_ref().unwrap_or(&serde_json::Value::Null)).iter().filter(|a| a.asks()).map(|a| {
        let what = match a.lacks() { [one] => format!("one more permission on GitHub: {}, {}", esc(&one.name.to_lowercase()), one.level().to_lowercase()), more => format!("{} more permissions on GitHub", more.len()) };
        let said = if a.needed { format!("Jobs from <b>{}</b> need {what}.", esc(a.account())) } else { format!("<b>{}</b> asks <b>{}</b> for {what}. Until it is accepted, everything works as before.", esc(&a.name()), esc(a.account())) };
        format!(r#"<div class="notice asks"><i class="dot"></i><span>{said}</span><a class="button secondary sm" href="/?p=planes&inspect=github">Review</a></div>"#)
    }).collect()
}

/// The page: for each App on each account what it asks for anew, then all it may do.
pub(super) fn page(v: &PlaneView, crumb: &str, said: &str) -> String {
    let all = apps(v.status.as_ref().unwrap_or(&serde_json::Value::Null));
    let several = all.len() > 1;
    // (Only where it is so: no App here may read what is in a repository.)
    let blind = all.iter().all(|a| a.has().is_object() && ["contents", "single_file"].iter().all(|p| rank(&a.has()[*p]) == 0));
    let sub = format!("{} runners and follow{} your jobs.{}", match all.as_slice() { [one] => format!("{} registers", esc(&one.name())), _ => "SuperCI's Apps register".into() }, if several { "" } else { "s" }, if !blind { "" } else if several { " They cannot read your code." } else { " It cannot read your code." });
    format!(r#"{crumb}{said}<div class="gp-page"><p class="gp-say">{sub}</p>{}</div>"#, all.iter().map(|a| format!("{}{}", a.ask(), a.may(several))).collect::<String>())
}
