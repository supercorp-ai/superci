//! Signing in to a control plane on a server of somebody's own with GitHub, GitLab or Gitea (`superci_core::signin`): this
//! computer then works with it as that person, with what their role lets them do from one request to the next. What they
//! sign in with is set up by an Admin, on a page of its own.
use super::*;
use crate::store::SignedIn;
use std::sync::atomic::{AtomicBool, Ordering};
use superci_core::signin::{self, Application, Not, With};

/// What a control plane lets people sign in with, and where that is.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Way { pub with: With, pub at: String }

impl Way {
    /// What it is called on a button: where it is too, where there is more than one such place.
    pub fn called(&self) -> String {
        match self.at.as_str() { "github.com" | "gitlab.com" | "" => self.with.called().to_string(), at => format!("{} ({at})", self.with.called()) }
    }
}

/// What there is to sign in with at that address. None: nothing was set up, or it is from before there was any.
pub(crate) fn ways(at: &str) -> Result<Vec<Way>> {
    let (_, v) = joined::asks(at, "/signin", None)?;
    Ok(v["ways"].as_array().into_iter().flatten().filter_map(|w| Some(Way { with: With::of(w["with"].as_str()?)?, at: w["at"].as_str().unwrap_or_default().to_string() })).collect())
}

/// Somebody on their way to sign in, from this computer.
#[derive(Clone)]
pub(crate) struct Going { at: String, with: With, state: String, verifier: String }

impl Going {
    pub fn to(at: &str, with: With) -> Going { Going { at: at.to_string(), with, state: signin::verifier(), verifier: signin::verifier() } }
    /// What their browser opens. `port`: where this computer listens for it to come back.
    pub fn link(&self, port: u16) -> String {
        signin::link(&format!("{}/signin/{}", self.at, self.with.word()), &[("port", &port.to_string()), ("state", &self.state), ("challenge", &signin::challenge(&self.verifier))])
    }
    pub fn is(&self, state: &str) -> bool { safe_eq(state.as_bytes(), self.state.as_bytes()) }
    pub fn with(&self) -> &'static str { self.with.called() }

    /// They are back, with this: their key, or why there is none.
    pub fn ends(&self, error: &str, code: &str) -> Result<SignedIn> {
        if !error.is_empty() { return Err(error.chars().take(300).collect()) }
        let here = Some(computer_name()).filter(|n| !n.is_empty()).unwrap_or_else(|| "A computer".into());
        let (status, v) = joined::asks(&self.at, "/signin/key", Some(&serde_json::json!({ "code": code, "verifier": self.verifier, "name": here })))?;
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
        let (Some(key), Some(role), 200) = (v["key"].as_str(), v["person"]["role"].as_str().and_then(superci_core::people::Role::of), status) else {
            return Err(v["error"].as_str().map_or_else(|| format!("The control plane at {} answered {status}.", self.at), |e| format!("{}.", e.trim_end_matches('.'))))
        };
        Ok(SignedIn { at: self.at.clone(), with: self.with.word().into(), id: text(&v["person"]["id"]), name: text(&v["person"]["name"]), picture: text(&v["person"]["picture"]), role, key: key.into(), until_ms: v["until_ms"].as_u64().unwrap_or(0) })
    }
}

/// How long a command waits for a browser to come back.
pub(crate) const COMES_BACK: Duration = Duration::from_secs(600);

