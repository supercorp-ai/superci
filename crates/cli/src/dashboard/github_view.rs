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
        App { app, on, add, accept, unused }
    }).collect()
}

/// Where an account looks after an App it has: which repositories it is on, and taking it off.
pub(super) fn installed_at(host: Option<&str>, org: bool, i: &serde_json::Value) -> String {
    let web = github::web_base(host);
    if org { format!("{web}/organizations/{}/settings/installations/{}", i["account"].as_str().unwrap_or_default(), i["id"]) } else { format!("{web}/settings/installations/{}", i["id"]) }
}

/// Where an account looks after every App it has, to take another SuperCI's off; and which of them is this control
/// plane's, which stays. None while it is not known to be on that account.
pub(super) fn beside_others(st: &serde_json::Value, account: &str) -> Option<(String, String)> {
    let here = apps(st).into_iter().find(|a| a.on.is_some_and(|i| i["account"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(account))))?;
    let web = github::web_base(here.host());
    Some((if here.org() { format!("{web}/organizations/{account}/settings/installations") } else { format!("{web}/settings/installations") }, here.app["slug"].as_str().unwrap_or_default().to_string()))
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
    /// Those of them jobs need, by name. (The others are used where they are there.)
    fn needs(&self, of: &[May]) -> Vec<String> { of.iter().filter(|m| github(self.org()).iter().any(|(id, _, _)| *id == m.id)).map(|m| esc(&m.name)).collect() }
    /// What it does not have yet, and whether an App of their own has to ask for it first. One of the two at a time: what
    /// jobs need, then what GitHub waits for somebody to accept, then what is only worth adding.
    fn lacks(&self) -> (&[May], bool) { if self.accept.is_empty() || !self.needs(&self.add).is_empty() { (&self.add, true) } else { (&self.accept, false) } }
    fn needed(&self) -> bool { !self.needs(self.lacks().0).is_empty() }
    /// What an Admin said not now to. None: a control plane of before keeps none.
    fn put_off(&self) -> Option<&Vec<serde_json::Value>> { self.on.and_then(|i| i["later"].as_array()) }
    /// Whether that is all that waits to be accepted.
    fn later(&self) -> bool { self.put_off().is_some_and(|off| self.accept.iter().all(|m| off.iter().any(|l| l == m.id.as_str()))) }
    /// Whether it is said where people look first: what jobs need, always; what GitHub waits for somebody to accept, until
    /// an Admin says not now. (What an organization could add to an App of its own is said on this page alone.)
    fn asks(&self) -> bool { self.needed() || !(self.lacks().1 || self.later()) }

    /// How it stands in a few words, for its row under Permissions, and its state there: loud only while other pages say it
    /// too.
    pub(super) fn said(&self, several: bool) -> (String, String) {
        let count = |n: usize| format!("{n} permission{}", if n == 1 { "" } else { "s" });
        let state = |said: &str| pill(if self.asks() { "open" } else { "" }, said);
        match self.lacks() {
            ([], _) => (match place::here().shared_app(self.org()) { Some(name) => format!("{name} on {}", self.account()), None => format!("{}App {}", if several { format!("{}: ", self.account()) } else { String::new() }, self.slug()) }, pill("good", "Up to date")),
            (add, true) => (format!("{}: {} to add in its App", self.account(), count(add.len())), state(if self.needed() { "To add" } else { "Optional" })),
            (accept, false) => (format!("{} has {} to accept", self.account(), count(accept.len())), state("To accept")),
        }
    }

    /// Whom GitHub has asked: an organization's owners, any of whom may accept, or the account itself.
    fn asked(&self) -> String {
        let who = format!("<b>{}</b>", esc(self.account()));
        if self.org() { format!("GitHub has mailed the owners of {who}: any of them can accept.") } else { format!("GitHub has mailed {who} to accept.") }
    }
    /// What goes on without it: everything, or the jobs that need one of them.
    fn until(&self) -> String {
        let need = self.needs(self.lacks().0);
        if need.is_empty() { "Until then everything works as before.".into() } else { format!("Jobs need {}.", need.join(" and ")) }
    }

    /// What it asks for anew, and where that is given.
    fn ask(&self) -> String {
        let (lacks, add) = self.lacks();
        if lacks.is_empty() { return String::new() }
        let until = self.until();
        let (said, steps) = match self.on.filter(|_| !add) {
            Some(i) => {
                let at = accepted_at(self.host(), self.org(), i);
                let not_now = if self.needed() || self.put_off().is_none() { String::new() } else if self.later() { r#"<span class="note">Put off: no other page mentions it.</span>"#.into() } else {
                    format!(r#"<form method="post" action="/permissions/later"><input type="hidden" name="installation" value="{}"><input type="hidden" name="what" value="{}"><button class="button gp-not sm">Not now</button></form>"#, i["id"], esc(&lacks.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(",")))
                };
                (format!("{} {until}", self.asked()),
                    format!(r#"<div class="gp-do"><a class="button primary sm" href="{0}" target="_blank" rel="noopener">Accept on GitHub ↗</a><button type="button" class="button secondary sm" data-link="{0}" onclick="var b=this;navigator.clipboard.writeText(b.dataset.link).then(function(){{b.textContent='Copied'}},function(){{}})">Copy link for an owner</button>{not_now}</div>"#, esc(&at)))
            }
            // An App of their own that does not ask for it yet: added there first, and then GitHub has something to accept.
            None => {
                let place = lacks.iter().map(|m| match m.id.as_str() { "actions" => "Repository permissions → Actions → Read and write", "administration" => "Repository permissions → Administration → Read and write",
                    "organization_self_hosted_runners" => "Organization permissions → Self-hosted runners → Read and write", "metadata" => "Repository permissions → Metadata → Read-only", _ => "Organization permissions → Administration → Read-only" }).collect::<Vec<_>>().join("; ");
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
        let what = match a.lacks().0 { [one] => format!("one more permission on GitHub: {}, {}", esc(&one.name.to_lowercase()), one.level().to_lowercase()), more => format!("{} more permissions on GitHub", more.len()) };
        let said = if a.needed() { format!("Jobs from <b>{}</b> need {what}.", esc(a.account())) } else { format!("<b>{}</b> asks <b>{}</b> for {what}. Until {} accepted, everything works as before.", esc(&a.name()), esc(a.account()), if a.lacks().0.len() == 1 { "it is" } else { "they are" }) };
        format!(r#"<div class="notice asks"><i class="dot"></i><span>{said}</span><a class="button secondary sm" href="/?p=planes&inspect=github">Review</a></div>"#)
    }).collect()
}

/// The page: for each App on each account what it asks for anew, then all it may do.
pub(super) fn page(v: &PlaneView, crumb: &str, said: &str) -> String {
    let all = apps(v.status.as_ref().unwrap_or(&serde_json::Value::Null));
    if all.is_empty() { return format!(r#"{crumb}{said}<div class="notice asks"><i class="dot faint"></i><span>No GitHub account is connected here yet.</span>{}</div>"#, connect_github(v)) }
    let several = all.len() > 1;
    // (Only where it is so: no App here may read what is in a repository.)
    let blind = all.iter().all(|a| a.has().is_object() && ["contents", "single_file"].iter().all(|p| rank(&a.has()[*p]) == 0));
    let sub = format!("{} runners and follow{} your jobs.{}", match all.as_slice() { [one] => format!("{} registers", esc(&one.name())), _ => "SuperCI's Apps register".into() }, if several { "" } else { "s" }, if !blind { "" } else if several { " They cannot read your code." } else { " It cannot read your code." });
    format!(r#"{crumb}{said}<div class="gp-page"><p class="gp-say">{sub}</p>{}</div>"#, all.iter().map(|a| format!("{}{}", a.ask(), a.may(several))).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::rest_tests::{aws_plane, seen_as, NOWHERE};
    use serde_json::{json, Value};

    /// SuperCI served for many, whose CIs all have its Apps.
    struct Shared;
    impl place::Place for Shared {
        fn shared_app(&self, org: bool) -> Option<&'static str> { Some(if org { "Acme Cloud" } else { "Acme Cloud Personal" }) }
        fn app_also(&self, org: bool) -> Vec<Need> { if org { vec![Need { id: "members", what: "Members (read)", why: "To know who is in it.", since: "0.1.0", writes: false }] } else { vec![] } }
    }
    fn shared<T>(what: impl FnOnce() -> T) -> T {
        place::OF_THIS_TEST.with(|p| p.set(Some(&Shared)));
        let out = what();
        place::OF_THIS_TEST.with(|p| p.set(None));
        out
    }

    /// What jobs need of an organization (`with` this beside, or `without` that).
    fn needed() -> Value { json!({ "organization_self_hosted_runners": "write", "actions": "write", "metadata": "read" }) }
    fn with(mut p: Value, id: &str, level: &str) -> Value { p[id] = level.into(); p }
    fn without(mut p: Value, id: &str) -> Value { p.as_object_mut().unwrap().remove(id); p }

    /// Acme's App, asking for `asks`, on acme, which accepted `has` and put off `later`.
    fn status(asks: Value, has: Value, later: Value) -> Value {
        json!({ "apps": [{ "id": 1, "slug": "superci-acme", "owner": "acme", "org": true, "permissions": asks }],
            "installations": [{ "id": 42, "account": "acme", "repositories": "all", "permissions": has, "app": 1, "later": later }] })
    }
    fn view(st: Value) -> PlaneView { seen_as(aws_plane("p1", NOWHERE), st) }
    /// The page, what its rows say (each with its state, loud where other pages say it too), and the lines elsewhere.
    fn all(st: Value) -> (String, Vec<(String, String)>, String) {
        let v = view(st);
        let several = apps(v.status.as_ref().unwrap()).len() > 1;
        (page(&v, "", ""), apps(v.status.as_ref().unwrap()).iter().map(|a| a.said(several)).collect(), notice(&v))
    }
    fn loud(said: &str, state: &str) -> (String, String) { (said.into(), pill("open", state)) }
    fn quiet(said: &str, state: &str) -> (String, String) { (said.into(), pill("", state)) }
    fn fine(said: &str) -> (String, String) { (said.into(), pill("good", "Up to date")) }
    fn row(name: &str, level: &str) -> String { format!(r#"<span><strong>{name}</strong>"#) + "|" + &format!(r#"<span class="gp-may">{level}</span>"#) }
    /// Whether a part of the page has a permission's row, at this level.
    fn has_row(part: &str, name: &str, level: &str) -> bool {
        let r = row(name, level);
        let (name, level) = r.split_once('|').unwrap();
        part.split(r#"<div class="set-row gp-row">"#).any(|r| r.starts_with(name) && r.contains(level))
    }

    /// With all it needs: every permission it has, with why, and nothing asked anywhere.
    #[test]
    fn what_an_app_may_do_is_said_with_why() {
        let v = view(status(needed(), needed(), json!([])));
        let html = page(&v, "<i>back</i>", "<i>done</i>");
        assert!(html.starts_with("<i>back</i><i>done</i>"), "{html}");
        let words = plain(&html);
        assert!(words.contains("Your App superci-acme registers runners and follows your jobs. It cannot read your code. What it may do"), "{words}");
        assert!(has_row(&html, "Self-hosted runners", "Read and write") && has_row(&html, "Actions", "Read and write") && has_row(&html, "Metadata", "Read only") && !html.contains("Organization administration"), "{html}");
        assert!(words.contains("To read runs and their logs") && html.contains(r#"href="https://github.com/organizations/acme/settings/installations/42" target="_blank" rel="noopener">Manage on GitHub ↗</a>"#), "{html}");
        assert!(!html.contains("gp-ask") && !html.contains("Not used any more"), "{html}");
        assert_eq!((apps(v.status.as_ref().unwrap())[0].said(false), notice(&v)), (fine("App superci-acme"), String::new()));
        // Before GitHub is there, and from a control plane that does not answer: where it is connected, and none of it.
        for (v, to) in [(view(json!({ "apps": [] })), ""), (view(json!({ "gitlab": { "url": "https://gitlab.com" } })), "&manage=1"), (PlaneView { status: None, ..view(json!({})) }, "")] {
            assert_eq!(notice(&v), "");
            let html = page(&v, "<i>back</i>", "<i>done</i>");
            assert!(html.starts_with("<i>back</i><i>done</i>") && html.contains("No GitHub account is connected here yet.") && html.contains(&format!(r#"href="/?p=repos{to}">Connect GitHub</a>"#)) && !html.contains("What it may do") && !html.contains("your code"), "{html}");
        }
    }

    /// Where GitHub is connected, an App of their own is managed in its settings, and one everybody shares where it is
    /// installed; before it is, there is only that to do.
    #[test]
    fn where_github_is_connected_its_app_is_managed_where_it_can_be() {
        *lock(repos_manage()) = true;
        let card = |st: Value| Dashboard::new().repos_page(Some(&PlaneView { github: true, installed: true, ..view(st) }));
        let st = status(needed(), needed(), json!([]));
        let manage = |to: &str| format!(r#"href="https://github.com/organizations/acme/settings/{to}" target="_blank" rel="noopener">Manage on GitHub ↗</a>"#);
        let own = card(st.clone());
        assert!(plain(&own).contains("The App superci-acme: it registers runners and reads job events, never your code") && own.contains(&manage("apps/superci-acme")), "{own}");
        let of_all = shared(|| card(st.clone()));
        assert!(plain(&of_all).contains("Acme Cloud registers runners and reads job events, never your code") && of_all.contains(&manage("installations/42")) && !of_all.contains("settings/apps/"), "{of_all}");
        let mut nowhere = st;
        nowhere["installations"] = json!([]);
        let html = shared(|| card(nowhere));
        assert!(html.contains(">Install</a>") && !html.contains("Manage on GitHub"), "{html}");
        *lock(repos_manage()) = false;
    }

    /// An App of their own that does not ask for what this version uses: where that is added in its settings, then accepted.
    #[test]
    fn what_an_app_of_their_own_lacks_is_added_in_its_settings_first() {
        let less = without(needed(), "actions");
        let (html, said, notice) = all(status(less.clone(), less, json!([])));
        assert_eq!(said, [loud("acme: 1 permission to add in its App", "To add")]);
        assert!(notice.contains("Jobs from <b>acme</b> need one more permission on GitHub: actions, read and write.") && notice.contains(r#"href="/?p=planes&inspect=github">Review</a>"#), "{notice}");
        let (ask, may) = html.split_once("</section>").unwrap();
        let words = plain(ask);
        assert!(words.contains("One more permission") && words.contains("This version of SuperCI can use it. Jobs need Actions.") && has_row(ask, "Actions", "Read and write") && !has_row(may, "Actions", "Read and write"), "{html}");
        assert!(words.contains("Repository permissions → Actions → Read and write, then Save changes.") && ask.contains(r#"href="https://github.com/organizations/acme/settings/apps/superci-acme/permissions" target="_blank" rel="noopener">Open App settings ↗</a>"#), "{ask}");
        assert!(words.contains("GitHub then asks an owner of acme to accept.") && ask.contains(r#"href="https://github.com/organizations/acme/settings/installations/42/permissions/update" target="_blank" rel="noopener">Accept on GitHub ↗</a>"#), "{ask}");
        assert!(!ask.contains("Not now"), "{ask}");
        // Two of them, on an App that is installed nowhere yet: nothing to accept there.
        let mut st = status(json!({ "metadata": "read" }), Value::Null, json!([]));
        st["installations"] = json!([]);
        let (html, said, notice) = all(st);
        assert_eq!(said, [loud("acme: 2 permissions to add in its App", "To add")]);
        assert!(notice.contains("Jobs from <b>acme</b> need 2 more permissions on GitHub."), "{notice}");
        let words = plain(&html);
        assert!(html.contains("<h2>2 more permissions</h2>") && words.contains("This version of SuperCI can use them. Jobs need Self-hosted runners and Actions.") && words.contains("Organization permissions → Self-hosted runners → Read and write; Repository permissions → Actions → Read and write, then"), "{words}");
        assert!(!html.contains("Accept on GitHub") && !html.contains("Manage on GitHub"), "{html}");
        // A person's own App, on their account, at a GitHub of their own.
        let less = json!({ "metadata": "read", "actions": "write" });
        let mut st = status(less.clone(), less, json!([]));
        for (at, k, v) in [("apps", "org", json!(false)), ("apps", "owner", json!("ann")), ("apps", "slug", json!("superci-ann")), ("apps", "host", json!("ghe.acme.example")), ("installations", "account", json!("ann"))] { st[at][0][k] = v }
        let html = all(st).0;
        assert!(html.contains("Repository permissions → Administration → Read and write") && html.contains("GitHub then asks ann to accept."), "{html}");
        assert!(html.contains(r#"href="https://ghe.acme.example/settings/apps/superci-ann/permissions""#) && html.contains(r#"href="https://ghe.acme.example/settings/installations/42/permissions/update""#), "{html}");
        // (One that asks for next to nothing: what GitHub gives every App, too.)
        let mut bare = status(json!({ "actions": "write" }), json!({ "actions": "write" }), json!([]));
        bare["apps"][0]["org"] = json!(false);
        let html = all(bare).0;
        assert!(html.contains("Repository permissions → Administration → Read and write; Repository permissions → Metadata → Read-only"), "{html}");
    }

    /// With a runner service in the order, what tells which of them an organization has: worth adding, not needed, and so
    /// said on this page alone.
    #[test]
    fn what_is_only_worth_adding_is_said_where_permissions_are_and_nowhere_else() {
        let order = |order: Value| { let mut st = status(needed(), needed(), json!([])); st["routing"] = json!({ "order": order }); all(st) };
        let (html, said, notice) = order(json!([{ "cloud": "aws" }, { "cloud": "blacksmith" }]));
        assert_eq!((said, notice.as_str()), (vec![quiet("acme: 1 permission to add in its App", "Optional")], ""));
        let words = plain(&html);
        assert!(words.contains("This version of SuperCI can use it. Until then everything works as before.") && words.contains("Organization permissions → Administration → Read-only, then Save changes."), "{words}");
        // A runner service taken out, or a cloud alone: not even there.
        for none in [json!([{ "cloud": "aws" }, { "cloud": "blacksmith", "off": true }]), json!([{ "cloud": "aws" }]), json!([])] {
            let (html, said, _) = order(none);
            assert_eq!(said, [fine("App superci-acme")]);
            assert!(!html.contains("gp-ask"), "{html}");
        }
        // Beside one that GitHub waits for somebody to accept: that comes first, whether jobs need it or not; and before
        // both, what jobs need and the App does not ask for.
        let both = |asks: Value, has: Value| { let mut st = status(asks, has, json!([])); st["routing"] = json!({ "order": [{ "cloud": "blacksmith" }] }); all(st) };
        let (html, said, notice) = both(needed(), without(needed(), "actions"));
        assert_eq!(said, [loud("acme has 1 permission to accept", "To accept")]);
        assert!(notice.contains("Jobs from <b>acme</b> need one more permission on GitHub: actions, read and write.") && html.contains("any of them can accept. Jobs need Actions.") && !html.contains("Add to your App"), "{html}");
        let (html, said, notice) = both(with(needed(), "pull_requests", "read"), needed());
        assert_eq!(said, [loud("acme has 1 permission to accept", "To accept")]);
        assert!(notice.contains("for one more permission on GitHub: pull requests, read only.") && !html.contains("Add to your App"), "{html}");
        let less = without(needed(), "actions");
        let (html, said, notice) = both(with(less.clone(), "pull_requests", "read"), less);
        assert_eq!(said, [loud("acme: 2 permissions to add in its App", "To add")]);
        assert!(notice.contains("Jobs from <b>acme</b> need 2 more permissions on GitHub.") && html.contains("Repository permissions → Actions → Read and write; Organization permissions → Administration → Read-only, then"), "{html}");
    }

    /// What an App asks an account for anew: accepted at GitHub by any of its owners, or put off here, which holds until
    /// something else is asked for; what jobs need is not put off.
    #[test]
    fn what_is_asked_for_anew_is_accepted_on_github_or_put_off() {
        let admin = "organization_administration";
        let more = with(needed(), admin, "read");
        let (html, said, notice) = all(status(more.clone(), needed(), json!([])));
        assert_eq!(said, [loud("acme has 1 permission to accept", "To accept")]);
        assert!(notice.contains("<b>Your App superci-acme</b> asks <b>acme</b> for one more permission on GitHub: organization administration, read only. Until it is accepted, everything works as before."), "{notice}");
        let (ask, may) = html.split_once("</section>").unwrap();
        assert!(ask.contains("GitHub has mailed the owners of <b>acme</b>: any of them can accept. Until then everything works as before.") && has_row(ask, "Organization administration", "Read only") && !has_row(may, "Organization administration", "Read only"), "{html}");
        let at = "https://github.com/organizations/acme/settings/installations/42/permissions/update";
        assert!(ask.contains(&format!(r#"<a class="button primary sm" href="{at}" target="_blank" rel="noopener">Accept on GitHub ↗</a>"#)) && ask.contains(&format!(r#"data-link="{at}""#)), "{ask}");
        assert!(ask.contains(r#"action="/permissions/later""#) && ask.contains(r#"name="installation" value="42""#) && ask.contains(&format!(r#"name="what" value="{admin}""#)) && ask.contains(">Not now</button>"), "{ask}");
        // Put off: the page still has it, no other does. With one more asked for beside it: all of it is said again.
        let (html, said, notice) = all(status(more.clone(), needed(), json!([admin])));
        assert_eq!((said, notice.as_str()), (vec![quiet("acme has 1 permission to accept", "To accept")], ""));
        assert!(html.contains("Put off: no other page mentions it.") && html.contains("Accept on GitHub ↗") && !html.contains("Not now"), "{html}");
        let two = with(more.clone(), "pull_requests", "read");
        let (html, said, notice) = all(status(two, needed(), json!([admin])));
        assert_eq!(said, [loud("acme has 2 permissions to accept", "To accept")]);
        assert!(notice.contains("for 2 more permissions on GitHub.") && html.contains("<h2>2 more permissions</h2><p>GitHub has mailed") && html.contains(&format!(r#"name="what" value="{admin},pull_requests""#)), "{html}");
        // (One nothing here knows goes by GitHub's own name, with no why.)
        assert!(html.contains(r#"<span><strong>Pull requests</strong></span><span class="gp-may">Read only</span>"#), "{html}");
        // A control plane of before keeps nothing put off: there is no such button.
        let (html, _, notice) = all(status(more, needed(), Value::Null));
        assert!(!notice.is_empty() && !html.contains("Not now") && !html.contains("Put off"), "{html}");
        // What jobs need, or a level more of it: said whatever was put off.
        for has in [without(needed(), "actions"), with(needed(), "actions", "read")] {
            let (html, _, notice) = all(status(needed(), has, json!(["actions"])));
            assert!(notice.contains("Jobs from <b>acme</b> need one more permission on GitHub: actions, read and write.") && html.contains("any of them can accept. Jobs need Actions.") && !html.contains("Not now") && !html.contains("Put off"), "{html}");
        }
        // A person accepts for their own account.
        let mut st = status(json!({ "metadata": "read", "actions": "write", "administration": "write" }), json!({ "metadata": "read", "actions": "write" }), json!([]));
        for (at, k, v) in [("apps", "org", json!(false)), ("apps", "owner", json!("ann")), ("installations", "account", json!("ann"))] { st[at][0][k] = v }
        let html = all(st).0;
        assert!(html.contains("GitHub has mailed <b>ann</b> to accept. Jobs need Administration.") && html.contains(r#"href="https://github.com/settings/installations/42/permissions/update""#), "{html}");
    }

    /// What nothing here uses any more: said of an App of their own, which they can take it away from.
    #[test]
    fn what_is_not_used_any_more_is_said_of_an_app_of_their_own() {
        let one = with(needed(), "checks", "read");
        let (html, said, notice) = all(status(one.clone(), one.clone(), json!([])));
        assert_eq!((said, notice.as_str()), (vec![fine("App superci-acme")], ""));
        let (may, unused) = html.split_once("Not used any more").unwrap();
        assert!(unused.contains("SuperCI works the same without it. You can take it away in the App's settings.") && has_row(unused, "Checks", "Read only") && !has_row(may, "Checks", "Read only") && unused.contains(r#"href="https://github.com/organizations/acme/settings/apps/superci-acme/permissions""#), "{html}");
        let two = with(one, "deployments", "admin");
        let html = all(status(two.clone(), two.clone(), json!([]))).0;
        assert!(html.contains("without them. You can take them away") && has_row(&html, "Deployments", "Read and write"), "{html}");
        // The one everybody shares is not theirs to change.
        assert!(!shared(|| all(status(two.clone(), two, json!([]))).0).contains("Not used any more"));
    }

    /// Where every CI has the same App: called by its name, with what it is for there beside, and asked for nothing that is
    /// not its own doing.
    #[test]
    fn an_app_everybody_shares_goes_by_its_name() {
        shared(|| {
            let has = with(needed(), "members", "read");
            let (html, said, notice) = all(status(has.clone(), has.clone(), json!([])));
            assert_eq!((said, notice.as_str()), (vec![fine("Acme Cloud on acme")], ""));
            assert!(html.contains("Acme Cloud registers runners") && has_row(&html, "Members", "Read only") && html.contains("To know who is in it."), "{html}");
            // Less than jobs need: nothing they could add to it themselves.
            let less = without(has.clone(), "actions");
            assert_eq!(all(status(less.clone(), less, json!([]))).1, [fine("Acme Cloud on acme")]);
            let notice = all(status(with(has.clone(), "organization_administration", "read"), has, json!([]))).2;
            assert!(notice.contains("<b>Acme Cloud</b> asks <b>acme</b> for one more permission on GitHub"), "{notice}");
        });
    }

    /// Several Apps, each where it is installed: a part of the page each, and whose is said.
    #[test]
    fn several_apps_are_said_apart_and_code_is_only_out_of_reach_where_it_is() {
        let two = |has: Value| { let mut st = status(needed(), needed(), json!([]));
            st["apps"].as_array_mut().unwrap().push(json!({ "id": 2, "slug": "superci-beta", "owner": "beta", "org": true, "permissions": has }));
            st["installations"].as_array_mut().unwrap().push(json!({ "id": 43, "account": "beta", "permissions": has, "app": 2, "later": [] }));
            all(st) };
        let (html, said, _) = two(needed());
        assert_eq!(said, [fine("acme: App superci-acme"), fine("beta: App superci-beta")]);
        assert!(html.contains("SuperCI's Apps register runners and follow your jobs. They cannot read your code.") && html.contains(r#"id="gh-42"><div class="sec-head"><h2>What it may do on acme</h2>"#) && html.contains(r#"id="gh-43"><div class="sec-head"><h2>What it may do on beta</h2>"#), "{html}");
        // One that may read what is in a repository, or of which GitHub said nothing: no such word.
        for has in [with(needed(), "contents", "read"), with(needed(), "single_file", "read"), Value::Null] { let html = two(has).0; assert!(!html.contains("cannot read your code"), "{html}") }
    }

    /// GitHub not saying what an App may do, and a control plane from before each App was listed.
    #[test]
    fn what_github_did_not_say_is_not_guessed_at() {
        let (html, said, notice) = all(status(Value::Null, Value::Null, json!([])));
        assert_eq!((said, notice.as_str()), (vec![fine("App superci-acme")], ""));
        assert!(html.contains("GitHub did not say. Look again in a minute.") && !html.contains("cannot read"), "{html}");
        // (What the account accepted is known, what the App asks for is not: held against what jobs need.)
        assert_eq!(all(status(Value::Null, without(needed(), "actions"), json!([]))).1, [loud("acme has 1 permission to accept", "To accept")]);
        // Before several: the one App, its permissions apart, wherever it is installed.
        let before = |asks: Value| all(json!({ "app": { "id": 1, "slug": "superci-acme", "owner": "acme", "org": true }, "installations": [{ "id": 42, "account": "acme", "permissions": without(needed(), "actions") }], "permissions": { "github_app": asks } }));
        assert_eq!(before(needed()).1, [loud("acme has 1 permission to accept", "To accept")]);
        assert_eq!(before(without(needed(), "actions")).1, [loud("acme: 1 permission to add in its App", "To add")]);
    }
}
