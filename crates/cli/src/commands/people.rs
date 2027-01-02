//! A CI's people from a terminal: joining one from another computer (`superci join`), who is in it and what each may do,
//! and their keys (`superci_core::people`). Whoever asks: a computer that looks after the CI, or one of its people from a
//! computer of theirs.
use super::*;
use crate::dashboard::{ago_words, joined, open_link, people_view, server_view, signs_in};
use people_view::People;
use superci_core::people::{Person, Role};

// ---- Joining

/// Where this computer keeps the CIs it joins, once it is said which.
fn joins_from(args: &Args) -> Result<std::path::PathBuf> {
    if args.word(1).is_empty() { return usage("Say where your team's dashboard is: `superci join https://ci.acme.dev`.") }
    Ok(store::root().ok_or("SuperCI keeps nothing on this machine (it has no home folder), so no CI is joined from it.")?)
}

/// `superci join URL`: this computer works in a team's CI as whoever approves its code there, in a workspace of its own.
pub(super) fn join(args: &Args, steps: &mut dyn FnMut(&str)) -> Result<Done> {
    if let Some(code) = args.get("code") { return with_code(args, code) }
    let root = joins_from(args)?;
    let at = joined::address(args.word(1))?;
    if let Some(done) = signed_in_there(args, &root, &at, steps)? { return Ok(done) }
    let into = goes_into(&root, &at, args)?;
    if let Some(done) = dry(args, &format!("ask to join the CI at {at}, in {}", into.as_deref().map_or("a new workspace".to_string(), |id| format!("the workspace {id}"))), "/join", &[]) { return Ok(done) }
    let waits = joined::ask(&at)?;
    let how = match &waits.page {
        Some(page) => format!("Your code: {}\nApprove it at {page}", waits.code),
        None => format!("Your code: {0}\nWhoever looks after this CI approves it, on their computer: superci people approve {0} --as=YOU", waits.code),
    };
    // (Said at once to a program's person too: what it prints comes when all is done.)
    if args.has("json") { eprintln!("{how}") }
    how.lines().for_each(|line| steps(&format!("{JOB_LINE}{line}")));
    if let Some(page) = waits.page.as_ref().filter(|_| !args.has("no-browser")) { open_link(page) }
    let joined::Approved { joined, plane, called, role } = joined::wait(&at, &waits)?;
    let id = match into { Some(id) => id, None => new_workspace(&root, &called, &at) };
    let (who, until) = (joined.name.clone(), joined.until_ms);
    let store = store::Store::under(&root, &id);
    let was = store.read();
    store.write(&store::Kept { plane: Some(plane), joined: Some(joined), ..Default::default() })?;
    // (Asked for again: the key it had until now is over.)
    if let (Some(p), Some(j)) = (was.plane, was.joined) { joined::end_key(&p, &j.key); }
    Dashboard::signed_in(Some(store)).notes(&called);
    let several = store::workspaces_in(&root).len() > 1;
    let ci = if called == "SuperCI" { format!("the CI at {}", joined::place(&at)) } else { called.clone() };
    let mut said = vec![format!("This computer works in {ci} as {who}{}, until {}.", role.map(|r| format!(" ({})", r.name())).unwrap_or_default(), day_of(until / 1000))];
    said.push(if several { format!("It is the workspace {id}: `superci status --workspace={id}`.") } else { "`superci status` says how it stands, `superci help` what there is.".into() });
    Ok(Done { said, data: json!({ "ok": true, "workspace": id, "at": at, "name": called, "person": who, "role": role, "until": day_of(until / 1000) }) })
}

