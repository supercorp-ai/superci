//! The people of a CI on its dashboard: who is in and what each may do, who comes in by themselves, their keys and their
//! computers. All of it is kept by its control plane (see `superci_core::people`). One with no people yet (a CI looked
//! after from somebody's computer) has its keys alone, as before there were any.
use super::*;
use superci_core::people::{Access, Level, Person, Role};

/// What the control plane says of its people. None: it is from before it kept any.
pub(crate) struct People { pub list: Vec<Person>, pub access: Access }

impl People {
    /// Where people come in from by themselves: what is said of it, and where someone here came from (not whom an Admin
    /// keeps out).
    pub(crate) fn places(&self) -> std::collections::BTreeSet<String> { self.access.from.keys().cloned().chain(self.list.iter().filter(|p| p.role.is_some()).filter_map(|p| p.from.clone())).collect() }
}

pub(crate) fn of(plane: &Plane, key: &str) -> Option<People> {
    let v = cloudflare::plane_get(plane.url(), key, "/people").ok()?;
    Some(People { list: serde_json::from_value(v["people"].clone()).ok()?, access: serde_json::from_value(v["access"].clone()).unwrap_or_default() })
}

/// Where someone comes in from, as people call it: `acme on GitHub`.
pub(crate) fn from_words(from: &str) -> String {
    let (kind, at) = from.split_once(':').unwrap_or((from, ""));
    match (kind, at.split_once('/')) {
        ("github", None) => format!("{at} on GitHub"),
        ("gitlab", Some(("gitlab.com", group))) => format!("{group} on GitLab"),
        // (A Gitea may be at a path of its host: the organization is the last of it.)
        ("gitea", Some(_)) => at.rsplit_once('/').map(|(place, org)| format!("{org} on {place}")).unwrap_or_default(),
        ("github" | "gitlab", Some((host, of))) => format!("{of} on {host}"),
        ("tailscale", _) => format!("@{at} on Tailscale"),
        _ => from.to_string(),
    }
}

/// Where someone signs in, by what their id begins with.
fn signs_in_with(id: &str) -> &'static str { match id.split(':').next() { Some("gh") => "GitHub", Some("gl") => "GitLab", Some("gt") => "Gitea", _ => "Tailscale" } }

/// A name as it may stand in what a button asks before it does something (within a script's quotes, within an
/// attribute's): its letters, digits and a few marks.
fn in_question(name: &str) -> String { name.chars().filter(|c| c.is_alphanumeric() || " .-_@".contains(*c)).collect() }