/// Listens on this computer until its browser brought what a command waits for. `opens`: told where it listens; `answer`: a
/// request's address, answered, and what it brought where it was that.
pub(crate) fn listens<T: Send + 'static>(within: Duration, opens: impl FnOnce(u16) -> Result<()>, answer: impl Fn(&url::Url) -> (Response, Option<T>) + Send + Sync + 'static) -> Result<T> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.set_nonblocking(true).map(|()| l)).map_err(|e| format!("This computer does not let a program listen on it ({e})."))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let (brings, brought) = std::sync::mpsc::channel();
    let (over, answer) = (Arc::new(AtomicBool::new(false)), Arc::new(answer));
    let ends = over.clone();
    thread::spawn(move || while !ends.load(Ordering::Relaxed) {
        let Ok((mut stream, _)) = listener.accept() else { thread::sleep(Duration::from_millis(40)); continue };
        // (One connection a browser keeps in hand holds up none of the others.)
        let (answer, brings) = (answer.clone(), brings.clone());
        thread::spawn(move || {
            let _ = stream.set_nonblocking(false);
            let superci_core::wire::Came::Asked(a) = superci_core::wire::read(&mut stream, Duration::from_secs(10), |_| Some(65_536)) else { return };
            let (r, came) = match a.url() { Some(u) => answer(&u), None => (Response::text(400, "That is no path here."), None) };
            superci_core::wire::write(&mut stream, &r, a.method == "HEAD");
            if let Some(c) = came { let _ = brings.send(c); }
        });
    });
    let came = opens(port).and_then(|()| brought.recv_timeout(within).map_err(|_| "Nobody came back from the browser in time. Run it again.".to_string()));
    over.store(true, Ordering::Relaxed);
    came
}

/// What a page a browser came back to this computer with says, and no more: it is done with.
pub(crate) fn done_page(heading: &str, text: &str) -> Response { superci_core::page::message_with(200, heading, &esc(text), "") }
/// What an address brought, by name.
pub(crate) fn brought(u: &url::Url, k: &str) -> String { u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned()).unwrap_or_default() }

/// Signs in with a browser, from a terminal: who they are to that control plane, with their key.
pub(crate) fn in_browser(going: Going, opens: impl FnOnce(&str)) -> Result<SignedIn> {
    let (back, its) = (going.clone(), going);
    listens(COMES_BACK, move |port| { opens(&its.link(port)); Ok(()) }, move |u| {
        if u.path() != signin::BACK || !back.is(&brought(u, "state")) { return (Response::text(404, "Nothing is here."), None) }
        let came = back.ends(&brought(u, "error"), &brought(u, "code"));
        (match &came { Ok(p) => done_page(&format!("Signed in as {}", p.name), "Go back to your terminal: this tab can be closed."), Err(e) => done_page("You are not signed in", e) }, Some(came))
    })?
}

/// Has an App made at GitHub for people to sign in with, from a terminal: the browser makes it, and comes back here with it.
pub(crate) fn makes_app(d: &mut Dashboard, login: &str, host: &str, opens: impl FnOnce(&str)) -> Result<()> {
    // (The page that has GitHub make it: at an address only that browser is given.)
    let (page, at) = (Arc::new(Mutex::new(None::<(Response, Making)>)), format!("/{}", random_token(18)));
    let (its, of) = (page.clone(), at.clone());
    let (making, code) = listens(COMES_BACK, |port| {
        *lock(&page) = Some(d.makes_sign_in_app(login, host, &format!("http://127.0.0.1:{port}/github/callback"))?);
        opens(&format!("http://127.0.0.1:{port}{at}"));
        Ok(())
    }, move |u| {
        let held = lock(&its);
        match held.as_ref() {
            Some((page, _)) if u.path() == of => (page.clone(), None),
            Some((_, making)) if u.path() == "/github/callback" && making.is(&brought(u, "state")) => (done_page("The App is made", "Go back to your terminal: this tab can be closed."), Some((making.clone(), brought(u, "code")))),
            _ => (Response::text(404, "Nothing is here."), None),
        }
    })?;
    d.made_sign_in_app(&making, &code)
}

/// What it says is set up to sign in with, as its settings have it.
pub(crate) fn set_up(v: &PlaneView) -> Vec<(With, String, String)> {
    let text = |a: &serde_json::Value, k: &str| a[k].as_str().unwrap_or_default().to_string();
    v.status.as_ref().and_then(|s| s["sign_ins"].as_array()).into_iter().flatten().filter_map(|a| Some((With::of(a["with"].as_str()?)?, text(a, "at"), text(a, "slug")))).collect()
}
/// By their words (`github`).
pub(super) fn words_of(v: &PlaneView) -> Vec<&'static str> { set_up(v).into_iter().map(|(w, ..)| w.word()).collect() }