/// `superci join URL`, where URL is a control plane people sign in to: this computer works with it as whoever signs in there
/// with the browser. None: nobody signs in there (a team's dashboard, or nothing set up), or no browser is to be opened.
fn signed_in_there(args: &Args, root: &std::path::Path, at: &str, steps: &mut dyn FnMut(&str)) -> Result<Option<Done>> {
    let with = args.get("with");
    if args.has("no-browser") { return if with.is_some() { usage("--with opens the browser, and --no-browser does not: say one of them.") } else { Ok(None) } }
    let ways = signs_in::ways(at)?;
    if ways.is_empty() { return with.map_or(Ok(None), |w| Err(Fail::Failed(format!("Nobody signs in to {at} with {} by --with: `superci join {at}` alone says how it is joined.", crate::people::with_name(w))))) }
    let words = ways.iter().map(|w| w.with.word()).collect::<Vec<_>>().join("|");
    let way = match (with, ways.as_slice()) {
        (Some(w), _) => match ways.iter().find(|x| x.with.word() == w) { Some(x) => x, None => return usage(format!("People sign in there with --with={words}.")) },
        (None, [one]) => one,
        _ => return usage(format!("Say what you sign in with: `superci join {at} --with={words}`.")),
    };
    // (A key comes from there.)
    let (at, into) = server_view::address(at).map_err(Fail::from).and_then(|at| its_workspace(root, &at, args).map(|into| (at, into)))?;
    if let Some(done) = dry(args, &format!("sign in to the control plane at {at} with {}, in {}", way.called(), into.as_deref().map_or("a new workspace".to_string(), |id| format!("the workspace {id}"))), "/plane/signin", &[field("at", at.as_str()), field("with", way.with.word())]) { return Ok(Some(done)) }
    let of = |id: Option<&str>| Dashboard::signed_in(id.map(|id| store::Store::under(root, id)));
    // (Before the browser is opened for nothing.)
    of(into.as_deref()).may_sign_in(&at)?;
    let person = signs_in::in_browser(signs_in::Going::to(&at, way.with), |link| {
        let how = format!("Sign in with {} in your browser. If it did not open: {link}", way.called());
        if args.has("json") { eprintln!("{how}") }
        steps(&format!("{JOB_LINE}{how}"));
        open_link(link);
    })?;
    let called = crate::cloudflare::status(&at, &person.key).and_then(|s| s["name"].as_str().map(str::to_string)).unwrap_or("SuperCI".into());
    let id = into.unwrap_or_else(|| new_workspace(root, &called, &at));
    let (who, role, until) = (person.name.clone(), person.role, person.until_ms);
    let mut d = of(Some(&id));
    let plane = d.signs_in(person)?;
    d.notes(&called);
    let several = store::workspaces_in(root).len() > 1;
    let ci = if called == "SuperCI" { format!("the CI at {}", joined::place(&at)) } else { called.clone() };
    let of = if several { format!(" --workspace={id}") } else { String::new() };
    Ok(Some(Done { said: vec![format!("This computer works in {ci} as {who} ({}), until {}{}.", role.name(), day_of(until / 1000), if several { format!(", in the workspace {id}") } else { String::new() }), format!("`superci dashboard{of}` opens its dashboard.")],
        data: json!({ "ok": true, "workspace": id, "at": at, "plane": plane.plane_id(), "name": called, "person": who, "role": role, "until": day_of(until / 1000) }) }))
}

/// `superci join URL --code=CODE`: this computer looks after the control plane on a server, let in by the code its program
/// printed there. (Joined without one, it is a teammate's.)
pub(super) fn with_code(args: &Args, code: &str) -> Result<Done> {
    let root = &joins_from(args)?;
    let at = server_view::address(args.word(1))?;
    let id = its_workspace(root, &at, args)?;
    if let Some(done) = dry(args, &format!("let this computer in at the control plane at {at} with that code, in {}", id.as_deref().map_or("a new workspace".to_string(), |id| format!("the workspace {id}"))), "/join/code", &[]) { return Ok(done) }
    let id = id.unwrap_or_else(|| new_workspace(root, "SuperCI", &at));
    let mut d = Dashboard::signed_in(Some(store::Store::under(root, &id)));
    let plane = d.lets_in(&at, code)?;
    let several = store::workspaces_in(root).len() > 1;
    let (of, beside) = (if several { format!(" --workspace={id}") } else { String::new() }, d.plane_in_use().is_some_and(|p| p.plane_id() != plane.plane_id()));
    let said = vec![
        format!("This computer looks after the control plane at {at}{}.", if several { format!(", in the workspace {id}") } else { String::new() }),
        if beside { format!("The one in use stays so until you move: `superci planes move {}{of}`.", plane.plane_id()) } else { format!("`superci dashboard{of}` opens its dashboard.") },
    ];
    Ok(Done { said, data: json!({ "ok": true, "workspace": id, "at": at, "plane": plane.plane_id(), "in_use": !beside }) })
}

