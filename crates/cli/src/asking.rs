//! Who asks for a page, where people sign in to the dashboard, and what of it they may press. Nobody said: whoever sits
//! at this computer, with their own sign-ins, who may do everything.
//!
//! What each button needs is one table (`needs`), and one not in it needs an Admin. By it a request is let through or
//! refused (`dashboard::respond_in`), and by it a page is drawn for whoever looks (`page`): what they may not press is
//! there and does not press, saying who may.
use std::cell::RefCell;
use std::collections::BTreeSet;

use superci_core::people::Role;

/// Someone signed in.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Person { pub id: String, pub name: String, pub picture: String, pub role: Role }

thread_local!(static WHO: RefCell<Option<Person>> = const { RefCell::new(None) });

/// Does something as whoever asks for it: on this thread, until it is done.
pub fn by<T>(who: Option<Person>, what: impl FnOnce() -> T) -> T {
    struct Before(Option<Person>);
    impl Drop for Before { fn drop(&mut self) { WHO.with(|w| *w.borrow_mut() = self.0.take()) } }
    let _before = Before(WHO.with(|w| w.replace(who)));
    what()
}

/// Who asks (none: whoever sits at this computer).
pub fn who() -> Option<Person> { WHO.with(|w| w.borrow().clone()) }

/// Whether they may do what needs that role.
pub fn may(needs: Role) -> bool { WHO.with(|w| w.borrow().as_ref().is_none_or(|p| p.role >= needs)) }

/// What a request to the dashboard needs of whoever makes it.
pub fn needs(method: &str, path: &str) -> Role {
    match (method, path) {
        // Pages and what they read; a file checked; and each person's own keys and computers.
        ("GET", "/" | "/job/view" | "/job/raw" | "/job/tests" | "/run/artifact" | "/workflows/idle" | "/join") | ("POST", "/workflows/check" | "/people/key" | "/people/key/end" | "/people/computer") => Role::Viewer,
        // (What is of this computer alone, where that is whose pages they are.)
        ("POST", "/signout" | "/plane/server" | "/plane/signin" | "/workspaces" | "/workspaces/rename" | "/workspaces/remove") | ("GET", "/oauth/callback" | "/workspaces") if crate::place::here().workspaces() => Role::Viewer,
        // A run stopped, and what is made again by itself.
        ("POST", "/run/cancel" | "/caches/delete" | "/images/forget" | "/xcodes/again" | "/hosts/clear") => Role::Operator,
        _ => Role::Admin,
    }
}

/// Who may do what needs that role, as one who may not reads it.
pub fn only(needs: Role) -> &'static str { if needs == Role::Admin { "Only an Admin can do this" } else { "Only an Operator or an Admin can do this" } }

/// A tag of a page: where it begins and ends, its name, and whether it closes.
struct Tag { at: usize, end: usize, name: String, closes: bool }

/// A page's tags, in their order. What scripts, styles and text fields hold is none.
fn tags(html: &str) -> Vec<Tag> {
    let b = html.as_bytes();
    let (mut out, mut i): (Vec<Tag>, usize) = (vec![], 0);
    while let Some(at) = b[i..].iter().position(|c| *c == b'<').map(|n| i + n) {
        let closes = b.get(at + 1) == Some(&b'/');
        let from = at + 1 + closes as usize;
        let to = from + b[from..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'-').count();
        if to == from { i = at + 1; continue }
        // (To its end: a `>` within an attribute's quotes is none.)
        let (mut end, mut quote) = (to, None);
        while end < b.len() {
            match (quote, b[end]) { (None, b'>') => break, (None, q @ (b'"' | b'\'')) => quote = Some(q), (Some(q), c) if q == c => quote = None, _ => {} }
            end += 1;
        }
        let (end, name) = ((end + 1).min(b.len()), html[from..to].to_ascii_lowercase());
        i = end;
        if !closes && ["script", "style", "textarea"].contains(&name.as_str()) { i = html[end..].find(&format!("</{name}")).map_or(b.len(), |n| end + n) }
        out.push(Tag { at, end, name, closes });
    }
    out
}