/// Somebody by their name there, before they have signed in: where `with` is what people sign in to this control plane with.
pub(super) fn person(v: &serde_json::Value, with: &str, login: &str) -> Option<Result<crate::people::Found>> {
    let at = v["sign_ins"].as_array()?.iter().find(|a| a["with"] == with)?["at"].as_str()?;
    let (api, place) = match With::of(with)? {
        With::GitHub => (github::api_base(Some(at).filter(|h| *h != "github.com")), at),
        With::GitLab => (format!("https://{at}/api/v4"), at),
        With::Gitea => (format!("{at}/api/v1"), signin::place_of(at)),
    };
    Some(crate::people::find(with, &api, place, login, None))
}

impl SignedIn {
    /// As whoever asks for a page or a change (see `asking`).
    pub(crate) fn asks(&self) -> asking::Person { asking::Person { id: self.id.clone(), name: self.name.clone(), picture: self.picture.clone(), role: self.role } }
}

impl Dashboard {
    /// Who works here with the control plane at that address, where they signed in to it.
    pub(crate) fn person_at(&self, url: &str) -> Option<&SignedIn> { self.person.as_ref().filter(|p| p.at == url) }
    /// The address of the one this workspace looks after first, as it keeps it.
    pub(crate) fn at_first(&self) -> Option<&str> { self.planes.get(self.selected).map(|p| p.url()) }
    pub(crate) fn person(&self) -> Option<&SignedIn> { self.person.as_ref() }
    /// What they may not do here by their role, told before anything of it is done.
    pub(super) fn may_do(&mut self, path: &str) -> Result<()> {
        let needs = asking::needs("POST", path);
        let Some(at) = self.plane().ok().map(|p| p.url().to_string()) else { return Ok(()) };
        let may = |d: &Dashboard| d.person_at(&at).is_none_or(|p| p.role >= needs);
        // (An Admin may have given them another since.)
        if !may(self) { self.reads_role() }
        if may(self) { Ok(()) } else { Err(format!("{}.", asking::only(needs))) }
    }

    /// Asks the control plane what they may do there now.
    pub(super) fn reads_role(&mut self) { if let Ok(p) = self.plane() { let v = view::plane_view(&p, Some(&self.status_key)); self.notes_person(&v); } }

    /// A move takes what a control plane keeps, keys too: not as one of its people.
    pub(super) fn person_moves(&self, to: &Plane) -> Option<String> {
        let at = self.person_at(to.url()).or_else(|| self.person_at(self.plane().ok()?.url()))?.at.clone();
        Some(format!("A CI is moved from a computer let in with a code, not as somebody who signed in: `{}` on the server prints one, and `superci join {at} --code=CODE` takes it.", server_plane::CODE))
    }

    /// Works with it as them, from what the folder keeps: that control plane is asked with their key, and any other of this
    /// workspace with its folder's.
    pub(super) fn works_as(&mut self, person: Option<SignedIn>) {
        self.status_key.has_its_own(person.as_ref().map(|p| (p.key.clone(), p.at.clone())));
        self.person = person;
        self.person_is_keyed();
    }
    /// (It has their key: none of its folder's is handed to it.)
    pub(super) fn person_is_keyed(&mut self) {
        let its: Vec<String> = self.planes.iter().filter(|p| self.person_at(p.url()).is_some()).map(|p| p.plane_id().to_string()).collect();
        self.keyed.extend(its);
    }