/// The workspace such a control plane goes into: the one named (also one with a control plane elsewhere, to move from);
/// the one that looks after it already; the only one, with nothing in it yet. None: a new one.
fn its_workspace(root: &std::path::Path, at: &str, args: &Args) -> Result<Option<String>> {
    let var = std::env::var("SUPERCI_WORKSPACE").ok();
    if let Some(id) = args.get("workspace").or(var.as_deref()).map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()) { store::valid_id(&id)?; return Ok(Some(id)) }
    let kept = |id: &str| store::Store::under(root, id).read();
    let all = store::workspaces_in(root);
    let its = |k: store::Kept| k.plane.iter().chain(&k.planes_more).any(|p| matches!(p, Plane::Server { url, .. } if url == at));
    Ok(all.iter().find(|id| its(kept(id))).cloned().or_else(|| match all.as_slice() { [only] if !kept(only).worth_keeping() => Some(only.clone()), _ => None }))
}

/// The workspace it goes into: the one named, with no sign-in of its own; the one this CI is joined in already; the only
/// one, with nothing in it yet. None: a new one, called as the CI is.
fn goes_into(root: &std::path::Path, at: &str, args: &Args) -> Result<Option<String>> {
    let kept = |id: &str| store::Store::under(root, id).read();
    let is_it = |k: &store::Kept| k.joined.as_ref().is_some_and(|j| j.at == at);
    let nothing = |k: &store::Kept| !k.worth_keeping();
    let var = std::env::var("SUPERCI_WORKSPACE").ok();
    if let Some(id) = args.get("workspace").or(var.as_deref()).map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()) {
        store::valid_id(&id)?;
        let k = kept(&id);
        if !is_it(&k) && !nothing(&k) { return Err(Fail::Failed(format!("The workspace {id} is another CI's here. Without --workspace this one gets a workspace of its own. Nothing was done."))) }
        return Ok(Some(id))
    }
    let all = store::workspaces_in(root);
    Ok(all.iter().find(|id| is_it(&kept(id))).cloned().or_else(|| match all.as_slice() { [only] if nothing(&kept(only)) => Some(only.clone()), _ => None }))
}

/// A workspace for a CI joined from here: called as it is, else as where it is; one of that name with nothing in it (left
/// before) is taken again.
fn new_workspace(root: &std::path::Path, called: &str, at: &str) -> String {
    let place = joined::place(at);
    let base = store::id_from(if called == "SuperCI" { &place } else { called }).or_else(|_| store::id_from(&format!("ci {place}"))).expect("of ci and a place an id is made");
    let free = |id: &String| !store::kept_here(root, id) || !store::Store::under(root, id).read().worth_keeping();
    let numbered = (2..).map(|n| { let end = format!("-{n}"); format!("{}{end}", &base[..base.len().min(24 - end.len())].trim_end_matches('-')) });
    std::iter::once(base.clone()).chain(numbered).find(free).expect("one of all numbers is free")
}

/// What is done with a cloud's sign-in or on the dashboard, said to a computer that joined a team's CI: `superci login`,
/// `superci dashboard`, `superci server`. None: this workspace looks after its CI itself.
pub(super) fn elsewhere(d: &Dashboard, args: &Args) -> Option<Result<()>> {
    // (A team's dashboard has a key of its own, which only a computer that looks after the control plane has made.)
    if let Some(p) = d.person().filter(|p| args.word(0) == "server" && d.at_first() == Some(p.at.as_str())) {
        return Some(Err(Fail::Failed(format!("Your team's dashboard is served from a computer let in with a code, not as {}: `superci join {} --code=CODE` (`{}` prints one on its server).", p.name, p.at, superci_core::keeps::CODE))))
    }
    let j = d.joined()?;
    let Some(at) = &j.dashboard else { return Some(Err(Fail::Failed(j.elsewhere()))) };
    match args.word(0) {
        "dashboard" => {}
        "server" => return Some(Err(Fail::Failed(format!("The dashboard of this CI is served already, at {at}.")))),
        _ => return Some(Err(Fail::Failed(j.elsewhere()))),
    }
    println!("Your team's dashboard: {at}");
    if !args.has("no-browser") { open_link(at) }
    Some(Ok(()))
}

// ---- What they sign in with

/// A dashboard ready for a change to the control plane in use.
fn ready_with_one() -> Result<Dashboard> { ready().and_then(|d| in_use(&d).map(|_| d)) }