/// Someone's picture, or their name's first letter.
pub(crate) fn face(name: &str, picture: &str, size: u32) -> String {
    if safe_picture(picture) || (picture.starts_with('/') && picture.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._:@+-".contains(&b))) { return format!(r#"<img class="face" src="{picture}" width="{size}" height="{size}" alt="">"#) }
    format!(r#"<span class="face" style="width:{size}px;height:{size}px;font-size:{}px" aria-hidden="true">{}</span>"#, size * 42 / 100, esc(&name.trim().chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "?".into())))
}

/// The three roles, and none, to choose from. `none`: what having none is called here.
fn roles(name: &str, label: &str, now: Option<Role>, none: Option<&str>, saves: bool) -> String {
    let option = |word: &str, says: &str, on: bool| format!(r#"<option value="{word}"{}>{says}</option>"#, if on { " selected" } else { "" });
    let all: String = Role::ALL.into_iter().rev().map(|r| option(r.word(), r.name(), now == Some(r))).chain(none.map(|n| option("", n, now.is_none()))).collect();
    format!(r#"<select name="{name}" aria-label="{label}"{}>{all}</select>"#, if saves { r#" onchange="this.form.requestSubmit()""# } else { "" })
}

/// What each role may do, in a line.
const DOES: &str = "Viewers look. Operators also cancel, clear and start runs. Admins change everything.";

const CLOSE: &str = r#"<button type="button" class="icon-btn" aria-label="Close" onclick="this.closest('dialog').close()"><svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6 6 18"/></svg></button>"#;
pub(crate) fn dialog(id: &str, title: &str, says: &str, body: &str) -> String {
    format!(r#"<dialog class="dlg" id="{id}" onclick="if(event.target===this)this.close()"><div class="dlg-body"><div class="dlg-head bare"><span><strong>{title}</strong><small>{says}</small></span>{CLOSE}</div>{body}</div></dialog>"#)
}
pub(crate) fn opens(id: &str, says: &str, kind: &str) -> String { format!(r#"<button type="button" class="button {kind} sm" onclick="document.getElementById('{id}').showModal()">{says}</button>"#) }
/// A command to copy.
pub(crate) fn command(text: &str) -> String { to_copy("msg-cmd", text) }
/// Something to copy that is no command: a key, an address.
pub(crate) fn as_it_is(text: &str) -> String { to_copy("msg-cmd as-it-is", text) }
fn to_copy(kind: &str, text: &str) -> String {
    format!(r#"<div class="{kind}"><span>{t}</span><button type="button" class="button secondary sm" data-copy="{t}" onclick="var b=this;navigator.clipboard.writeText(b.dataset.copy).then(function(){{b.textContent='Copied'}},function(){{}})">Copy</button></div>"#, t = esc(text))
}
pub(crate) fn row(front: &str, name: &str, says: &str, end: &str) -> String { format!(r#"<div class="set-row who">{front}<span><strong>{name}</strong><small>{says}</small></span><span class="pick-end">{end}</span></div>"#) }

impl Dashboard {
    /// Settings' Access: the CI's people, and the keys and computers that reach it.
    pub(super) fn access_cards(&self, v: &PlaneView) -> String {
        let keys = cloudflare::plane_get(v.plane.url(), &self.status_key, "/keys").ok();
        let (me, with) = (asking::who(), signs_in::words_of(v));
        let cards = match of(&v.plane, &self.status_key).filter(|p| me.is_some() || !p.list.is_empty() || !with.is_empty()) {
            Some(p) => format!("{}{}{}{}{}", people_card(&p, me.as_ref(), with), place::here().ways(), keys_card(keys.as_ref(), me.as_ref()), computers_card(keys.as_ref(), &p.access, me.as_ref(), &self.status_secret, self.person_at(v.plane.url()).map(|p| joined::key_id(&p.key)).as_deref(), v.plane.url()), place::here().signed_in()),
            None => self.keys_card(keys.as_ref()),
        };
        format!("{cards}{}{}", self.sign_ins_card(v), share_view::card(keys.as_ref()))
    }

    /// What Access changes: each asked of the control plane, as whoever asks, in its own words when it does not.
    pub(super) fn change_people(&mut self, path: &str, field: &dyn Fn(&str) -> String) -> Result<Response> {
        let plane = self.plane()?;
        let back = || Ok(Response::redirect("/?p=settings&tab=access"));
        let send = |method: &str, path: &str, body: serde_json::Value| cloudflare::plane_send(method, plane.url(), &self.status_key, path, &body);
        let answered = |(status, v): (u16, serde_json::Value)| -> std::result::Result<serde_json::Value, Response> {
            if status == 200 { return Ok(v) }
            // (Refused, nothing of it was done. Broken off, some of it may have been: asked again, it is finished.)
            let refused = (400..500).contains(&status);
            let why = v["error"].as_str().map(str::to_string).unwrap_or_else(|| if refused { "This control plane keeps no people yet: update it first.".into() } else { format!("The control plane answered {status}. Look at how it is now, and try again.") });
            Err(if refused { message(status, "Nothing has changed", &esc(&why)) } else { message(502, "That did not go through", &esc(&why)) })
        };
        let role = |k: &str| match field(k).as_str() { "" => serde_json::Value::Null, r => r.into() };
        let id = field("id");
        let said = match path {
            "/people/add" => {
                let seen = status_soon(plane.url(), &self.status_key).unwrap_or_default();
                let who = match signs_in::person(&seen, &field("with"), field("login").trim()).unwrap_or_else(|| place::here().person(&field("with"), field("login").trim())) { Ok(p) => p, Err(e) => return Ok(message(400, "Not added", &esc(&e))) };
                send("POST", "/people", serde_json::json!({ "id": who.id, "name": who.name, "login": who.login, "picture": who.picture, "role": role("role") }))
            }
            "/people/role" => send("POST", "/people", serde_json::json!({ "id": id, "role": role("role") })),
            "/people/remove" if superci_core::people::valid_id(&id) => send("DELETE", &format!("/people/{id}"), serde_json::Value::Null),
            "/people/access" => send("POST", "/people/access", serde_json::json!({ "from": { (field("from")): { "owner": role(if field("owner_too") == "1" { "member" } else { "owner" }), "member": role("member") } } })),
            "/people/key" => match answered(send("POST", "/keys", serde_json::json!({ "kind": field("kind"), "name": field("name"), "days": field("days").parse::<u64>().ok() }))) {
                Ok(made) => return Ok(Dashboard::framed("Your new key", "settings", &made_page(&made, plane.url()))),
                Err(r) => return Ok(r),
            },
            "/people/key/end" if id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()) => send("DELETE", &format!("/keys/{id}"), serde_json::Value::Null),
            "/people/computer" => match answered(send("POST", "/join/approve", serde_json::json!({ "code": field("code"), "days": field("days").parse::<u64>().ok(), "person": field("person") }))) {
                Ok(v) => return Ok(Dashboard::framed("Approved", "settings", &format!(r#"<section class="card">{}</section>"#, empty_state(&icon("check"), &format!("{} works as {} now", v["name"].as_str().unwrap_or("It"), if asking::who().is_some() { "you" } else { "them" }), "Go back to its terminal: it goes on by itself.", r#"<a class="button secondary sm" href="/?p=settings&tab=access">Your computers</a>"#)))),
                Err(r) => return Ok(r),
            },
            _ => return Ok(message(404, "Not here", "Open the dashboard again.")),
        };
        match answered(said) { Ok(_) => back(), Err(r) => Ok(r) }
    }

    /// The page a computer's code is approved on: what that computer calls itself, and whose it would be.
    pub(super) fn join_page(&self, code: &str) -> String {
        let asks = |says: &str| format!(r#"<section class="card"><div class="empty-state"><span class="tile">{}</span><h3>Add your computer</h3><p>{says}</p><form method="get" action="/join" class="limit-do join-code"><input type="text" name="code" placeholder="BCDF-GHJK" aria-label="The code it shows" required autocomplete="off" spellcheck="false" autocapitalize="characters" autofocus><button class="button primary">Continue</button></form></div></section>"#, superci_core::icons::icon("TerminalWindow", false));
        if code.is_empty() { return asks("Run <code>superci join</code> with this dashboard's address there, and type the code it shows.") }
        let Ok(plane) = self.plane() else { return asks("This CI has no control plane yet.") };
        let (status, v) = cloudflare::plane_send("POST", plane.url(), &self.status_key, "/join/approve", &serde_json::json!({ "code": code, "look": true }));
        if status != 200 { return asks(&esc(&format!("{}. Look at the code it shows now.", v["error"].as_str().unwrap_or("No computer is waiting with this code").trim_end_matches('.')))) }
        let (name, code) = (v["name"].as_str().unwrap_or_default(), v["code"].as_str().unwrap_or(code));
        let shows = |whose: &str| format!("Approve it only if {whose} just ran <code>superci join</code> there and it shows <strong>{}</strong>.", esc(code));
        // (With nobody signed in, at a computer that looks after the CI: whose it is is said here.)
        let (title, says, who) = match asking::who() {
            Some(p) => {
                let may = format!("{}{}", p.role.one(), if p.role == Role::Admin { ": it can change everything" } else { "" });
                (format!("Is {} yours?", esc(name)), format!("It works as {}, {may}. {}", esc(&p.name), shows("you")), String::new())
            }
            None => {
                let people: String = of(&plane, &self.status_key).map(|p| p.list).unwrap_or_default().iter().filter(|p| p.role.is_some()).map(|p| format!(r#"<option value="{}">{}</option>"#, esc(&p.id), esc(&if p.login.is_empty() || p.login == p.name { p.name.clone() } else { format!("{} ({})", p.name, p.login) }))).collect();
                (format!("Whose is {}?", esc(name)), format!("It works as them, with their role. {}", shows("they")), format!(r#"<select name="person" aria-label="Whose computer it is" required><option value="">Choose…</option>{people}</select>"#))
            }
        };
        format!(r#"<section class="card"><div class="empty-state"><span class="tile">{}</span><h3>{title}</h3><p>{says}</p><form method="post" action="/people/computer" class="actions"><input type="hidden" name="code" value="{}">{who}<button class="button primary">Approve</button><a class="button secondary" href="/?p=settings&tab=access">Not now</a></form></div></section>"#,
            superci_core::icons::icon("TerminalWindow", false), esc(code))
    }
}

/// Who is in, each with their role; who comes in by themselves; and adding someone.
/// `with`: what they sign in to the control plane itself with.
fn people_card(p: &People, me: Option<&asking::Person>, with: Vec<&'static str>) -> String {
    let admin = asking::may(Role::Admin);
    let rows: String = p.list.iter().filter(|w| admin || w.role.is_some()).map(|w| {
        let mine = me.is_some_and(|m| m.id == w.id);
        let from = w.from.as_deref().map(from_words).unwrap_or_else(|| format!("Added here, signs in with {}", signs_in_with(&w.id)));
        let here = match w.last_ms { 0 => "has not signed in yet".to_string(), at => format!("here {}", ago_words(now_ms().saturating_sub(at))) };
        let says = [w.login.clone(), from, here].into_iter().filter(|s| !s.is_empty() && *s != w.name).collect::<Vec<_>>().join(" · ");
        let end = if !admin { format!(r#"<span class="lim">{}</span>"#, w.role.map_or("No access", Role::name)) } else {
            // (Who comes in by themselves would come in again: they are kept out by having no role.)
            let remove = if w.from.is_none() || w.role.is_none() { format!(r#"<form method="post" action="/people/remove" onsubmit="return confirm('Remove {}? Their keys and computers end now.')"><input type="hidden" name="id" value="{}"><button class="button secondary sm">Remove</button></form>"#, in_question(&w.name), esc(&w.id)) } else { String::new() };
            format!(r#"<form method="post" action="/people/role"><input type="hidden" name="id" value="{}">{}</form>{remove}"#, esc(&w.id), roles("role", &format!("Role of {}", esc(&w.name)), w.role, Some("No access"), true))
        };
        row(&face(&w.name, &place::here().picture(&w.id).unwrap_or_default(), 32), &format!("{}{}", esc(&w.name), if mine { " <span>(you)</span>" } else { "" }), &esc(&says), &end)
    }).collect();
    // Who comes in by themselves: from each place people sign in from.
    let froms = p.places();
    let level = |r: Option<Role>| r.map_or("nobody by themselves".to_string(), |r| format!("{}s", r.name()));
    let comes: String = froms.iter().map(|f| {
        let l: Level = p.access.level(f);
        // (Nobody owns a domain's worth of people: all of them are one kind.)
        let alone = f.starts_with("tailscale:");
        let says = if alone { "Everyone signed in there who can reach this dashboard".to_string() } else { "Until an Admin says otherwise for someone".to_string() };
        let end = if !admin { format!(r#"<span class="lim">{}</span>"#, if alone { level(l.member) } else { format!("Owners: {}, members: {}", level(l.owner), level(l.member)) }) } else {
            let none = Some("Not by themselves");
            let which = if alone { format!(r#"<input type="hidden" name="owner_too" value="1">{}"#, roles("member", "What everyone is", l.member, none, true)) }
                else { format!(r#"<label class="pair-of">Owners {}</label><label class="pair-of">Members {}</label>"#, roles("owner", "What its owners are", l.owner, none, true), roles("member", "What its members are", l.member, none, true)) };
            format!(r#"<form method="post" action="/people/access" class="pairs"><input type="hidden" name="from" value="{}">{which}</form>"#, esc(f))
        };
        row(&crate::logos::bare(f.split(':').next().unwrap_or_default(), 18), &esc(&from_words(f)), &says, &end)
    }).collect();
    let comes = if comes.is_empty() { String::new() } else { format!(r#"<div class="list-head set-head sub"><h2>Who comes in by themselves</h2></div><div class="set-rows">{comes}</div>"#) };
    // (Added before they first signed in, with what they sign in with here.)
    let with = if with.is_empty() { place::here().signs_in() } else { with };
    let with: Vec<&str> = if with.is_empty() { [("github", "github:"), ("gitlab", "gitlab:"), ("gitea", "gitea:"), ("tailscale", "tailscale:")].into_iter().filter(|(_, at)| froms.iter().any(|f| f.starts_with(at))).map(|(w, _)| w).collect() } else { with };
    let name = crate::people::with_name;
    let which = if with.len() == 1 { format!(r#"<input type="hidden" name="with" value="{}">"#, with[0]) } else { format!(r#"<label>Signs in with<select name="with">{}</select></label>"#, with.iter().map(|w| format!(r#"<option value="{w}">{}</option>"#, name(w))).collect::<String>()) };
    let hint = if with == ["tailscale"] { "ann@acme.dev" } else { "ann" };
    let (add, add_dialog) = if !admin || with.is_empty() { (String::new(), String::new()) } else {
        (opens("add-person", "Add someone", "primary"), dialog("add-person", "Add someone", "Before they first sign in, or with another role than they would have.",
            &format!(r#"<form method="post" action="/people/add" class="secret-form">{which}<label>{}<input type="text" name="login" required autocomplete="off" spellcheck="false" autocapitalize="none" maxlength="100" placeholder="{hint}"></label><label>Role{}</label><small class="note">{DOES}</small><div class="limit-do"><button class="button primary">Add</button></div></form>"#,
                if with.len() == 1 { format!("Their name on {}", name(with[0])) } else { "Their name there".into() }, roles("role", "Role", Some(Role::Viewer), None, false))))
    };
    format!(r#"<div class="list-head set-head"><h2>People</h2><span class="list-tools">{add}</span></div><div class="set-rows">{}</div>{comes}{add_dialog}"#, if rows.is_empty() { row("", "Nobody yet", DOES, "") } else { rows })
}

fn left(until: Option<u64>) -> String { until.map(|u| match u.saturating_sub(now_ms()) / 86_400_000 { 0 => "ends today".to_string(), 1 => "1 more day".into(), d => format!("{d} more days") }).unwrap_or_default() }
fn used(at: Option<u64>) -> String { at.map_or("not used yet".to_string(), |at| format!("last used {}", ago_words(now_ms().saturating_sub(at)))) }
fn ends(id: &str, asks: &str) -> String { format!(r#"<form method="post" action="/people/key/end" onsubmit="return confirm('{asks}')"><input type="hidden" name="id" value="{}"><button class="button secondary sm" data-busy="Removing…">Remove</button></form>"#, esc(id)) }
fn listed<'a>(keys: Option<&'a serde_json::Value>, of: &str) -> &'a [serde_json::Value] { keys.and_then(|k| k[of].as_array()).map(Vec::as_slice).unwrap_or(&[]) }

/// The keys made for coding agents and scripts: people's own, each ended by them or by an Admin, and those from before there
/// were people, which are nobody's.
fn keys_card(keys: Option<&serde_json::Value>, me: Option<&asking::Person>) -> String {
    let admin = asking::may(Role::Admin);
    let ph = superci_core::icons::icon("Key", false);
    let mut rows = String::new();
    for k in listed(keys, "people").iter().filter(|k| k["kind"] == "read" || k["kind"] == "run") {
        let (name, whose) = (k["name"].as_str().unwrap_or_default(), k["person_name"].as_str().unwrap_or("Someone"));
        let says = [if k["kind"] == "run" { "Reads and starts runs" } else { "Reads" }.to_string(), whose.to_string(), left(k["until_ms"].as_u64()), used(k["last_ms"].as_u64())].join(" · ");
        rows.push_str(&row(&ph, &esc(name), &esc(&says), &ends(k["id"].as_str().unwrap_or_default(), &format!("Remove {}? Whatever uses it stops working now.", in_question(name)))));
    }
    for r in listed(keys, "read") {
        let name = r["name"].as_str().unwrap_or_default();
        rows.push_str(&row(&ph, &esc(&name.to_lowercase()), &esc(&[if r["runs"] == true { "Reads and starts runs" } else { "Reads" }.to_string(), "nobody's: made from a computer signed in to its cloud".into(), left(r["until_ms"].as_u64())].join(" · ")),
            &format!(r#"<form method="post" action="/keys/remove" onsubmit="return confirm('Remove the key {}? Whatever uses it is refused from then on.')"><input type="hidden" name="read" value="{}"><button class="button secondary sm" data-busy="Removing…">Remove</button></form>"#, in_question(name), esc(name))));
    }
    if rows.is_empty() { rows = row(&ph, "No keys yet", "For a coding agent or a script: it reads, or also starts runs, as you.", "") }
    // (Made by someone: their own. At a computer that looks after the CI, `superci keys create` makes one.)
    let Some(me) = me else { return format!(r#"<div class="list-head set-head sub"><h2>Keys</h2></div><div class="set-rows">{rows}</div>"#) };
    let kinds = if me.role >= Role::Operator { r#"<option value="read">Reads</option><option value="run">Reads and starts runs</option>"# } else { r#"<option value="read">Reads</option>"# };
    let new = dialog("new-key", "New key", if admin { "It can do what you may, and only this. It ends with you." } else { "It ends with you." },
        &format!(r#"<form method="post" action="/people/key" class="secret-form"><label>What it is for<input type="text" name="name" required maxlength="40" autocomplete="off" spellcheck="false" placeholder="deploy-bot"></label><label>What it does<select name="kind">{kinds}</select></label><label>How long it lasts<select name="days"><option value="7">A week</option><option value="30" selected>30 days</option><option value="90">90 days</option><option value="365">A year</option></select></label><div class="limit-do"><button class="button primary">Make the key</button></div></form>"#));
    format!(r#"<div class="list-head set-head sub"><h2>Keys</h2><span class="list-tools">{}</span></div><div class="set-rows">{rows}</div>{new}"#, opens("new-key", "New key", "secondary"))
}

/// The computers that reach this CI: people's own, those signed in to the cloud it runs in, and, by itself, the server its
/// people sign in at.
fn computers_card(keys: Option<&serde_json::Value>, access: &Access, me: Option<&asking::Person>, mine: &str, its: Option<&str>, plane: &str) -> String {
    let (laptop, server) = (superci_core::icons::icon("TerminalWindow", false), superci_core::icons::icon("HardDrives", false));
    let (mut rows, mut servers) = (String::new(), String::new());
    // (Looked at on the server itself: its own row is this one, and is not taken away from here.)
    let own = if place::here().workspaces() { "" } else { access.at.as_deref().and_then(|a| a.split_once("://")).map(|(_, host)| host).unwrap_or_default() };
    for k in listed(keys, "people").iter().filter(|k| k["kind"] == "device" || k["kind"] == "server") {
        let (name, id, last) = (k["name"].as_str().unwrap_or_default(), k["id"].as_str().unwrap_or_default(), used(k["last_ms"].as_u64()));
        if k["kind"] == "device" {
            let whose = k["person_name"].as_str().unwrap_or("Someone");
            rows.push_str(&row(&laptop, &esc(whose), &esc(&[name.to_string(), left(k["until_ms"].as_u64()), last].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")), &if its == Some(id) { pill("good", place::here().words().here) } else { ends(id, &format!("Remove {}? {} is signed out of superci there now.", in_question(name), in_question(whose))) }));
        } else {
            let end = if !own.is_empty() && name == own { pill("good", "Running") } else { ends(id, &format!("Remove {}? Nobody can sign in there until it is started again.", in_question(name))) };
            servers.push_str(&row(&server, &esc(name), &esc(&format!("Your team signs in here · {last}")), &end));
        }
    }
    for c in listed(keys, "devices") {
        let name = c["name"].as_str().unwrap_or_default();
        // (The server's own, where it has a row already.)
        if name == mine && !own.is_empty() && !servers.is_empty() { continue }
        let who = c["device"].as_str().filter(|n| !n.is_empty()).unwrap_or("A computer");
        let end = if name == mine { pill("good", place::here().words().here) } else { format!(r#"<form method="post" action="/keys/remove" onsubmit="return confirm('Remove this device key? Its dashboard stops reaching this CI until it opens again with its sign-in.')"><input type="hidden" name="name" value="{}"><button class="button secondary sm" data-busy="Removing…">Remove</button></form>"#, esc(name)) };
        rows.push_str(&row(&laptop, &esc(who), &esc(&format!("Signed in to the CI's cloud · {}", used(c["last_ms"].as_u64()))), &end));
    }
    let at = access.at.clone().unwrap_or_else(|| if me.is_some() { String::new() } else { plane.to_string() });
    let (add, how) = if at.is_empty() { (String::new(), String::new()) } else if me.is_none() {
        (opens("add-computer", "Add a computer", "secondary"), dialog("add-computer", "Add a teammate's computer", "Its superci then works as them, with no provider sign-ins of its own.", &format!(r#"<p class="note">They run this there. It shows a code: approve it here.</p>{}<div class="limit-do"><a class="button primary" href="/join">I have the code</a></div>"#, command(&format!("npx @superci/cli join {at}")))))
    } else {
        (opens("add-computer", "Add a computer", "secondary"), dialog("add-computer", "Add your computer", "Its superci then works as you, with no provider sign-ins of its own.", &format!(r#"<p class="note">Run this there. It shows a code, and opens the page to approve it.</p>{}"#, command(&format!("npx @superci/cli join {at}")))))
    };
    if rows.is_empty() { rows = row(&laptop, "None yet", "With a computer of yours added, superci works there as you.", "") }
    let servers = if servers.is_empty() { servers } else { format!(r#"<div class="list-head set-head sub"><h2>{}</h2></div><div class="set-rows">{servers}</div>"#, if own.is_empty() { "The team's server" } else { "This server" }) };
    format!(r#"<div class="list-head set-head sub"><h2>People's computers</h2><span class="list-tools">{add}</span></div><div class="set-rows">{rows}</div>{how}{servers}"#)
}

/// A key just made, shown this once, with how it is used.
fn made_page(made: &serde_json::Value, plane: &str) -> String {
    let key = made["key"].as_str().unwrap_or_default();
    format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=settings&tab=access">{}Access</a></div><div class="bar"><h1 class="page-title">Your new key</h1></div><section class="card"><p class="note">Copy it now: it is not shown again. It {} until {}.</p>{}<p class="note">Where it is used, give both:</p>{}<div class="actions"><a class="button primary" href="/?p=settings&tab=access">Done</a></div></section>"#,
        superci_core::icons::icon("ArrowLeft", false), if made["kind"] == "run" { "reads and starts runs" } else { "reads" }, esc(&day_of(made["until_ms"].as_u64().unwrap_or_default() / 1000)), as_it_is(key), command(&format!("SUPERCI_PLANE={plane} SUPERCI_KEY={key} superci jobs list")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, name: &str, login: &str, role: Option<&str>, from: Option<&str>) -> Person {
        serde_json::from_value(serde_json::json!({ "id": id, "name": name, "login": login, "picture": "", "role": role, "from": from, "owner": false, "by_hand": true, "added_ms": 1, "last_ms": 0 })).unwrap()
    }
    fn as_a<T>(role: Role, what: impl FnOnce(Option<&asking::Person>) -> T) -> T { asking::by(Some(asking::Person { id: "gh:1".into(), name: "Ann".into(), picture: String::new(), role }), || what(asking::who().as_ref())) }

    #[test]
    fn where_people_come_from_and_what_they_sign_in_with_is_said_as_people_say_it() {
        for (from, says) in [("github:acme", "acme on GitHub"), ("github:github.acme.dev/acme", "acme on github.acme.dev"), ("gitlab:gitlab.com/acme/platform", "acme/platform on GitLab"), ("gitlab:gitlab.acme.dev/acme", "acme on gitlab.acme.dev"),
            ("tailscale:acme.dev", "@acme.dev on Tailscale"), ("elsewhere:acme", "elsewhere:acme"), ("elsewhere", "elsewhere")] { assert_eq!(from_words(from), says) }
        assert_eq!(["gh:1", "gl:gitlab.com:2", "ts:ann@acme.dev"].map(signs_in_with), ["GitHub", "GitLab", "Tailscale"]);
        // What stands within a question's quotes ends none of them.
        assert_eq!(in_question("Ann O'Neil-Žemaitė\"); alert(1) //"), "Ann ONeil-Žemaitė alert1 ");
    }

    #[test]
    fn a_picture_is_one_of_this_dashboards_own_or_a_letter() {
        for picture in ["/picture/gh:11", "data:image/png;base64,aGk="] { assert!(face("Ann", picture, 24).contains(&format!(r#"src="{picture}""#)), "{picture}") }
        for picture in ["", "https://elsewhere.dev/a.png", "/a\" onerror=\"b", "data:text/html,x"] { assert!(face("ann", picture, 24).ends_with(">A</span>"), "{picture}") }
        assert!(face(" ", "", 24).ends_with(">?</span>"));
    }

    /// Everybody reads who is in; an Admin also who is kept out, and changes it.
    #[test]
    fn who_is_in_is_read_by_everybody_and_changed_by_an_admin() {
        let access: Access = serde_json::from_value(serde_json::json!({ "at": null, "from": { "github:acme": { "owner": "admin", "member": null }, "tailscale:acme.dev": { "owner": "viewer", "member": "viewer" } } })).unwrap();
        let p = People { list: vec![person("gh:1", "Ann", "Ann", Some("admin"), Some("github:acme")), person("gh:2", "Ben", "", None, Some("github:acme")), person("ts:cyd@acme.dev", "Cyd", "cyd@acme.dev", Some("viewer"), None)], access };
        let viewer = plain(&as_a(Role::Viewer, |me| people_card(&p, me, vec![])));
        for says in ["Ann (you)", "Owners: Admins, members: nobody by themselves", "Viewers", "cyd@acme.dev · Added here, signs in with Tailscale"] { assert!(viewer.contains(says), "{says}: {viewer}") }
        assert!(!viewer.contains("Ben") && !viewer.contains("Add someone"), "{viewer}");
        let admin = as_a(Role::Admin, |me| people_card(&p, me, vec![]));
        assert!(plain(&admin).contains("Ben") && admin.matches(r#"action="/people/remove""#).count() == 2 && admin.contains(r#"name="owner_too" value="1""#) && admin.contains(r#"<select name="with">"#), "{admin}");
        // (With one way to sign in, that is the one somebody is added with.)
        let alone = People { list: vec![], access: serde_json::from_value(serde_json::json!({ "at": null, "from": { "tailscale:acme.dev": { "owner": null, "member": null } } })).unwrap() };
        let one = as_a(Role::Admin, |me| people_card(&alone, me, vec![]));
        assert!(one.contains(r#"name="with" value="tailscale""#) && one.contains(r#"placeholder="ann@acme.dev""#) && one.contains("Their name on Tailscale") && one.contains("Nobody yet"), "{one}");
        let nobody = as_a(Role::Admin, |me| people_card(&People { list: vec![], access: Default::default() }, me, vec![]));
        assert!(nobody.contains("Nobody yet") && !nobody.contains("add-person"), "{nobody}");
    }

    #[test]
    fn keys_and_computers_say_whose_they_are_and_for_how_long() {
        let day = 86_400_000;
        let now = now_ms();
        assert_eq!([Some(now + day / 2), Some(now + day + day / 2), Some(now + 5 * day + day / 2), None].map(left), ["ends today", "1 more day", "5 more days", ""]);
        let keys = serde_json::json!({ "people": [{ "id": "0123456789abcdef", "kind": "run", "name": "bot", "person_name": "Ann", "until_ms": now + 5 * day }, { "id": "1123456789abcdef", "kind": "device", "name": "laptop" }, { "id": "2123456789abcdef", "kind": "server", "name": "ci.acme.dev" }],
            "read": [{ "name": "OLD", "runs": true }, { "name": "OLDER", "runs": false }], "devices": [{ "name": "A", "device": "Desk" }, { "name": "B", "device": "" }] });
        let said = plain(&keys_card(Some(&keys), None));
        assert!(said.contains("Reads and starts runs · Ann") && said.contains("Reads and starts runs · nobody's") && said.contains("Reads · nobody's") && !said.contains("New key"), "{said}");
        for (role, runs) in [(Role::Viewer, false), (Role::Operator, true), (Role::Admin, true)] {
            let card = as_a(role, |me| keys_card(None, me));
            assert!(card.contains("No keys yet") && card.contains(r#"<option value="run">"#) == runs && card.contains("It can do what you may, and only this.") == (role == Role::Admin), "{card}");
        }
        let at = |at: Option<&str>| Access { at: at.map(str::to_string), ..Default::default() };
        let mine = plain(&computers_card(Some(&keys), &at(None), None, "A", None, "https://plane.dev"));
        assert!(mine.contains("Desk") && mine.contains("A computer") && mine.contains("npx @superci/cli join https://plane.dev") && mine.contains("laptop · not used yet") && mine.contains("The team's serverci.acme.devYour team signs in here"), "{mine}");
        let (with, without) = as_a(Role::Viewer, |me| (computers_card(None, &at(Some("https://ci.acme.dev")), me, "", None, ""), computers_card(None, &at(None), me, "", None, "https://plane.dev")));
        assert!(with.contains("join https://ci.acme.dev") && with.contains("None yet") && !without.contains("Add a computer") && !without.contains("plane.dev"), "{without}");
        // On the server itself: its two keys are one row, which nobody takes away by mistake; another's, left from before, may be.
        struct Server;
        impl place::Place for Server { fn workspaces(&self) -> bool { false } }
        place::OF_THIS_TEST.with(|p| p.set(Some(&Server)));
        let keys = serde_json::json!({ "people": [{ "id": "2123456789abcdef", "kind": "server", "name": "ci.acme.dev" }, { "id": "3123456789abcdef", "kind": "server", "name": "old.acme.dev" }], "devices": [{ "name": "OWN", "device": "Server" }, { "name": "B", "device": "Desk" }] });
        let page = computers_card(Some(&keys), &at(Some("https://ci.acme.dev")), None, "OWN", None, "https://plane.dev");
        // (Without a key of its team's yet, its own is the row there is.)
        let alone = plain(&computers_card(Some(&serde_json::json!({ "people": [], "devices": [{ "name": "OWN", "device": "Server" }] })), &at(Some("https://ci.acme.dev")), None, "OWN", None, "https://plane.dev"));
        assert!(alone.contains("ServerSigned in to the CI's cloud"), "{alone}");
        place::OF_THIS_TEST.with(|p| p.set(None));
        let said = plain(&page);
        assert!(said.contains("Desk") && !said.contains("ServerSigned in") && said.contains("This serverci.acme.dev") && said.matches("Running").count() == 1, "{said}");
        assert!(page.contains("3123456789abcdef") && !page.contains("2123456789abcdef"), "{page}");
    }
}