    /// Whether somebody can sign in to the control plane there from this workspace.
    pub(crate) fn may_sign_in(&self, at: &str) -> Result<Plane> {
        if let Some(p) = self.person.as_ref().filter(|p| p.at != at) { return Err(format!("{} is signed in at {} in this workspace. The one at {at} goes in a workspace of its own: `superci join {at} --workspace=NAME`. Nothing was done.", p.name, p.at)) }
        let plane = self.may_take(at, "")?;
        if self.let_in_by_code(&plane) { return Err(format!("This computer looks after the control plane at {at} already, let in with a code.")) }
        Ok(plane)
    }
    /// Whether it takes this computer's own key, as it says now.
    pub(crate) fn let_in_by_code(&self, plane: &Plane) -> bool {
        self.person_at(plane.url()).is_none() && self.planes.iter().any(|p| p.plane_id() == plane.plane_id()) && server_plane::takes(plane.url(), &self.status_key.folder) == Some(true)
    }

    /// Somebody signed in to the control plane at that address: this workspace works with it as them from now on.
    pub(crate) fn signs_in(&mut self, person: SignedIn) -> Result<Plane> {
        let at = person.at.clone();
        let taken = self.may_sign_in(&at);
        // (Nobody works with it with that key then.)
        let plane = match taken { Ok(p) => p, Err(e) => { joined::end_key(&Plane::Given { url: at, plane_id: String::new(), label: String::new() }, &person.key); return Err(e) } };
        let before = self.person.replace(person.clone()).map(|p| p.key);
        self.works_as(Some(person));
        self.takes(&plane);
        self.keep();
        // (Signed in again: the key it had until now is over.)
        if let Some(key) = before { joined::end_key(&plane, &key); }
        Ok(plane)
    }

    /// Signed out of it: their key ends there, and is gone here.
    pub(super) fn leaves_person(&mut self) -> Option<String> {
        let p = self.person.take()?;
        self.works_as(None);
        let plane = self.planes.iter().find(|x| x.url() == p.at).cloned()?;
        self.keyed.remove(plane.plane_id());
        Some(if joined::end_key(&plane, &p.key) { format!("The control plane ({}) no longer takes this computer's key.", plane.place()) } else { format!("The control plane ({}) still takes this computer's key; it ends by itself by {}.", plane.place(), day(p.until_ms / 1000)) })
    }

    /// What they may do there as it says now: an Admin may have changed it since.
    pub(super) fn notes_person(&mut self, v: &PlaneView) {
        let Some(you) = v.status.as_ref().map(|s| &s["you"]) else { return };
        let Some(p) = self.person.as_mut().filter(|p| p.at == v.plane.url() && you["id"] == p.id.as_str()) else { return };
        if let Some(role) = you["role"].as_str().and_then(superci_core::people::Role::of) { p.role = role }
        if let Some(name) = you["name"].as_str().filter(|n| !n.is_empty()) { p.name = name.to_string() }
    }