/// `superci sign_ins`: what people sign in to a control plane on a server of one's own with.
pub(super) fn sign_ins(args: &Args, steps: &mut dyn FnMut(&str)) -> Result<Done> {
    let w = |i: usize| args.word(i);
    let join = |d: &Dashboard| d.plane_in_use().map(|p| format!("On another computer: superci join {}", p.url()));
    match (w(1), w(2)) {
        ("list", _) => {
            let v = view(&mut signed_in())?;
            let all = signs_in::set_up(&v);
            let mut said: Vec<String> = all.iter().map(|(with, at, slug)| format!("{:<8} {at}{}", with.word(), if slug.is_empty() { String::new() } else { format!("  · the App {slug}") })).collect();
            if said.is_empty() { said.push("Nobody signs in to this control plane: a computer comes in with a code. `superci sign_ins create github OWNER` has GitHub sign people in.".into()) }
            Ok(Done { said, data: json!({ "sign_ins": all.iter().map(|(with, at, slug)| json!({ "with": with.word(), "at": at, "app": Some(slug).filter(|s| !s.is_empty()) })).collect::<Vec<_>>() }) })
        }
        ("create", "github") => {
            if w(3).is_empty() { return usage("Say whose: `superci sign_ins create github OWNER` (an organization, or your own name).") }
            let mut d = ready_with_one()?;
            if let Some(done) = dry(args, &format!("have GitHub make an App for {} that people sign in with", w(3)), "/signins/github", &[field("login", w(3)), field("host", args.get("host").unwrap_or_default())]) { return Ok(done) }
            signs_in::makes_app(&mut d, w(3), args.get("host").unwrap_or_default(), |link| {
                let how = format!("Create the App on GitHub, in your browser. {link}");
                if args.has("json") { eprintln!("{how}") }
                steps(&format!("{JOB_LINE}{how}"));
                if !args.has("no-browser") { open_link(link) }
            })?;
            Ok(Done { said: ["People sign in with GitHub now, once they are added: `superci people create github LOGIN --role=admin`.".to_string()].into_iter().chain(join(&d)).collect(), data: json!({ "ok": true, "with": "github" }) })
        }
        ("create", with @ ("gitlab" | "gitea")) => {
            let called = crate::people::with_name(with);
            let name = args.get("secret-env").unwrap_or("SUPERCI_CLIENT_SECRET");
            let (Some(id), Some(url)) = (args.get("client-id"), args.get("url").or((with == "gitlab").then_some("https://gitlab.com"))) else {
                return usage(format!("Say the application you added on {called}: `superci sign_ins create {with} --url=https://{with}.example.com --client-id=ID`, with its secret in {name}. Its redirect URI is the control plane's address and {}.", superci_core::signin::DONE))
            };
            let Some(secret) = std::env::var(name).ok().filter(|t| !t.trim().is_empty()) else { return usage(format!("Give the application's secret by name: {name}. It goes to your control plane, and is not kept on this machine.")) };
            let mut d = ready_with_one()?;
            apply!(d, args, format!("have people sign in with {called} at {url}"), "/signins/put", &[field("with", with), field("at", url), field("client_id", id), field("client_secret", secret)]);
            Ok(Done { said: [format!("People sign in with {called} now, once they are added: `superci people create {with} LOGIN --role=admin`.")].into_iter().chain(join(&d)).collect(), data: json!({ "ok": true, "with": with }) })
        }
        ("delete", with @ ("github" | "gitlab" | "gitea")) => {
            let would = format!("have nobody sign in with {} any more (who did stays in)", crate::people::with_name(with));
            confirmed(args, &would)?;
            let mut d = ready_with_one()?;
            apply!(d, args, would, "/signins/remove", &[field("with", with)]);
            Ok(Done { said: vec![format!("Nobody signs in with {} any more.", crate::people::with_name(with))], data: json!({ "ok": true, "with": with }) })
        }
        ("create" | "delete", _) => usage(format!("Say which: `superci sign_ins {} github|gitlab|gitea`.", w(1))),
        ("", _) => usage("`superci sign_ins` takes an operation."),
        (operation, _) => usage(format!("`{operation}` is not an operation of `superci sign_ins`.")),
    }
}

// ---- Its people

