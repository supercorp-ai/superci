//! A team's server's own pages: signing in, setting it up, and what it adds to the dashboard's (whose sign-in this is, how
//! people sign in, what is still to be done).
use superci_core::io::Response;
use superci_core::page::esc;

use super::kept::{Group, Session, Setup};
use super::ways::Came;
use crate::asking;
use crate::dashboard::{ago_words, alone, given::whose};
use crate::dashboard::people_view::{self, dialog, face, row};
use crate::dashboard::{way, MARK};
use crate::people::with_name;

fn arrow() -> String { superci_core::icons::icon("ArrowRight", false) }
fn part(s: &str) -> String { url::form_urlencoded::byte_serialize(s.as_bytes()).collect() }

/// A page in the middle of the window, by itself: what it is about, and what to do.
fn middle(status: u16, title: &str, heading: &str, says: &str, body: &str) -> Response {
    alone(status, title, &format!(r#"<div class="spaces"><div>{MARK}<h1>{heading}</h1>{}{body}</div></div>"#, if says.is_empty() { String::new() } else { format!("<p>{says}</p>") }))
}

/// Something said to someone who is not signed in, with one way on.
pub fn said(status: u16, heading: &str, text: &str, on: Option<(&str, &str)>) -> Response {
    middle(status, heading, &esc(heading), text, &on.map(|(to, says)| format!(r#"<a class="button secondary" href="{}">{}</a>"#, esc(to), esc(says))).unwrap_or_default())
}

/// Somebody waits for what lets nobody in for a moment: the page asks again by itself, with the address it is at.
pub fn waits(why: &str) -> Response {
    middle(503, "One moment", "One moment", &format!("{} Leave this page open: it goes on by itself.", esc(why)), r#"<p class="faint"><span class="mini-spin"></span>Trying again</p>"#).with_header("refresh", "3").with_header("retry-after", "3")
}

/// What people sign in with, to choose from. `next`: where they go then. `tailscale`: whom Tailscale says asks.
pub fn picks(setup: &Setup, next: &str, tailscale: Option<&Came>) -> String {
    let next = if next == "/" { String::new() } else { format!("?next={}", part(next)) };
    let pick = |with: &str, says: &str| format!(r#"<a class="pick" href="/signin/{with}{next}">{}<span><strong>Continue with {}</strong><small>{}</small></span><span class="pick-end">{}</span></a>"#, crate::logos::logo(with, 36), with_name(with), esc(says), arrow());
    let mut out = String::new();
    if let Some(g) = &setup.github { out.push_str(&pick("github", &if g.owner_is_org { format!("Members of {}", g.owner) } else { format!("{}, and whoever was added", g.owner) })) }
    for g in Group::all(setup) { out.push_str(&pick(g.with(), &format!("Members of {}, and whoever was added", g.group()))) }
    if setup.tailscale {
        out.push_str(&match tailscale {
            Some(c) => format!(r#"<form method="post" action="/signin/tailscale{next}"><button class="pick">{}<span><strong>Continue as {}</strong><small>{} on Tailscale</small></span><span class="pick-end">{}</span></button></form>"#, crate::logos::logo("tailscale", 36), esc(&c.name), esc(&c.login), arrow()),
            None => format!(r#"<div class="pick soon">{}<span><strong>Tailscale</strong><small>Open this page on a device signed in to your tailnet</small></span><span></span></div>"#, crate::logos::logo("tailscale", 36)),
        });
    }
    format!(r#"<div class="picks">{out}</div>"#)
}

/// The page people sign in on. `says`: why they are here, where there is something to say.
pub fn sign_in(status: u16, called: &str, setup: &Setup, next: &str, tailscale: Option<&Came>, says: &str) -> Response {
    middle(status, &format!("Sign in to {called}"), &format!("Sign in to {}", esc(called)), &esc(says), &picks(setup, next, tailscale))
}

/// A step of set-up by itself in the window: how far it is, one question, and what answers it.
fn stage(at: usize, heading: &str, says: &str, body: &str) -> Response {
    alone(200, "Set up SuperCI", &format!(r#"<main class="solo set-up">{}<div><h1>{heading}</h1><p class="lede">{says}</p></div>{body}</main>"#, way(at)))
}
fn go(to: &str, says: &str) -> String { format!(r#"<div class="do"><a class="button primary" href="{to}">{says}</a></div>"#) }

/// What the CI is to be called, asked for. `name`: as it was said before.
fn asks_name(name: &str) -> String { format!(r#"<label>What is your CI called?<input type="text" name="name" value="{}" minlength="2" maxlength="24" pattern="[A-Za-z][A-Za-z0-9 \-]*[A-Za-z0-9]" title="2 to 24 letters, digits, spaces and dashes, starting with a letter" autocomplete="off" spellcheck="false" placeholder="Acme CI"></label>"#, esc(name)) }

/// Where the link the server printed leads: set-up begins with a press, so that whatever looks at links before people do
/// does not use it up.
pub fn opens(k: &str) -> Response {
    middle(200, "Set up SuperCI", "Set up SuperCI for your team", "People sign in here, each with a role of their own. It takes about 5 minutes: where your CI runs, how your team signs in, and you as its first Admin.",
        &format!(r#"<form method="post" action="/setup/open" class="secret-form"><input type="hidden" name="k" value="{}">{}<small class="note">Have a CI already? It keeps its own name.</small><div class="limit-do"><button class="button primary">Start</button></div></form>"#, esc(k), asks_name("")))
}

/// Before there is a CI: what it will be called, to be changed.
pub fn is_called(name: &str) -> String {
    format!(r#"<details class="solo-name"><summary>It will be called <strong>{}</strong><span>Change</span></summary><form method="post" action="/setup/name" class="secret-form">{}<div class="limit-do"><button class="button secondary">Save</button></div></form></details>"#, esc(name), asks_name(if name == "SuperCI" { "" } else { name }))
}

/// How far set-up is with the CI itself: there is none yet; its control plane is from before it kept people, or does not
/// answer; or it is there (what it is called, and where).
pub enum Ci { None, Old, Quiet(String), There { called: String, place: String } }

/// Set-up, as far as it is: the one step that is next.
pub fn set_up(ci: &Ci, setup: &Setup, at: &str, known: &Hosts, tailscale: Result<Option<Came>, String>) -> Response {
    let ways = setup.ways();
    // (The address people will sign in at; and a way out, for whoever began by mistake.)
    let foot = format!(r#"<div class="solo-foot"><span>{}</span><form method="post" action="/setup/end" onsubmit="return confirm('Stop setting up? What is done so far stays. Start the server again for another link.')"><button>Stop setting up</button></form></div>"#, esc(at));
    match ci {
        // Where it runs is asked on the dashboard's own page.
        Ci::None => Response::redirect("/"),
        Ci::Old => stage(1, "Update your control plane", "Its control plane is from before it kept people. Update it: running jobs go on.", &format!("{}{foot}", go("/?p=planes", "Update it"))),
        // (Just made, it takes a moment to answer: looked at again by itself.)
        Ci::Quiet(why) => stage(1, "Waiting for your control plane", &format!("Its control plane does not answer this server: {}", esc(why)), &format!(r#"<p class="waiting-for"><span class="mini-spin"></span>Asking again every few seconds.</p><div class="do"><a class="button secondary" href="/?p=planes">Look at it</a></div>{foot}"#)).with_header("refresh", "4"),
        Ci::There { called, place } => {
            let there = format!(r#"<p class="solo-ready">{}<span><strong>{}</strong> is running · {}</span></p>"#, crate::logos::icon("check"), esc(called), esc(place));
            if ways.is_empty() { return stage(2, "How does your team sign in?", "One is enough. More can be added later.", &format!("{there}{}{foot}", adds(setup, at, known, &tailscale))) }
            stage(3, "Sign in", "You become its first Admin.", &format!(r#"{}<div class="solo-kept">{}</div>{foot}"#, picks(setup, "/", tailscale.as_ref().ok().and_then(Option::as_ref)), kept(setup, May::All)))
        }
    }
}

/// What may be done with the ways there are: nothing, they are only said; each ended but the only one (nobody could come
/// in), and a group's new name said; or, while it is set up, also the only one ended, for another to take its place.
#[derive(Clone, Copy, PartialEq)]
enum May { Look, Change, All }

/// The ways there are, each with what may be done with it.
fn kept(setup: &Setup, may: May) -> String {
    let ways = setup.ways();
    let rows: String = ways.iter().map(|w| {
        let says = match *w {
            "github" => setup.github.as_ref().map(|g| format!("{} of {}, through the App {}", if g.owner_is_org { "Members" } else { "The account" }, match &g.host { Some(h) => format!("{} on {h}", g.owner), None => g.owner.clone() }, g.slug)).unwrap_or_default(),
            "gitlab" | "gitea" => Group::of(setup, w).map(|g| format!("Members of {} on {}", g.group(), g.place())).unwrap_or_default(),
            _ => "Whoever your tailnet lets reach this address, once an Admin added them or their domain".into(),
        };
        // (GitHub says an organization by its number: whatever it is called, it is still the same one.)
        let named = if Group::of(setup, w).is_some() && may == May::Change { people_view::opens(&format!("{w}-name"), "Renamed?", "secondary") } else { String::new() };
        let end = if may == May::Look || (may == May::Change && ways.len() < 2) { String::new() } else { format!(r#"<form method="post" action="/setup/remove" onsubmit="return confirm('Remove {}? Whoever came in with it is out now, with their keys and computers.')"><input type="hidden" name="with" value="{w}"><button class="button secondary sm">Remove</button></form>"#, with_name(w)) };
        row(&crate::logos::bare(w, 18), with_name(w), &esc(&says), &format!("{named}{end}"))
    }).collect();
    let name: String = Group::all(setup).iter().filter(|_| may == May::Change).map(|g| dialog(&format!("{}-name", g.with()), if g.with() == "gitea" { "What the organization is called now" } else { "What the group is called now" }, "Whoever came in from it stays, with their role and their keys.",
        &format!(r#"<form method="post" action="/setup/{}/group" class="secret-form"><label>{}<input type="text" name="group" value="{}" required maxlength="200" autocomplete="off" spellcheck="false" autocapitalize="none"></label><div class="limit-do"><button class="button primary">Save</button></div></form>"#, g.with(), if g.with() == "gitea" { "Your organization" } else { "Your group" }, esc(g.group())))).collect();
    if rows.is_empty() { rows } else { format!(r#"<div class="set-rows">{rows}</div>{name}"#) }
}

/// What the CI has of code hosts already, filled in where it is asked for: its organization on GitHub, and its Gitea's address.
#[derive(Default)]
pub struct Hosts { pub organization: String, pub gitea: String }

/// The ways there are not yet, each with what it takes. `tailscale`: whom it says asks, or why it cannot be used here.
fn adds(setup: &Setup, at: &str, known: &Hosts, tailscale: &Result<Option<Came>, String>) -> String {
    let opened = |with: &str, title: &str, says: &str, body: &str| format!(r#"<details class="pick-more" name="way"><summary class="pick">{}<span><strong>{title}</strong><small>{says}</small></span><span class="pick-end">{}</span></summary><div class="pick-body">{body}</div></details>"#, crate::logos::logo(with, 36), superci_core::icons::icon("CaretRight", false));
    let mut out = String::new();
    if setup.github.is_none() {
        out.push_str(&opened("github", "GitHub", "Your organization's members come in by themselves", &format!(r#"<form method="post" action="/setup/github" class="secret-form"><label>Your organization on GitHub<input type="text" name="org" value="{}" required maxlength="39" autocomplete="off" spellcheck="false" autocapitalize="none" placeholder="acme"></label><details><summary>It is on a GitHub of your own</summary><label>Its address<input type="text" name="host" autocomplete="off" spellcheck="false" autocapitalize="none" placeholder="github.acme.dev"></label></details><small class="note">GitHub asks you to confirm an App of your own, then to install it. It reads who is in the organization, and nothing else. An owner of the organization can make it.</small><div class="limit-do"><button class="button primary" data-busy="Opening GitHub…">Continue to GitHub</button></div></form>"#, esc(&known.organization))));
    }
    if setup.gitlab.is_none() {
        let back = format!("{at}{}", super::ways::GITLAB_DONE);
        out.push_str(&opened("gitlab", "GitLab", "Your group's members come in by themselves", &format!(r#"<ol class="note"><li>On GitLab, open your group's Settings › Applications (or your own Preferences › Applications).</li><li>Add one named SuperCI, with the scopes <code>openid</code> and <code>profile</code>, Confidential, and this redirect URI:</li></ol>{}<form method="post" action="/setup/gitlab" class="secret-form"><label>Your group<input type="text" name="group" required maxlength="200" autocomplete="off" spellcheck="false" autocapitalize="none" placeholder="acme"></label><label>Where it is<input type="text" name="host" value="gitlab.com" required autocomplete="off" spellcheck="false" autocapitalize="none"></label><label>Application ID<input type="text" name="client_id" required autocomplete="off" spellcheck="false" autocapitalize="none"></label><label>Secret<input type="password" name="client_secret" required autocomplete="off"></label><div class="limit-do"><button class="button primary">Save</button></div></form>"#, crate::dashboard::people_view::as_it_is(&back))));
    }
    if setup.gitea.is_none() {
        let back = format!("{at}{}", super::ways::GITEA_DONE);
        out.push_str(&opened("gitea", "Gitea", "Your organization's members come in by themselves", &format!(r#"<ol class="note"><li>On Gitea, open your organization's Settings › Applications (or your own).</li><li>Create an OAuth2 application named SuperCI, leave Confidential Client on, and give it this redirect URI:</li></ol>{}<form method="post" action="/setup/gitea" class="secret-form"><label>Where it is<input type="text" name="url" value="{}" required autocomplete="off" spellcheck="false" autocapitalize="none" placeholder="https://git.acme.dev"></label><label>Your organization<input type="text" name="group" required maxlength="100" autocomplete="off" spellcheck="false" autocapitalize="none" placeholder="acme"></label><label>Client ID<input type="text" name="client_id" required autocomplete="off" spellcheck="false" autocapitalize="none"></label><label>Client secret<input type="password" name="client_secret" required autocomplete="off"></label><small class="note">It says who somebody is and which organizations they are in, and nothing else.</small><div class="limit-do"><button class="button primary">Save</button></div></form>"#, crate::dashboard::people_view::as_it_is(&back), esc(&known.gitea))));
    }
    if !setup.tailscale {
        out.push_str(&match tailscale {
            Ok(Some(c)) => opened("tailscale", "Tailscale", "People are who their tailnet says", &format!(r#"<form method="post" action="/setup/tailscale" class="secret-form"><small class="note">It says you are {} ({}). An Admin adds each person, or everyone of a domain.</small><div class="limit-do"><button class="button primary">Use Tailscale</button></div></form>"#, esc(&c.name), esc(&c.login))),
            Ok(None) => opened("tailscale", "Tailscale", "People are who their tailnet says", r#"<p class="note">Open this page on a device signed in to your tailnet: it says who you are.</p>"#),
            Err(why) => opened("tailscale", "Tailscale", "People are who their tailnet says", &format!(r#"<p class="note">{}</p>"#, esc(why))),
        });
    }
    format!(r#"<div class="picks set-ways">{out}</div>"#)
}

/// How people sign in, for an Admin to change: its own page, in the dashboard's frame.
pub fn ways_page(setup: &Setup, at: &str, known: &Hosts, tailscale: Result<Option<Came>, String>) -> String {
    let more = adds(setup, at, known, &tailscale);
    format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=settings&tab=access">{}Access</a></div><div class="bar"><h1 class="page-title">How people sign in</h1></div><section class="card">{}{}</section>"#, superci_core::icons::icon("ArrowLeft", false), kept(setup, May::Change), if setup.ways().len() == crate::people::WITH.len() { String::new() } else { format!(r#"<div class="list-head set-head sub"><h2>Add another</h2></div>{more}"#) })
}

/// The same in Settings' Access, in short.
pub fn ways(setup: &Setup) -> String {
    if !asking::may(superci_core::people::Role::Admin) { return String::new() }
    format!(r#"<div class="list-head set-head sub"><h2>How people sign in</h2><span class="list-tools"><a class="button secondary sm" href="/setup">Add or remove</a></span></div>{}"#, kept(setup, May::Look))
}

/// Where whoever looks is signed in, each to be ended from here: a computer they no longer have is signed out of too.
/// `here`: what the one they look from is called.
pub fn signed_in(places: &[(String, Session)], here: &str, now: u64) -> String {
    let form = |id: &str, says: &str, asks: &str| format!(r#"<form method="post" action="/signin/elsewhere" onsubmit="return confirm('{asks}')"><input type="hidden" name="id" value="{id}"><button class="button secondary sm">{says}</button></form>"#);
    let rows: String = places.iter().map(|(id, s)| {
        let says = [crate::people::with_name(&s.with).to_string(), format!("signed in {}", ago_words(now.saturating_sub(s.made_ms))), format!("last used {}", ago_words(now.saturating_sub(s.seen_ms)))].join(" · ");
        let end = if id == here { r#"<span class="pill good"><i></i>This browser</span>"#.to_string() } else { form(id, "Sign out", &format!("Sign out there? {} has to sign in again.", s.on)) };
        row(&superci_core::icons::icon("AppWindow", false), &esc(&s.on), &esc(&says), &end)
    }).collect();
    let others = if places.iter().any(|(id, _)| id != here) { form("", "Sign out everywhere else", "Sign out everywhere but in this browser?") } else { String::new() };
    format!(r#"<div class="list-head set-head sub"><h2>Where you are signed in</h2><span class="list-tools">{others}</span></div><div class="set-rows">{rows}</div>"#)
}

/// Whose sign-in this is, at the sidebar's bottom.
pub fn foot() -> String {
    match asking::who() {
        Some(p) => whose(&p.name, p.role.name(), &face(&p.name, &p.picture, 24), &[("/?p=settings&tab=access", "Your keys and computers")], "/signin/end"),
        None => whose("Setting up", "Nobody has signed in yet", &face("S", "", 24), &[("/setup", "Set-up")], "/setup/end"),
    }
}

/// At the top of the control plane's own page, while it is what set-up waits for: what it is about, and the way back.
pub fn next_step(ci: &Ci) -> String {
    let says = match ci { Ci::Old => "Your team can sign in once the control plane is updated.", Ci::Quiet(_) => "Your team can sign in once the control plane answers.", _ => return String::new() };
    format!(r#"<div class="notice plain"><span>{says}</span><a class="button secondary sm" href="/setup">Back to set-up</a></div>"#)
}

/// A picture that could not be had: their name's first letter.
pub fn letter(name: &str) -> String {
    let first = name.trim().chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "?".into());
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="#737373"/><text x="12" y="16.3" text-anchor="middle" font-family="system-ui,sans-serif" font-size="12" font-weight="600" fill="#fff">{}</text></svg>"##, esc(&first))
}

/// A warning for the CI's Admins.
pub fn warns(text: &str, to: &str, go: &str) -> String { format!(r#"<div class="notice warn"><span>{}</span><a class="button secondary sm" href="{}"{}>{}</a></div>"#, esc(text), esc(to), if to.starts_with('/') { "" } else { r#" target="_blank" rel="noopener noreferrer""# }, esc(go)) }

#[cfg(test)]
mod tests {
    use super::*;
    fn at_acme() -> Hosts { Hosts { organization: "acme".into(), gitea: String::new() } }
    use super::super::kept::{GitHub, GitLab};

    /// What a person reads of it.
    fn words(html: &str) -> String {
        let mut out = String::new();
        let mut tag = false;
        for c in html.chars() { match c { '<' => (tag, _) = (true, out.push(' ')), '>' => tag = false, c if !tag => out.push(c), _ => {} } }
        out.replace("&#39;", "'").replace("&amp;", "&").split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn github(host: Option<&str>, owner_is_org: bool) -> GitHub { GitHub { host: host.map(str::to_string), owner: "acme".into(), owner_id: 9, owner_is_org, id: 7, slug: "superci-sign-in-acme".into(), client_id: "a".into(), client_secret: "b".into(), pem: String::new() } }
    fn setup(github: Option<GitHub>, gitlab: bool, tailscale: bool) -> Setup { Setup { github, gitlab: gitlab.then(|| GitLab { host: "gitlab.acme.dev".into(), group: "acme/platform".into(), client_id: "a".into(), client_secret: "b".into() }), tailscale, ..Setup::default() } }

    /// Each way there is says who comes in by it, where they are asked and where an Admin looks.
    #[test]
    fn each_way_to_sign_in_says_who_comes_in_by_it() {
        let all = setup(Some(github(None, true)), true, true);
        let r = sign_in(200, "Acme CI", &all, "/?p=runs", None, "");
        let said = words(&r.body_text());
        for says in ["Sign in to Acme CI", "Continue with GitHub", "Members of acme/platform, and whoever was added", "Open this page on a device signed in to your tailnet"] { assert!(said.contains(says), "{says}: {said}") }
        // (Only its members can: an organization's own App lets nobody else in.)
        assert!(said.contains("Members of acme") && !said.contains("Members of acme,"), "{said}");
        assert!(r.body_text().contains(r#"href="/signin/github?next=%2F%3Fp%3Druns""#) && !r.body_text().contains("<p></p>"));
        let own = picks(&setup(Some(github(None, false)), false, false), "/", None);
        assert!(words(&own).contains("acme, and whoever was added") && !own.contains("Members of") && own.contains(r#"href="/signin/github""#), "{own}");

        let said = words(&kept(&all, May::Change));
        for says in ["Members of acme, through the App superci-sign-in-acme", "Members of acme/platform on gitlab.acme.dev", "Whoever your tailnet lets reach this address, once an Admin added them or their domain"] { assert!(said.contains(says), "{says}: {said}") }
        assert!(words(&kept(&setup(Some(github(Some("github.acme.dev"), false)), false, false), May::Look)).contains("The account of acme on github.acme.dev, through the App superci-sign-in-acme"));
        // (The only one there is stays, but while it is set up; and with all four there is none to add.)
        let one = setup(None, true, false);
        assert_eq!([May::Look, May::Change, May::All].map(|may| kept(&one, may).contains("/setup/remove")), [false, false, true]);
        assert!(kept(&Setup::default(), May::All).is_empty());
        let four = Setup { gitea: Some(super::super::kept::Gitea { url: "https://git.acme.dev".into(), group: "acme".into(), client_id: "a".into(), client_secret: "b".into() }), ..all.clone() };
        assert!(!ways_page(&four, "https://ci.acme.dev", &Hosts::default(), Err("no".into())).contains("set-ways") && ways_page(&all, "https://ci.acme.dev", &Hosts::default(), Err("no".into())).contains("set-ways"));
        // (None is open before it is chosen.)
        assert!(!ways_page(&Setup::default(), "https://ci.acme.dev", &at_acme(), Ok(None)).contains("<details class=\"pick-more\" name=\"way\" open"));
        for (tailscale, says) in [(Ok(None), "Open this page on a device signed in to your tailnet: it says who you are."), (Err("At an address of your tailnet&#39;s".to_string()), "At an address of your tailnet")] {
            let said = words(&ways_page(&one, "https://ci.acme.dev", &at_acme(), tailscale));
            assert!(said.contains(says) && said.contains("GitHub Your organization's members come in by themselves"), "{said}");
        }
    }

    /// What is next, and what there is instead of a picture.
    #[test]
    fn what_is_left_of_set_up_is_said_on_every_page() {
        let there = || Ci::There { called: "Acme CI".into(), place: "AWS".into() };
        for (ci, says) in [(Ci::None, ""), (there(), ""), (Ci::Old, "once the control plane is updated"), (Ci::Quiet("why".into()), "once the control plane answers")] { let said = words(&next_step(&ci)); assert!(said.contains(says) && said.is_empty() == says.is_empty(), "{says}: {said}") }
        let page = |ci: Ci, with: Setup| set_up(&ci, &with, "https://ci.acme.dev", &Hosts::default(), Ok(None));
        // With no CI, where it runs is asked for first, on the page that does.
        assert_eq!(page(Ci::None, Setup::default()).header("location"), Some("/"));
        // One question at a time: how the team signs in, and then, with whichever it is, signing in.
        let said = words(&page(there(), Setup::default()).body_text());
        assert!(said.contains("Acme CI is running · AWS") && said.contains("How does your team sign in?") && !said.contains("Continue with") && !said.contains("first Admin"), "{said}");
        for (with, says) in [(setup(None, true, false), "Continue with GitLab"), (setup(None, false, true), "tailnet"), (setup(Some(github(None, true)), true, true), "Continue with GitHub")] {
            let said = words(&page(there(), with).body_text());
            assert!(said.contains(says) && said.contains("You become its first Admin.") && !said.contains("One is enough"), "{says}: {said}");
        }
        // One that has to be updated, or does not answer, is what is next whatever ways there are; the second is looked at again.
        for (ci, says, again) in [((|| Ci::Old) as fn() -> Ci, "Update it: running jobs go on.", ""), (|| Ci::Quiet("it is <away>".into()), "does not answer this server: it is &lt;away&gt;", "4")] {
            for with in [Setup::default(), setup(None, true, false)] { let r = page(ci(), with); let said = words(&r.body_text()); assert!(said.contains(says) && !said.contains("Continue with") && r.header("refresh").unwrap_or_default() == again, "{said}") }
        }
        assert!(words(&is_called("SuperCI")).contains("It will be called SuperCI") && !is_called("SuperCI").contains(r#"value="SuperCI""#) && is_called("Acme CI").contains(r#"value="Acme CI""#));
        assert!(letter(" žemaitė").contains(">Ž</text>") && letter("").contains(">?</text>"));
        assert!(!warns("a", "/setup", "b").contains("target") && warns("a", "https://github.com", "b").contains("target"));
    }
}