    /// An address given without a code: on to what people sign in with there.
    pub(super) fn goes_to_sign_in(&mut self, at: &str, with: &str) -> Result<Response> {
        self.may_sign_in(at)?;
        let ways = ways(at)?;
        let one = ways.iter().find(|w| w.with.word() == with).or(match ways.as_slice() { [only] if with.is_empty() => Some(only), _ => None });
        if let Some(w) = one {
            let going = Going::to(at, w.with);
            let link = going.link(self.port());
            self.signing = Some(going);
            return Ok(Response::redirect(&link))
        }
        if ways.is_empty() { return Err(format!("Nobody signs in there yet. The first computer comes in with a code: its log shows one as it first starts, and `{}` prints another.", server_plane::CODE)) }
        let rows: String = ways.iter().map(|w| format!(r#"<form method="post" action="/plane/signin"><input type="hidden" name="at" value="{}"><input type="hidden" name="with" value="{}"><button class="pick">{}<span><strong>{}</strong></span><span class="pick-end">{}</span></button></form>"#, esc(at), w.with.word(), crate::logos::logo(w.with.word(), 36), esc(&w.called()), superci_core::icons::icon("CaretRight", false))).collect();
        Ok(Dashboard::framed("Sign in", "planes", &format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=server">{}Your own server</a></div><div class="bar"><h1 class="page-title">Sign in to {}</h1></div><div class="picks page">{rows}</div>"#, superci_core::icons::icon("ArrowLeft", false), esc(&joined::place(at)))))
    }

    // ---- What people sign in with, set up

    /// Settings' Access: how other computers come in to a control plane on a server.
    pub(super) fn sign_ins_card(&self, v: &PlaneView) -> String {
        if !matches!(v.plane, Plane::Server { .. }) || v.status.as_ref().is_none_or(|s| !s["sign_ins"].is_array()) || !asking::may(superci_core::people::Role::Admin) { return String::new() }
        let (ways, key) = (set_up(v), superci_core::icons::icon("SignIn", false));
        let (says, button) = if ways.is_empty() { ("Its people sign in, and no code is needed".to_string(), "Set up") } else { (ways.iter().map(|(w, at, _)| Way { with: *w, at: signin::place_of(at).to_string() }.called()).collect::<Vec<_>>().join(", "), "Change") };
        format!(r#"<div class="list-head set-head sub"><h2>Signing in from other computers</h2></div><div class="set-rows">{}</div>"#, people_view::row(&key, if ways.is_empty() { "With GitHub, GitLab or Gitea" } else { "People sign in with" }, &esc(&says), &format!(r#"<a class="button secondary sm" href="/?p=signin">{button}</a>"#)))
    }

    /// The page it is set up on.
    pub(super) fn sign_ins_page(&self, v: &PlaneView) -> String {
        let (ways, at, arrow) = (set_up(v), v.plane.url(), superci_core::icons::icon("ArrowLeft", false));
        let has = |w: With| ways.iter().any(|(x, ..)| *x == w);
        let rows: String = ways.iter().map(|(w, place, slug)| {
            let says = if slug.is_empty() { signin::place_of(place).to_string() } else { format!("{place}, through the App {slug}") };
            people_view::row(&crate::logos::bare(w.word(), 18), w.called(), &esc(&says), &format!(r#"<form method="post" action="/signins/remove" onsubmit="return confirm('Remove {0}? Who signed in with it stays in, and nobody signs in with it any more.')"><input type="hidden" name="with" value="{1}"><button class="button secondary sm">Remove</button></form>"#, w.called(), w.word()))
        }).collect();
        // (Nobody comes in by signing in alone: an Admin has added them.)
        let nobody = !ways.is_empty() && !people_view::of(&v.plane, &self.status_key).is_some_and(|p| p.list.iter().any(|p| p.role.is_some()));
        let next = if ways.is_empty() { String::new() } else {
            let first = if nobody { r#"<p class="note">Nobody can sign in yet: add yourself as an Admin, then whoever else works on this CI.</p><div class="limit-do"><a class="button primary" href="/?p=settings&tab=access">Add people</a></div>"# } else { "" };
            format!(r#"<div class="set-rows">{rows}</div>{first}<p class="note">On another computer, this opens the browser to sign in:</p>{}"#, people_view::command(&format!("npx @superci/cli join {at}")))
        };
        let back = people_view::as_it_is(&format!("{at}{}", signin::DONE));
        let opened = |with: With, says: &str, body: &str| format!(r#"<details class="pick-more" name="way"><summary class="pick">{}<span><strong>{}</strong><small>{says}</small></span><span class="pick-end">{}</span></summary><div class="pick-body">{body}</div></details>"#, crate::logos::logo(with.word(), 36), with.called(), superci_core::icons::icon("CaretRight", false));
        let typed = r#"required autocomplete="off" spellcheck="false" autocapitalize="none""#;
        let application = |with: With, place: &str| format!(r#"{back}<form method="post" action="/signins/put" class="secret-form"><input type="hidden" name="with" value="{}"><label>Where it is{place}</label><label>{}<input type="text" name="client_id" {typed} maxlength="200"></label><label>{}<input type="password" name="client_secret" {typed} maxlength="400"></label><div class="limit-do"><button class="button primary">Add {}</button></div></form>"#,
            with.word(), if with == With::Gitea { "Client ID" } else { "Application ID" }, if with == With::Gitea { "Client secret" } else { "Secret" }, with.called());
        let st = v.status.clone().unwrap_or_default();
        let mut more = String::new();
        if !has(With::GitHub) {
            more.push_str(&opened(With::GitHub, "An App of its own, which only reads who signs in", &format!(r#"<form method="post" action="/signins/github" class="secret-form"><label>Your organization on GitHub<input type="text" name="login" value="{}" {typed} maxlength="39" placeholder="acme"></label><details><summary>It is on a GitHub of your own</summary><label>Where it is<input type="text" name="host" value="{}" autocomplete="off" spellcheck="false" autocapitalize="none" maxlength="200" placeholder="https://github.acme.dev"></label></details><div class="limit-do"><button class="button primary">Create it on GitHub</button></div></form>"#,
                esc(st["app"]["owner"].as_str().unwrap_or_default()), esc(&st["app"]["host"].as_str().map(|h| format!("https://{h}")).unwrap_or_default()))))
        }
        if !has(With::GitLab) {
            let its = st["gitlabs"][0]["url"].as_str().map_or("gitlab.com".to_string(), |u| signin::place_of(u).to_string());
            more.push_str(&opened(With::GitLab, "An application you add there", &format!(r#"<ol class="note"><li>On GitLab, open your group's Settings › Applications (or your own Preferences › Applications).</li><li>Add one named SuperCI, with the scopes <code>openid</code> and <code>profile</code>, Confidential, and this redirect URI:</li></ol>{}"#, application(With::GitLab, &format!(r#"<input type="text" name="at" value="{}" {typed} maxlength="200">"#, esc(&its))))))
        }
        if !has(With::Gitea) {
            let its = st["giteas"][0]["url"].as_str().unwrap_or_default();
            more.push_str(&opened(With::Gitea, "An application you add there", &format!(r#"<ol class="note"><li>On Gitea, open your organization's Settings › Applications (or your own).</li><li>Create an OAuth2 application named SuperCI, leave Confidential Client on, and give it this redirect URI:</li></ol>{}"#, application(With::Gitea, &format!(r#"<input type="text" name="at" value="{}" {typed} maxlength="200" placeholder="https://git.acme.dev">"#, esc(its))))))
        }
        if !more.is_empty() { more = format!(r#"<div class="picks set-ways">{more}</div>"#) }
        format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=settings&tab=access">{arrow}Access</a></div><div class="bar"><h1 class="page-title">Signing in from other computers</h1></div><p class="lede">{}</p><section class="card">{next}{more}</section>"#,
            if ways.is_empty() { "What its people sign in with. It says who they are; what they may do is said in Access." } else { "Whoever is among the CI's people signs in, with what their role lets them do." })
    }

    /// An application made by hand, once its place says it knows it.
    pub(super) fn puts_sign_in(&mut self, with: &str, at: &str, client_id: &str, client_secret: &str) -> Result<()> {
        let with = With::of(with).filter(|w| *w != With::GitHub).ok_or("Say what it is made at: gitlab or gitea")?;
        let at = match with { With::Gitea => superci_core::gitea::address(at).unwrap_or_default(), _ => at.trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase() };
        let a = Application { with, at, client_id: client_id.trim().into(), client_secret: client_secret.trim().into(), ..Default::default() };
        if a.client_id.is_empty() || a.client_secret.is_empty() { return Err(format!("The application's ID and its secret are both on its page on {}.", with.called())) }
        if !a.good() { return Err(format!("Say where your {} is, as {}.", with.called(), if with == With::Gitea { "https://git.acme.dev" } else { "gitlab.com, or gitlab.acme.dev" })) }
        let plane = self.keeps_sign_ins()?;
        futures::executor::block_on(a.is_known(&aws::Blocking::new(), &format!("{}{}", plane.url(), signin::DONE)))?;
        self.keeps_application(&plane, &a)
    }

    /// The control plane in use, where people may sign in to it.
    fn keeps_sign_ins(&self) -> Result<Plane> {
        let plane = self.plane()?;
        if !matches!(plane, Plane::Server { .. }) { return Err("People sign in so to a control plane on a server of your own. For one in a cloud, `superci server` gives your team a dashboard they sign in to.".into()) }
        match status_soon(plane.url(), &self.status_key) {
            Some(s) if s["sign_ins"].is_array() => Ok(plane),
            Some(_) => Err("The control plane is from before people signed in to it. Update it first.".into()),
            None => Err("The control plane did not answer: try again in a few seconds.".into()),
        }
    }
    fn keeps_application(&mut self, plane: &Plane, a: &Application) -> Result<()> {
        self.put_secret(plane, a.with.setting(), &serde_json::json!({ "at": a.at, "slug": a.slug, "client_id": a.client_id, "client_secret": a.client_secret }).to_string())?;
        let (with, id) = (a.with.word(), a.at.clone());
        wait_for(plane.url(), &self.status_key, move |s| s["sign_ins"].as_array().is_some_and(|l| l.iter().any(|x| x["with"] == with && x["at"] == id.as_str())));
        self.views = None;
        Ok(())
    }
    pub(super) fn ends_sign_in(&mut self, with: &str) -> Result<()> {
        let with = With::of(with).ok_or("Say which: github, gitlab or gitea")?;
        let plane = self.keeps_sign_ins()?;
        self.drop_secret(&plane, with.setting())?;
        wait_for(plane.url(), &self.status_key, move |s| !s["sign_ins"].as_array().is_some_and(|l| l.iter().any(|x| x["with"] == with.word())));
        self.views = None;
        Ok(())
    }

    /// The App people sign in with at GitHub, begun: the page that has GitHub make it, and what it comes back with. `back`:
    /// where GitHub sends the browser with it.
    pub(crate) fn makes_sign_in_app(&mut self, login: &str, host: &str, back: &str) -> Result<(Response, Making)> {
        let login = login.trim().trim_start_matches('@');
        if !github::valid_login(login) { return Err("Say your organization as GitHub's addresses have it: acme".into()) }
        let host = github::host_of(host)?;
        let plane = self.keeps_sign_ins()?;
        let owner = github_owner(host.as_deref(), login)?;
        let state = random_token(18);
        let manifest = signin::manifest(plane.url(), &self.is_called(), &owner, back, &format!("{}{}", plane.url(), signin::DONE), false);
        Ok((manifest_form(&manifest_target(host.as_deref(), &owner, &state), &manifest), Making { state, host, plane: plane.plane_id().to_string() }))
    }
    /// And made: kept in the control plane, and nowhere on this computer.
    pub(crate) fn made_sign_in_app(&mut self, making: &Making, code: &str) -> Result<()> {
        if let Some(i) = self.planes.iter().position(|p| p.plane_id() == making.plane) { self.select(i) }
        let plane = self.keeps_sign_ins().map_err(|e| format!("{e} The App was made on GitHub and is not kept: delete it there and start again."))?;
        let said = |e: Not| match e { Not::Said(e) | Not::Busy(e) => e, Not::Ended => "GitHub came back with no App.".into() };
        let v = futures::executor::block_on(signin::made(&aws::Blocking::new(), making.host.as_deref(), code)).map_err(said)?;
        let of = |k: &str| signin::said_of(&v, k).map_err(said);
        let a = Application { with: With::GitHub, at: making.host.clone().unwrap_or_else(|| "github.com".into()), slug: of("slug")?, client_id: of("client_id")?, client_secret: of("client_secret")? };
        self.keeps_application(&plane, &a)
    }
}

/// An App being made at GitHub for people to sign in with.
#[derive(Clone)]
pub(crate) struct Making { state: String, host: Option<String>, plane: String }
impl Making { pub fn is(&self, state: &str) -> bool { safe_eq(state.as_bytes(), self.state.as_bytes()) } }