/// Everyone in it, and what those who come in by themselves may do.
fn everyone(v: &PlaneView, key: &str) -> Result<People> { people_view::of(&v.plane, key).ok_or_else(|| "This control plane keeps no people yet: `superci planes update` first.".into()) }

/// Where the team's dashboard is, if it has one.
fn dashboard_at(d: &mut Dashboard) -> Option<String> { look(d).ok().and_then(|(v, key)| people_view::of(&v.plane, &key)).and_then(|p| p.access.at) }

/// Someone by their id, or by what they are called where they sign in or here, when that is one person.
fn one<'a>(all: &'a People, typed: &str) -> Result<&'a Person> {
    let t = typed.trim().trim_start_matches('@');
    if let Some(p) = all.list.iter().find(|p| p.id == t) { return Ok(p) }
    let called: Vec<&Person> = all.list.iter().filter(|p| p.login.eq_ignore_ascii_case(t) || p.name.eq_ignore_ascii_case(t)).collect();
    match called.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("Nobody here is called {t}: `superci people list` lists who is, with their ids.").into()),
        several => Err(format!("Several people are called {t}: say whose id, of {}.", several.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(", ")).into()),
    }
}

fn role_word(role: Option<Role>) -> &'static str { role.map_or("none", Role::word) }
fn role_name(role: Option<Role>) -> &'static str { role.map_or("No access", Role::name) }

/// A role as it is typed; `none`: no access.
fn role_of(typed: &str) -> Result<Option<Role>> {
    match typed.trim().to_lowercase().as_str() { "none" => Ok(None), r => Role::of(r).map(Some).ok_or_else(|| Fail::Usage(format!("{typed} is not a role: viewer (looks), operator (also cancels, clears and starts runs), admin (changes everything), or none."))) }
}

/// A role as the pages' forms have it (none: empty).
fn as_field(role: Option<Role>) -> String { role.map(Role::word).unwrap_or_default().to_string() }