/// An attribute of a tag, as written (`"`-quoted: every one the pages write is).
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> { let from = tag.find(&format!(r#" {name}=""#))? + name.len() + 3; tag[from..].find('"').map(|n| &tag[from..from + n]) }

fn path(address: &str) -> &str { address.split(['?', '#']).next().unwrap_or_default() }

/// A page as whoever asks for it may use it: a form they may not send has its fields and buttons switched off; a dialog
/// that only holds such is gone, and what opened it switched off; a link to where they may not go leads nowhere; what is
/// moved by hand stays. Each says who may.
pub fn page(html: &str) -> String {
    if may(Role::Admin) { return html.to_string() }
    let tags = tags(html);
    let text = |t: &Tag| &html[t.at..t.end];
    // Where each element of a name is, from its tag to the one that closes it, and whether what sends it is allowed.
    let elements = |name: &str| -> Vec<(usize, usize)> {
        let (mut open, mut out) = (vec![], vec![]);
        for (i, t) in tags.iter().enumerate().filter(|(_, t)| t.name == name) { if t.closes { if let Some(from) = open.pop() { out.push((from, i)) } } else { open.push(i) } }
        out.sort_unstable();
        out
    };
    let refused = |method: &str, address: &str| Some(needs(method, path(address))).filter(|n| address.starts_with('/') && !may(*n));
    let forms: Vec<(usize, usize, bool, Option<Role>)> = elements("form").into_iter().map(|(from, to)| {
        let tag = text(&tags[from]);
        let post = attribute(tag, "method").is_some_and(|m| m.eq_ignore_ascii_case("post"));
        (from, to, post, attribute(tag, "action").filter(|_| post).and_then(|a| refused("POST", a)))
    }).collect();
    // The dialogs there is nothing to do in.
    let (mut gone, mut shut): (Vec<(usize, usize)>, BTreeSet<(String, Role)>) = (vec![], BTreeSet::new());
    for (from, to) in elements("dialog") {
        let within: Vec<Option<Role>> = forms.iter().filter(|(f, _, post, _)| *post && *f > from && *f < to).map(|(.., r)| *r).collect();
        if let (Some(id), Some(needs), true) = (attribute(text(&tags[from]), "id"), within.iter().flatten().min(), within.iter().all(Option::is_some)) {
            gone.push((from, to));
            shut.insert((id.to_string(), *needs));
        }
    }
    let mut out = String::with_capacity(html.len());
    let (mut upto, mut i) = (0, 0);
    while i < tags.len() {
        let t = &tags[i];
        if let Some((_, to)) = gone.iter().find(|(from, _)| *from == i) {
            out.push_str(&html[upto..t.at]);
            upto = tags[*to].end;
            i = to + 1;
            continue
        }
        i += 1;
        if t.closes { continue }
        let tag = text(t);
        let form = forms.iter().find(|(from, to, ..)| *from < i - 1 && i - 1 < *to).and_then(|(.., r)| *r);
        let opens = || attribute(tag, "onclick").and_then(|c| shut.iter().find(|(id, _)| c.contains(&format!("getElementById('{id}').showModal()"))).map(|(_, r)| *r));
        let written = match t.name.as_str() {
            "form" => forms.iter().find(|(from, ..)| *from == i - 1).and_then(|(.., r)| *r).map(|r| tag.replacen("<form", &format!(r#"<form data-only="{}""#, only(r)), 1)),
            "button" | "input" | "select" | "textarea" if !tag.contains(r#"type="hidden""#) => form.or_else(opens).or_else(|| attribute(tag, "formaction").and_then(|a| refused("POST", a)))
                .map(|r| format!(r#"{} disabled title="{}">"#, tag.trim_end_matches('>').trim_end_matches('/'), only(r))),
            "a" => attribute(tag, "href").and_then(|a| refused("GET", a)).or_else(opens).map(|r| {
                let without = attribute(tag, "href").map_or(tag.to_string(), |a| tag.replacen(&format!(r#" href="{a}""#), "", 1));
                format!(r#"{} aria-disabled="true" title="{}">"#, attribute(&without, "onclick").map_or(without.clone(), |c| without.replacen(&format!(r#" onclick="{c}""#), "", 1)).trim_end_matches('>'), only(r))
            }),
            _ if tag.contains(r#" draggable="true""#) => Some(tag.replacen(r#" draggable="true""#, r#" draggable="false""#, 1)),
            _ => None,
        };
        if let Some(w) = written {
            out.push_str(&html[upto..t.at]);
            out.push_str(&w);
            upto = t.end;
        }
    }
    out.push_str(&html[upto..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn as_a<T>(role: Role, what: impl FnOnce() -> T) -> T { by(Some(Person { id: "gh:1".into(), name: "Ann".into(), picture: String::new(), role }), what) }

    #[test]
    fn whoever_sits_at_the_computer_may_do_everything_and_someone_signed_in_what_their_role_says() {
        assert!(who().is_none() && Role::ALL.into_iter().all(may));
        for role in Role::ALL { as_a(role, || assert_eq!((who().map(|p| p.role), Role::ALL.map(may)), (Some(role), Role::ALL.map(|r| role >= r)))) }
        // (And after them, whoever it was before: also when what was done for them broke.)
        let broke = std::panic::catch_unwind(|| as_a(Role::Viewer, || panic!("broke")));
        assert!(broke.is_err() && who().is_none());
        as_a(Role::Admin, || { as_a(Role::Viewer, || assert!(!may(Role::Admin))); assert!(may(Role::Admin)) });
    }

    #[test]
    fn what_a_button_needs_is_said_once_and_one_nobody_said_needs_an_admin() {
        for (method, path, role) in [("GET", "/", Role::Viewer), ("GET", "/job/view", Role::Viewer), ("POST", "/workflows/check", Role::Viewer), ("POST", "/people/key", Role::Viewer), ("POST", "/run/cancel", Role::Operator), ("POST", "/hosts/clear", Role::Operator),
            ("POST", "/routing", Role::Admin), ("POST", "/plane/delete", Role::Admin), ("GET", "/connect/aws", Role::Admin), ("GET", "/anything", Role::Admin), ("POST", "/", Role::Admin), ("DELETE", "/", Role::Admin)] {
            assert_eq!(needs(method, path), role, "{method} {path}");
        }
    }

    /// (A name with a line in it, and an end with no beginning: a page is read as it is.)
    #[test]
    fn a_page_written_oddly_loses_nothing() {
        let html = r#"</form><a-b title="x">1 < 2</a-b></dialog><p>end"#;
        assert_eq!(as_a(Role::Viewer, || page(html)), html);
    }

    #[test]
    fn a_page_has_no_button_that_whoever_looks_may_not_press() {
        let html = concat!(
            r#"<style>a>b{}</style><button type="button" class="button" onclick="document.getElementById('gh-add').showModal()">Connect</button>"#,
            r#"<button type="button" onclick="document.getElementById('search').showModal()">Search</button>"#,
            r#"<dialog id="gh-add"><form method="post" action="/github/start"><input name="login"><button>Create</button></form></dialog>"#,
            r#"<dialog id="search"><input type="search"></dialog>"#,
            r#"<dialog id="both"><form method="post" action="/run/cancel"><button>Cancel</button></form><form method="post" action="/routing"><button>Save</button></form></dialog>"#,
            r#"<form class="x" method="post" action="/queue?q=a"><input type="hidden" name="n" value="1"><input name="cpu" onchange="if(a>b)go()"><select name="s"><option>1</option></select><textarea name="t"><button></textarea><button class="b">Save</button></form>"#,
            r#"<form method="get" action="/"><button>Filter</button></form>"#,
            r#"<form method="post" action="/caches/delete"><button>Clear</button></form>"#,
            r#"<button form="elsewhere" formaction="/aws/connect">Connect it</button><button form="elsewhere" formaction="/workflows/check">Check it</button>"#,
            r#"<a class="button" href="/connect/aws">AWS</a><a href="/?p=jobs">Jobs</a><a href="https://github.com/">GitHub</a>"#,
            r#"<li class="pool" draggable="true" data-cloud="aws">AWS</li><a href="/?p=a" onclick="document.getElementById('gh-add').showModal();return false">Add</a>"#);
        assert_eq!((page(html), as_a(Role::Admin, || page(html))), (html.to_string(), html.to_string()));

        let (viewer, operator) = (as_a(Role::Viewer, || page(html)), as_a(Role::Operator, || page(html)));
        let admin_only = r#"disabled title="Only an Admin can do this">"#;
        for p in [&viewer, &operator] {
            // A dialog with nothing in it for them is not there, and its button says why.
            assert!(!p.contains(r#"<dialog id="gh-add">"#) && !p.contains("/github/start") && p.contains(r#"<dialog id="search"><input type="search"></dialog>"#), "{p}");
            assert!(p.contains(&format!(r#"showModal()" {admin_only}Connect"#)) && p.contains(r#".showModal()">Search"#), "{p}");
            // A form's fields and buttons are switched off, what it holds stays to be read.
            assert!(p.contains(r#"<form data-only="Only an Admin can do this" class="x" method="post" action="/queue?q=a"><input type="hidden" name="n" value="1">"#), "{p}");
            assert!(p.contains(&format!(r#"<input name="cpu" onchange="if(a>b)go()" {admin_only}<select name="s" {admin_only}<option>1</option></select><textarea name="t" {admin_only}<button></textarea><button class="b" {admin_only}Save"#)), "{p}");
            assert!(p.contains(r#"<form method="get" action="/"><button>Filter</button></form>"#), "looking for something changes nothing: {p}");
            assert!(p.contains(&format!(r#"<a class="button" aria-{}AWS</a><a href="/?p=jobs">Jobs</a><a href="https://github.com/">GitHub</a>"#, admin_only.replacen("disabled", r#"disabled="true""#, 1))), "{p}");
            assert!(p.contains(r#"draggable="false""#) && p.contains(r#"<a aria-disabled="true" title="Only an Admin can do this">Add</a>"#), "{p}");
        }
        // What an Operator may, they may.
        assert!(viewer.contains(r#"<button disabled title="Only an Operator or an Admin can do this">Clear"#) && operator.contains("<button>Clear") && operator.contains("<button>Cancel"), "{operator}");
        assert!(!viewer.contains(r#"<dialog id="both">"#) && operator.contains(r#"<dialog id="both">"#), "both of its forms are closed to a Viewer");
    }

    /// What stands right beside a form or a dialog is not in it.
    #[test]
    fn what_stands_beside_a_closed_form_stays_as_it_is() {
        let html = concat!(r#"<input name="before"><form method="post" action="/routing"><input name="first"><input name="last"></form><input name="after">"#,
            r#"<dialog id="gone"><form method="post" action="/routing"></form><input name="within"></dialog><input name="next">"#);
        let seen = as_a(Role::Viewer, || page(html));
        let off = |name: &str| seen.contains(&format!(r#"<input name="{name}" disabled title="Only an Admin can do this">"#));
        assert_eq!(["before", "first", "last", "after", "next"].map(off), [false, true, true, false, false], "{seen}");
        assert!(!seen.contains("within") && seen.ends_with(r#"<input name="next">"#), "{seen}");
    }

    #[test]
    fn a_page_cut_off_or_odd_is_left_as_it_is() {
        for html in ["", "<", "a < b", "<form method=\"post\" action=\"/x\"", "<p title='a>b'>x</p>", "<script>if(a<b)</script", "<dialog><form method=\"post\" action=\"/x\"></form></dialog>"] {
            let seen = as_a(Role::Viewer, || page(html));
            assert!(seen == html || seen.contains("data-only"), "{html} → {seen}");
        }
    }
}