pub(super) fn people(args: &Args) -> Result<Done> {
    let w = |i: usize| args.word(i);
    match w(1) {
        "list" => {
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            let all = everyone(&v, &key)?;
            let here = |ms: u64| if ms == 0 { "has not signed in yet".to_string() } else { format!("here {}", ago_words(now_ms().saturating_sub(ms))) };
            let mut said: Vec<String> = all.list.iter().map(|p| {
                let from = p.from.as_deref().map(people_view::from_words).unwrap_or_else(|| "added here".into());
                let called = if p.login.is_empty() || p.login == p.name { p.name.clone() } else { format!("{} ({})", p.name, p.login) };
                format!("{:<18} {}", p.id, [called, role_name(p.role).to_string(), from, here(p.last_ms)].join(" · "))
            }).collect();
            if said.is_empty() { said.push("Nobody yet: this CI is looked after from a computer. Add someone: `superci people create github LOGIN --role=viewer`.".into()) }
            let places = all.places();
            if !places.is_empty() {
                said.extend([String::new(), "Who comes in by themselves:".to_string()]);
                said.extend(places.iter().map(|p| { let l = all.access.level(p); format!("{p:<18} {}", if p.starts_with("tailscale") { format!("everyone: {}", role_name(l.member)) } else { format!("owners: {} · members: {}", role_name(l.owner), role_name(l.member)) }) }));
            }
            if let Some(at) = &all.access.at { said.extend([String::new(), format!("They sign in at {at}")]) }
            Ok(Done { said, data: json!({ "people": all.list, "dashboard": all.access.at,
                "by_themselves": places.iter().map(|p| { let l = all.access.level(p); json!({ "id": p, "owners": role_word(l.owner), "members": role_word(l.member) }) }).collect::<Vec<_>>() }) })
        }
        "create" => {
            let (with, login) = (w(2), w(3).trim_start_matches('@'));
            if !crate::people::WITH.iter().any(|(word, _)| *word == with) || login.is_empty() { return usage("Say where they sign in and what they are called there: `superci people create github ann --role=viewer` (or gitlab ann, gitea ann, or tailscale ann@acme.dev).") }
            let Some(role) = args.get("role") else { return usage("Say what they may do: --role=viewer (looks), operator (also cancels, clears and starts runs) or admin (changes everything).") };
            let Some(role) = role_of(role)? else { return usage("Someone added has a role: viewer, operator or admin.") };
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, format!("let {login} on {} in, as {}", crate::people::with_name(with), role.one()), "/people/add", &[field("with", with), field("login", login), field("role", role.word())]);
            // (Where they go now, for a team that has one place for it.)
            let at = dashboard_at(&mut d);
            Ok(Done { said: std::iter::once(format!("{login} is in, as {}.", role.one())).chain(at.iter().map(|at| format!("They sign in at {at}"))).collect(), data: json!({ "ok": true, "login": login, "with": with, "role": role, "dashboard": at }) })
        }
        "update" => {
            if w(2).is_empty() { return usage("Say who: `superci people update ID --role=operator` (ids are in `superci people list`).") }
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            let all = everyone(&v, &key)?;
            // (Who comes in by themselves, from a place: its owners, its members.)
            if ["github:", "gitlab:", "gitea:", "tailscale:"].iter().any(|k| w(2).starts_with(k)) { return comes_in(d, args, &all, w(2)) }
            let Some(role) = args.get("role") else { return usage("Say their role: --role=viewer, operator, admin, or none (keeps them out).") };
            let (p, role) = (one(&all, w(2))?, role_of(role)?);
            to_set(&mut d)?;
            let would = match role { Some(r) => format!("make {} {}", p.name, r.one()), None => format!("keep {} out: their keys and computers end now", p.name) };
            apply!(d, args, would, "/people/role", &[field("id", p.id.as_str()), field("role", as_field(role))]);
            Ok(Done { said: vec![match role { Some(r) => format!("{} is {} now.", p.name, r.one()), None => format!("{} is kept out, and their keys have ended.", p.name) }], data: json!({ "ok": true, "id": p.id, "role": role_word(role) }) })
        }
        "delete" => {
            if w(2).is_empty() { return usage("Say who: `superci people delete ID --confirm` (ids are in `superci people list`).") }
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            let all = everyone(&v, &key)?;
            let p = one(&all, w(2))?;
            // (Gone, they would come in again by themselves.)
            if let (Some(from), Some(_)) = (&p.from, p.role) {
                return Err(Fail::Failed(format!("{} comes in by themselves, from {}, and would again. To keep them out: `superci people update {} --role=none`. Nothing was done.", p.name, people_view::from_words(from), p.id)))
            }
            let would = format!("remove {}: their keys and computers end now", p.name);
            confirmed(args, &would)?;
            to_set(&mut d)?;
            apply!(d, args, would, "/people/remove", &[field("id", p.id.as_str())]);
            Ok(Done { said: vec![format!("{} is removed, and their keys have ended.", p.name)], data: json!({ "ok": true, "id": p.id }) })
        }
        "approve" => {
            let Some(code) = superci_core::hosts::code_of(w(2)) else { return usage("Give the code their computer shows: `superci people approve BCDF-GHJK --as=ID`.") };
            let mut d = signed_in();
            if let Some(j) = d.joined() { return Err(Fail::Failed(match &j.dashboard { Some(at) => format!("A computer is approved in the browser: {at}/join?code={code}"), None => j.elsewhere() })) }
            let Some(whose) = args.get("as") else { return usage("Say whose computer it is: --as=ID (ids are in `superci people list`).") };
            let (v, key) = look(&mut d)?;
            let all = everyone(&v, &key)?;
            let p = one(&all, whose)?;
            to_set(&mut d)?;
            apply!(d, args, format!("let the computer showing {code} work as {}", p.name), "/people/computer", &[field("code", code.as_str()), field("person", p.id.as_str()), field("days", args.get("days").unwrap_or_default())]);
            Ok(Done { said: vec![format!("The computer showing {code} works as {} now.", p.name)], data: json!({ "ok": true, "code": code, "person": p.id }) })
        }
        "" => usage("`superci people` takes an operation."),
        operation => usage(format!("`{operation}` is not an operation of `superci people`.")),
    }
}

/// `superci people update github:acme --owners=admin --members=viewer`: what those who come in by themselves from there may
/// do. What is not said stays.
fn comes_in(mut d: Dashboard, args: &Args, all: &People, from: &str) -> Result<Done> {
    let (one_kind, was) = (from.starts_with("tailscale:"), all.access.level(from));
    if args.get("owners").or(args.get("members")).is_none() || (one_kind && args.has("owners")) {
        return usage(if one_kind { "Say what everyone there may do: --members=viewer (or operator, admin, none)." } else { "Say what its owners and members may do: --owners=admin --members=viewer (or operator, none)." })
    }
    if !all.places().contains(from) { return Err(Fail::Failed(format!("Nobody comes in from {from}: people sign in from there first (`superci people list` lists where they do)."))) }
    let said = |flag: &str, was: Option<Role>| args.get(flag).map_or(Ok(was), role_of);
    let member = said("members", was.member)?;
    let owner = if one_kind { member } else { said("owners", was.owner)? };
    to_set(&mut d)?;
    let is = if one_kind { format!("everyone: {}", role_name(member)) } else { format!("owners: {}, members: {}", role_name(owner), role_name(member)) };
    apply!(d, args, format!("let people from {} in by themselves as {is}", people_view::from_words(from)), "/people/access", &[field("from", from), field("owner", as_field(owner)), field("member", as_field(member))]);
    Ok(Done { said: vec![format!("From {}, {is}. Whoever's role was set by hand keeps it.", people_view::from_words(from))], data: json!({ "ok": true, "id": from, "owners": role_word(owner), "members": role_word(member) }) })
}

// ---- Their keys

/// A CI's people's keys, as its control plane lists them to whoever asks (everyone's to an Admin, else one's own), in lines.
/// `mine`: this computer's own, by its id.
pub(super) fn keys_said(keys: &[Value], mine: &str) -> Vec<String> {
    if keys.is_empty() { return vec![] }
    let text = |k: &Value, f: &str| k[f].as_str().unwrap_or_default().to_string();
    let does = |k: &Value| match k["kind"].as_str() { Some("read") => "reads", Some("run") => "reads and starts runs", Some("server") => "the team's dashboard", _ if k["id"] == mine => "this computer", _ => "their computer" };
    let used = |k: &Value| k["last_ms"].as_u64().map_or("not used yet".to_string(), |at| format!("last used {}", ago_words(now_ms().saturating_sub(at))));
    let mut out = vec!["Its people's (`superci keys delete ID` ends one):".to_string()];
    out.extend(keys.iter().map(|k| { let whose = text(k, "person_name"); format!("{:<18} {}", text(k, "id"), [text(k, "name"), does(k).to_string(), whose, format!("until {}", day_of(k["until_ms"].as_u64().unwrap_or(0) / 1000)), used(k)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")) }));
    out
}

/// A key of a person's by its id, or by its name when one of them has it.
pub(super) fn key_named(keys: &[Value], typed: &str) -> Result<Option<Value>> {
    if let Some(k) = keys.iter().find(|k| k["id"] == typed) { return Ok(Some(k.clone())) }
    let named: Vec<&Value> = keys.iter().filter(|k| k["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(typed))).collect();
    match named.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some((*one).clone())),
        several => Err(Fail::Failed(format!("Several keys are called {typed}: say which id, of {}.", several.iter().filter_map(|k| k["id"].as_str()).collect::<Vec<_>>().join(", ")))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Args { Args::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>()).unwrap() }

    #[test]
    fn a_joined_ci_gets_a_workspace_of_its_own() {
        let root = std::env::temp_dir().join(format!("superci-join-{}", superci_core::crypto::random_id(8)));
        let at = "https://ci.acme.dev";
        let of = |id: &str| store::Store::under(&root, id);
        let kept = |at: &str| store::Kept { plane: Some(Plane::Given { url: at.into(), plane_id: "p".into(), label: "ci".into() }),
            joined: Some(store::Joined { at: at.into(), dashboard: None, id: "gh:1".into(), name: "Ann".into(), key: "superci_device_x".into(), until_ms: 0 }), ..Default::default() };
        let goes = |line: &str| goes_into(&root, at, &args(line));
        // Nothing kept yet: called as the CI is, or as where it is when that says nothing.
        assert_eq!(goes("join x"), Ok(None));
        assert_eq!((new_workspace(&root, "AcmeCI", at), new_workspace(&root, "SuperCI", at), new_workspace(&root, "SuperCI", "http://127.0.0.1:8977")), ("acmeci".to_string(), "ci-acme-dev".to_string(), "ci-127-0-0-1-8977".to_string()));
        // The only one, with nothing in it, is taken; one with a CI of its own is left alone, also when it is named.
        of("default").make().unwrap();
        assert_eq!(goes("join x"), Ok(Some("default".into())));
        of("default").write(&kept("https://other.dev")).unwrap();
        assert_eq!(goes("join x"), Ok(None));
        assert!(matches!(goes("join x --workspace=default"), Err(Fail::Failed(e)) if e.contains("another CI's")));
        assert_eq!(goes("join x --workspace=Team"), Ok(Some("team".into())));
        assert!(goes("join x --workspace=a_b").is_err());
        // Joined already: asked for again, there.
        of("acmeci").write(&kept(at)).unwrap();
        assert_eq!((goes("join x"), goes("join x --workspace=acmeci")), (Ok(Some("acmeci".into())), Ok(Some("acmeci".into()))));
        // (Another CI of the same name; and one left before, with nothing in it.)
        assert_eq!(new_workspace(&root, "AcmeCI", "https://two.dev"), "acmeci-2".to_string());
        of("acmeci").remove().unwrap();
        assert_eq!(new_workspace(&root, "AcmeCI", "https://two.dev"), "acmeci".to_string());
        assert_eq!(new_workspace(&root, "A very long name of a CI", at), "a-very-long-name-of-a-ci".to_string());
        of("a-very-long-name-of-a-ci").write(&kept(at)).unwrap();
        assert_eq!(new_workspace(&root, "A very long name of a CI", at), "a-very-long-name-of-a-2".to_string());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn people_and_keys_are_found_as_they_are_called() {
        let person = |id: &str, name: &str, login: &str| serde_json::from_value::<Person>(json!({ "id": id, "name": name, "login": login, "picture": "", "role": "viewer", "from": null, "owner": false, "by_hand": true, "added_ms": 1, "last_ms": 0 })).unwrap();
        let all = People { list: vec![person("gh:1", "Ann Smith", "ann"), person("gh:2", "Ben", "ben"), person("gl:gitlab.com:2", "Ben", "benny")], access: Default::default() };
        let id = |typed: &str| one(&all, typed).map(|p| p.id.clone());
        assert_eq!((id("gh:1"), id("@Ann"), id("ann smith"), id("benny")), (Ok("gh:1".into()), Ok("gh:1".into()), Ok("gh:1".into()), Ok("gl:gitlab.com:2".into())));
        // (One's login there and another's name: which of them is said, never guessed.)
        assert!(matches!(id("ben"), Err(Fail::Failed(e)) if e.ends_with("say whose id, of gh:2, gl:gitlab.com:2.")));
        assert!(matches!(id("cyd"), Err(Fail::Failed(e)) if e.starts_with("Nobody here is called cyd")));
        let keys = [json!({ "id": "aaaaaaaaaaaaaaaa", "name": "bot" }), json!({ "id": "bbbbbbbbbbbbbbbb", "name": "Bot" }), json!({ "id": "cccccccccccccccc", "name": "deploy" })];
        assert_eq!((key_named(&keys, "Deploy"), key_named(&keys, "aaaaaaaaaaaaaaaa"), key_named(&keys, "none")), (Ok(Some(keys[2].clone())), Ok(Some(keys[0].clone())), Ok(None)));
        assert!(matches!(key_named(&keys, "bot"), Err(Fail::Failed(e)) if e.ends_with("aaaaaaaaaaaaaaaa, bbbbbbbbbbbbbbbb.")));
        assert_eq!((role_of("Admin"), role_of("none")), (Ok(Some(Role::Admin)), Ok(None)));
        assert!(matches!(role_of("owner"), Err(Fail::Usage(_))));
    }

    #[test]
    fn whose_each_key_is_and_what_it_does_is_said() {
        assert!(keys_said(&[], "").is_empty());
        let key = |id: &str, kind: &str, whose: Value| json!({ "id": id, "name": kind, "kind": kind, "person_name": whose, "until_ms": 0, "last_ms": null });
        let said = keys_said(&[key("a", "read", json!("Ann")), key("b", "run", json!("Ann")), key("c", "server", Value::Null), key("d", "device", json!("Ann")), key("e", "device", json!("Ben"))], "d");
        for (n, says) in [(1, " · reads · Ann · until "), (2, " · reads and starts runs · Ann · until "), (3, " · the team's dashboard · until "), (4, " · this computer · Ann · until "), (5, " · their computer · Ben · until ")] { assert!(said[n].contains(says) && said[n].ends_with(" · not used yet"), "{said:?}") }
    }
}
