//! The dashboard for whoever serves it to others: a program that draws a CI's pages for each person who asks (a team's own
//! server, or one that serves many CIs). Its pages, buttons and words are the ones on a computer. What of them goes by
//! where they are served is `place`, what they run on is `host`, and who asks is `asking`.
use super::*;

/// What a dashboard is made of by a program that keeps no folder for it: everything it would otherwise have found out.
#[derive(Default)]
pub struct Given {
    /// What it asks its control plane with, and which that is.
    pub key: String,
    pub plane: Option<Plane>,
    /// What the CI is called, and its picture (a `data:` address), as far as known.
    pub name: String,
    pub picture: String,
    /// The clouds' sign-ins, the AWS account in hand first.
    pub aws: Vec<aws::Session>,
    pub modal: Option<modal::Session>,
    pub cloudflare: Option<cloudflare::Session>,
    pub cloudflare_accounts: Vec<(String, String)>,
}

impl Dashboard {
    /// One that keeps nothing: what is given is all there is, and no cloud is looked through for more.
    pub fn given(g: Given) -> Dashboard {
        let mut d = Dashboard::new();
        d.status_key = Asks::of(g.key);
        d.planes = g.plane.into_iter().collect();
        d.kept_plane = d.planes.first().cloned();
        let its = d.planes.iter().map(|p| p.plane_id().to_string()).collect::<Vec<_>>();
        d.keyed.extend(its.iter().cloned());
        // (No computer to tell it of.)
        d.hello_sent.extend(its);
        (d.looked_cf, d.looked_aws, d.looked_modal) = (true, true, true);
        let mut accounts = g.aws.into_iter();
        d.aws = accounts.next();
        d.aws_others = accounts.collect();
        (d.modal, d.cf, d.cf_accounts) = (g.modal, g.cloudflare, g.cloudflare_accounts);
        (d.about.name, d.about.picture) = (g.name, g.picture);
        // (Whoever gives it has its picture: GitHub is not asked for one.)
        d.picture_asked_ms = now_ms();
        d
    }

    /// The same workspace for one more person who looks at it (`who`, as `superci_core::people` knows them): its folder,
    /// its sign-ins, what was found in the clouds, and what is under way or was measured for all of them (a setup, an
    /// update, a move, the clouds' bills). What its control plane says is asked anew as that person: what they are
    /// shown is never what another was.
    pub fn beside(&self, who: &str) -> Dashboard {
        let mut d = Dashboard::signed_in(self.store.clone());
        (d.key, d.base, d.named) = (self.key.clone(), self.base.clone(), self.named.clone());
        (d.status_key, d.status_secret) = (self.status_key.clone(), self.status_secret.clone());
        d.status_key.asks_for(Some(who));
        (d.keyed, d.deleted, d.hello_sent, d.owners_written) = (self.keyed.clone(), self.deleted.clone(), self.hello_sent.clone(), self.owners_written.clone());
        (d.planes, d.selected, d.kept_plane, d.preloaded) = (self.planes.clone(), self.selected, self.kept_plane.clone(), self.preloaded.clone());
        (d.found, d.found_about) = (self.found.clone(), self.found_about.clone());
        (d.looked_cf, d.looked_aws, d.looked_modal, d.cf_accounts) = (self.looked_cf, self.looked_aws, self.looked_modal, self.cf_accounts.clone());
        (d.about, d.picture_owner, d.picture_asked_ms) = (self.about.clone(), self.picture_owner.clone(), self.picture_asked_ms);
        (d.deploying, d.deployed, d.deployed_to) = (self.deploying.clone(), self.deployed.clone(), self.deployed_to.clone());
        (d.moving, d.updating, d.aws_missing, d.measured) = (self.moving.clone(), self.updating.clone(), self.aws_missing.clone(), self.measured.clone());
        d.kept_as = serde_json::to_string(&d.kept()).unwrap_or_default();
        d
    }

    /// Served at an address of its own (what comes back from GitHub comes back there), as the one workspace there is.
    pub fn served_at(&mut self, at: &str) { (self.base, self.named) = (at.to_string(), String::new()) }

    /// What the CI is called, as far as it said.
    pub fn is_called(&self) -> String { self.about.name.clone() }

    /// Asks one control plane with a key it made for this dashboard (`superci_core::people::Kind::Server`: the key, and
    /// the address it is for), in place of its folder's. None: with its folder's again.
    pub fn asks_with(&mut self, own: Option<(String, String)>) { self.status_key.has_its_own(own) }
}

/// What a team's server does with the dashboards it has: one for itself, one for each person.
#[cfg(feature = "computer")]
impl Dashboard {
    /// Its folder.
    pub(crate) fn keeps_in(&self) -> Option<Store> { self.store.clone() }

    /// The control plane it looks after (once a move ended, the one it went to), and its folder's key to that. None: none
    /// yet.
    pub(crate) fn looks_after(&mut self) -> Option<(Plane, String)> {
        self.take_in();
        let to = lock(&self.moving).as_ref().filter(|m| matches!(m.result, Some(Ok(_)))).map(|m| m.to.clone());
        if let Some(i) = to.and_then(|to| self.planes.iter().position(|p| p.plane_id() == to)) { self.selected = i }
        self.planes.get(self.selected).map(|p| (p.clone(), self.status_key.folder.clone()))
    }

    /// What it has now (see `Has`), with what was changed in its folder meanwhile.
    pub(crate) fn has(&mut self) -> Has {
        self.take_in();
        Has { planes: self.planes.iter().enumerate().map(|(i, p)| format!("{}{} {} {}\n", if i == self.selected { "*" } else { "" }, p.plane_id(), p.url(), p.place())).collect() }
    }

    /// Whether a control plane was deleted from here.
    pub(crate) fn has_deleted(&self, plane_id: &str) -> bool { self.deleted.contains(plane_id) }
    #[cfg(test)]
    pub(crate) fn deletes(&mut self, plane_id: &str) { self.deleted.insert(plane_id.into()); self.planes.clear(); }

    /// The control planes this one has and `first`, the server's own, has: the same from here on. Whichever changed since
    /// they last were (`stepped`) is right: a change on this one that `first` was not told of is no older than what it has.
    pub(crate) fn in_step_with(&mut self, first: &mut Dashboard) {
        self.deleted.extend(first.deleted.iter().cloned());
        first.deleted.clone_from(&self.deleted);
        let (mine, theirs) = (self.has().planes, first.has().planes);
        if self.stepped.as_ref().is_some_and(|was| *was == theirs && *was != mine) { first.has_planes(self) } else { self.has_planes(first) }
        self.stepped = Some(self.has().planes);
        self.drop_deleted();
        first.drop_deleted();
    }

    /// The control planes there are now, where another's dashboard of the same workspace set one up, moved or deleted one.
    fn has_planes(&mut self, of: &Dashboard) {
        let same = |a: &[Plane], b: &[Plane]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.plane_id() == b.plane_id() && a.url() == b.url() && a.place() == b.place());
        if same(&self.planes, &of.planes) && self.selected == of.selected { return }
        (self.planes, self.selected, self.kept_plane, self.views) = (of.planes.clone(), of.selected, of.kept_plane.clone(), None);
        (self.keyed, self.deleted) = (of.keyed.clone(), of.deleted.clone());
    }

    /// The control plane that runs in this server, as it is now: known from here on, and no other on it. (Made or deleted
    /// by a command meanwhile; or at another address than it was, where it is handed its key anew.)
    pub(crate) fn runs_here(&mut self, here: Option<Plane>) {
        self.take_in();
        let on_it = |p: &Plane| matches!(p, Plane::Server { .. });
        if self.planes.iter().filter(|p| on_it(p)).eq(here.iter()) { return }
        let used = self.planes.get(self.selected).map(|p| p.plane_id().to_string());
        let at = self.planes.iter().position(on_it).unwrap_or(self.planes.len());
        for was in self.planes.extract_if(.., |p| on_it(p)) { self.keyed.remove(was.plane_id()); }
        if let Some(p) = &here { self.planes.insert(at.min(self.planes.len()), p.clone()) }
        self.selected = used.and_then(|id| self.planes.iter().position(|p| p.plane_id() == id)).unwrap_or(0);
        self.kept_plane = self.planes.get(self.selected).cloned();
        self.views = None;
        self.keep();
        self.key_planes();
    }

    /// One it is told of by its address and key alone.
    pub(crate) fn looks_after_given(&mut self, plane: Plane) { if self.planes.is_empty() { self.keyed.insert(plane.plane_id().to_string()); self.kept_plane = Some(plane.clone()); self.planes = vec![plane]; self.views = None } }
}

/// The control planes a dashboard knows, in one word to compare: to see whether a press changed them.
#[cfg(feature = "computer")]
#[derive(Clone, PartialEq, Default)]
pub(crate) struct Has { pub planes: String }

impl Req {
    /// One as whoever serves the dashboard was asked it: its path without what the pages' addresses begin with.
    pub fn new(method: &str, path: &str, query: Vec<(String, String)>, body: Vec<u8>) -> Req {
        Req { method: method.into(), path: path.into(), query, cookie: None, last: None, body, host: String::new(), origin: None, fetch_site: None }
    }
}

/// A workspace's dashboard, as those who ask for its pages reach it.
#[derive(Clone)]
pub struct Board { name: String, of: Arc<Mutex<Dashboard>> }

impl Board {
    pub fn new(d: Dashboard) -> Board { Board { name: d.named.clone(), of: Arc::new(Mutex::new(d)) } }

    /// See `Dashboard::beside`.
    pub fn beside(&self, who: &str) -> Board { Board::new(lock(&self.of).beside(who)) }

    /// Draws something of this workspace's for whoever asks: what their pages last picked, what its frame says, and what
    /// they may do are theirs meanwhile.
    fn draws<T>(&self, who: Option<asking::Person>, what: impl FnOnce() -> T) -> T {
        HERE.with(|h| *h.borrow_mut() = format!("{}|{}", self.name, who.as_ref().map(|p| p.id.as_str()).unwrap_or_default()));
        // (A frame says what the CI is called before its control plane was asked; once it was, as that said.)
        if lock(called()).is_empty() { if let Ok(d) = self.of.try_lock() { lock(called()).clone_from(&d.about.name); lock(pictured()).clone_from(&d.about.picture) } }
        asking::by(who, what)
    }

    /// One request, answered as whoever asks may be (none: as whoever looks after it). What was refused says so on its
    /// page, and in plain words in `x-superci-said` (percent-encoded; its heading, then its text on the next line).
    pub fn answer(&self, who: Option<asking::Person>, req: &Req) -> Response {
        SAID.with(|s| s.borrow_mut().take());
        let mut r = self.draws(who, || respond_in(&self.of, req));
        if let Some((_, heading, text)) = SAID.with(|s| s.borrow_mut().take()).filter(|_| r.status >= 400) {
            r.headers.push(("x-superci-said".into(), url::form_urlencoded::byte_serialize(format!("{heading}\n{}", said_in_terminal(&text)).as_bytes()).collect()));
        }
        placed(r)
    }

    /// A page of whoever serves this one, in this workspace's frame: under which of its sections it is, and its HTML, put
    /// in as it is written (its addresses are whole; only the frame's own are written anew for where this is served).
    pub fn framed(&self, who: Option<asking::Person>, title: &str, section: &str, html: &str) -> Response {
        const THEIRS: &str = "<!--theirs-->";
        let mut r = placed(self.draws(who, || Dashboard::framed(title, section, THEIRS)));
        r.body = r.body_text().replacen(THEIRS, html, 1).into_bytes();
        r
    }
}

#[cfg(feature = "computer")]
impl Board {
    /// Something of its dashboard's, for a moment; and the same only if nothing else is being done with it.
    pub(crate) fn with<T>(&self, what: impl FnOnce(&mut Dashboard) -> T) -> T { what(&mut lock(&self.of)) }
    pub(crate) fn at_once<T>(&self, what: impl FnOnce(&mut Dashboard) -> T) -> Option<T> {
        match self.of.try_lock() { Ok(mut d) => Some(what(&mut d)), Err(std::sync::TryLockError::Poisoned(d)) => Some(what(&mut d.into_inner())), Err(std::sync::TryLockError::WouldBlock) => None }
    }
}

/// A page by itself, with no sidebar: one for signing in. (Put in as it is written, as with `Board::framed`.)
pub fn alone(status: u16, title: &str, html: &str) -> Response { document(status, title, &format!("{html}{SPINS}"), None) }

/// Whose sign-in a page is drawn for, at the sidebar's bottom (`place::Place::foot`): what they are called and one thing
/// more, their picture (HTML), what they may go to (addresses, and their words), and where signing out is asked for.
pub fn whose(name: &str, says: &str, face: &str, links: &[(&str, &str)], ends: &str) -> String {
    let links: String = links.iter().map(|(to, says)| format!("<a href='{}'>{}</a>", esc(to), esc(says))).collect();
    format!(r#"<details class="menu whose"><summary aria-label="{n}">{face}<span><strong>{n}</strong><small>{}</small></span><b aria-hidden="true">•••</b></summary><div class="whose-pop">{links}<form method="post" action='{}'><button>Sign out</button></form></div></details>"#, esc(says), esc(ends), n = esc(name))
}

/// What is answered, at the address the pages have where they are served.
fn placed(mut r: Response) -> Response {
    let base = place::here().base();
    if base.is_empty() { return r }
    for (_, to) in r.headers.iter_mut().filter(|(k, v)| k.eq_ignore_ascii_case("location") && v.starts_with('/') && !v.starts_with("//")) { *to = format!("{base}{to}") }
    if r.header("content-type").is_some_and(|t| t.starts_with("text/html")) { r.body = under(&base, &r.body_text()).into_bytes() }
    r
}

/// The dashboard's own addresses are written from the top (`href="/?p=runs"`); here they begin with `base`. Only what it
/// writes itself is changed: a quote in what people wrote is escaped, so none of that can look like one of these. (What
/// its scripts ask for begins with it by itself: `superciPlace.base`.)
pub fn under(base: &str, html: &str) -> String {
    let mut out = html.to_string();
    for a in ["href", "action", "formaction", "data-go", "data-view", "data-tests", "data-wf-idle", "data-move", "data-preview", "data-part"] {
        out = out.replace(&format!(r#" {a}="/"#), &format!(r#" {a}="{base}/"#));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use superci_core::people::Role;

    /// A place of its own for one test: its pages under an address, one CI, and words of its own.
    struct There;
    impl place::Place for There {
        fn base(&self) -> String { "/ci/acme".into() }
        fn workspaces(&self) -> bool { false }
        fn switcher(&self, called: &str) -> Option<String> { Some(format!("<nav id=\"theirs\"><b data-called-here>{}</b><a href='/elsewhere'>All</a></nav>", esc(called))) }
        fn foot(&self) -> String { "<a href='/you'>Ann</a>".into() }
        fn access(&self) -> Option<String> { Some(r#"<section class="card"><a href="/keys">Keys</a></section>"#.into()) }
        fn looks_after_planes(&self) -> bool { false }
    }
    fn there<T>(what: impl FnOnce() -> T) -> T {
        place::OF_THIS_TEST.with(|p| p.set(Some(&There)));
        let out = what();
        place::OF_THIS_TEST.with(|p| p.set(None));
        out
    }
    fn acme() -> Dashboard {
        Dashboard::given(Given { key: "k".into(), plane: Some(Plane::Given { url: "http://127.0.0.1:9".into(), plane_id: "acme1".into(), label: "SuperCI".into() }), name: "AcmeCI".into(), ..Given::default() })
    }
    fn a(role: Role) -> Option<asking::Person> { Some(asking::Person { id: "gh:1".into(), name: "Ann".into(), picture: String::new(), role }) }
    fn get(p: &str) -> Req { Req::new("GET", "/", vec![("p".into(), p.into())], vec![]) }

    /// Served somewhere else, its pages' links, forms and redirects are at that address, its frame is that place's, and what
    /// belongs to a computer (workspaces, this device) is nowhere.
    #[test]
    fn its_pages_are_where_they_are_served_in_that_places_frame() {
        there(|| {
            let board = Board::new(acme());
            let page = board.answer(None, &get("runs"));
            let html = page.body_text();
            assert_eq!(page.status, 200);
            assert!(html.contains(r#"<nav id="theirs"><b data-called-here>AcmeCI</b><a href='/elsewhere'>"#) && html.contains("<a href='/you'>Ann</a>"), "{html}");
            assert!(html.contains(r#" href="/ci/acme/?p=runs""#) && !html.contains(r#" href="/?p="#) && html.contains(r#""base":"/ci/acme""#), "{html}");
            for not_here in ["New workspace", "new-workspace", r#"id="side-switch""#] { assert!(!html.contains(not_here), "{not_here}") }
            // A press that sends on, and one that is refused in words.
            let r = board.answer(None, &Req::new("GET", "/oauth/callback", vec![("state".into(), "x".into())], vec![]));
            assert!(r.status >= 400 && r.header("x-superci-said").is_some_and(|s| !s.is_empty()), "{} {:?}", r.status, r.headers);
            let to = placed(Response::redirect("/?p=routing"));
            assert_eq!(to.header("location"), Some("/ci/acme/?p=routing"));
            for elsewhere in ["https://github.com/x", "//github.com/x"] { assert_eq!(placed(Response::redirect(elsewhere)).header("location"), Some(elsewhere)) }
            // (Its picture is that place's to show, and so are the sign-ins to the providers.)
            let mut d = acme();
            d.about.picture = "data:image/png;base64,aGk=".into();
            d.aws = Some(aws::Session::for_test_until("123456789012", u64::MAX));
            assert_eq!(d.workspaces_menu(&[]), "");
            assert!(!d.settings_page(None).contains("Provider sign-ins"));
        });
        // On a computer nothing is changed.
        assert_eq!(placed(Response::redirect("/?p=routing")).header("location"), Some("/?p=routing"));
    }

    /// Another's dashboard of the same workspace moved the control plane, or has another in use: so it is here.
    #[test]
    fn what_another_changed_of_the_control_planes_is_so_here_too() {
        let at = |region: &str, id: &str| Plane::Aws { account_id: "123456789012".into(), region: region.into(), url: rest_tests::NOWHERE.into(), plane_id: id.into(), label: "superci".into() };
        let (mut mine, mut theirs) = (Dashboard::new(), Dashboard::new());
        (mine.planes, theirs.planes) = (vec![at("us-east-1", "p1")], vec![at("eu-west-1", "p1")]);
        mine.has_planes(&theirs);
        assert_eq!(mine.planes[0].place(), theirs.planes[0].place());
        theirs.planes.push(at("eu-west-1", "p2"));
        mine.has_planes(&theirs);
        assert_eq!((mine.planes.len(), mine.selected), (2, 0));
        theirs.selected = 1;
        mine.has_planes(&theirs);
        assert_eq!(mine.selected, 1);
    }

    /// A page of whoever serves it stands in the same frame, its search a link to a page that has one, and what it links to
    /// is as they wrote it.
    #[test]
    fn a_page_of_theirs_stands_in_the_same_frame() {
        there(|| {
            let r = Board::new(acme()).framed(a(Role::Viewer), "Keys", "settings", r#"<h1>Keys</h1><a href="/elsewhere">Elsewhere</a>"#);
            let html = r.body_text();
            assert!(html.contains(r#"<h1>Keys</h1><a href="/elsewhere">"#) && html.contains(r##"<a class="side-search" href="/ci/acme/#search""##) && html.contains(r#"href="/ci/acme/?p=settings" aria-current="true""#), "{html}");
            assert!(alone(200, "Sign in", r#"<a href="/">Back</a>"#).body_text().contains(r#"<a href="/">Back</a>"#));
        });
    }

    /// One asked for while another of the dashboard's pages is being made does not wait for that one: it says "SuperCI"
    /// until what the CI is called can be read.
    #[test]
    fn a_page_of_theirs_does_not_wait_for_another_being_made() {
        there(|| {
            let board = Board::new(acme());
            let called = || { let html = board.framed(None, "Keys", "settings", "<h1>Keys</h1>").body_text(); html.split_once("data-called-here>").and_then(|(_, rest)| rest.split_once('<')).map(|(name, _)| name.to_string()) };
            let being_made = lock(&board.of);
            assert_eq!(called().as_deref(), Some("SuperCI"));
            drop(being_made);
            assert_eq!(called().as_deref(), Some("AcmeCI"));
        });
    }

    /// What someone's role does not let them do is refused before anything of it is done, and says who may.
    #[test]
    fn what_a_role_may_not_is_refused_in_words() {
        let board = Board::new(acme());
        let r = board.answer(a(Role::Viewer), &Req::new("POST", "/routing", vec![], b"action=spot".to_vec()));
        assert_eq!((r.status, r.header("x-superci-said")), (403, Some("Only+an+Admin+can+do+this%0ANothing+has+changed.")));
        assert_eq!(board.answer(a(Role::Operator), &Req::new("POST", "/routing", vec![], vec![])).status, 403);
    }

    /// Two people at one workspace: each asks its control plane as themselves, with pages of their own; what is under way is
    /// seen by both, and a sign-in made by one is the other's too, as it is the folder's.
    #[test]
    fn two_people_share_the_workspace_and_none_of_what_they_are_shown() {
        let dir = std::env::temp_dir().join(format!("superci-beside-{}", random_token(6)));
        let store = Store::at(&dir);
        let mut first = Dashboard::signed_in(Some(store.clone()));
        first.planes = vec![Plane::Aws { account_id: "123456789012".into(), region: "us-east-1".into(), url: "http://127.0.0.1:9".into(), plane_id: "p1".into(), label: "superci".into() }];
        first.aws = Some(aws::Session::for_test_until("123456789012", u64::MAX));
        first.keep();
        first.asks_with(Some(("superci_server_x".into(), "http://127.0.0.1:9".into())));
        let (ann, ben) = (first.beside("gh:1"), first.beside("gh:2"));
        assert_eq!((ann.status_key.who.as_deref(), ben.status_key.who.as_deref()), (Some("gh:1"), Some("gh:2")));
        assert_eq!(cloudflare::asked_for(&ann.status_key, "http://127.0.0.1:9").1.as_deref(), Some("gh:1"));
        assert_eq!(cloudflare::asked_for(&ben.status_key, "http://127.0.0.1:9").0, "superci_server_x");
        assert_eq!((ann.planes.len(), ben.aws.as_ref().map(|a| a.account_id.as_str())), (1, Some("123456789012")));
        assert!(ann.views.is_none() && ann.seen.is_empty());
        *lock(&ann.updating) = Some(Update { plane: "p1".into(), steps: &UPDATE_AWS, at: 0, result: None, ended_ms: 0, note: String::new() });
        assert!(lock(&ben.updating).is_some() && lock(&first.updating).is_some());
        // Ann signs in to a second account: Ben's next page has it.
        let (mut ann, mut ben) = (ann, ben);
        ann.add_account(aws::Session::for_test_until("210987654321", u64::MAX));
        ann.keep();
        ben.take_in();
        assert_eq!(ben.aws_accounts().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A place that sets one up for whoever will sign in, with buttons, stacks and rows of its own.
    struct Theirs;
    impl place::Place for Theirs {
        fn workspaces(&self) -> bool { false }
        fn looks_after_planes(&self) -> bool { false }
        fn sets_up(&self) -> bool { true }
        fn by_stack(&self) -> bool { true }
        fn github_button(&self) -> Option<String> { Some("<button>Install SuperCI</button>".into()) }
        fn modal_needed(&self, workspace: &str) -> Option<String> { Some(format!("Bring a token of {workspace}'s first.")) }
        fn operations(&self, _: &PlaneView) -> Vec<place::Operation> { vec![place::Operation { name: "Take it home", says: "To your own account".into(), link: r#"href="/home""#.into() }] }
        fn put_setting(&self, _: &Plane, name: &str, value: Option<&str>) -> Result<()> { Err(format!("{name} {value:?}")) }
    }
    fn theirs<T>(what: impl FnOnce() -> T) -> T {
        place::OF_THIS_TEST.with(|p| p.set(Some(&Theirs)));
        let out = what();
        place::OF_THIS_TEST.with(|p| p.set(None));
        out
    }
    fn hosted() -> Plane { Plane::Given { url: rest_tests::NOWHERE.into(), plane_id: "acme1".into(), label: "SuperCI".into() } }

    /// The control plane is looked after by whoever hosts it: its pages say how it stands and what that place offers, and
    /// nothing of deploying, moving, reapplying or stopping it.
    #[test]
    fn a_control_plane_somebody_else_looks_after_has_no_such_thing_on_its_pages() {
        let v = rest_tests::seen_as(hosted(), serde_json::json!({ "label": "superci" }));
        let of_a_computer = rest_tests::seen_as(rest_tests::aws_plane("p1", rest_tests::NOWHERE), serde_json::json!({ "label": "superci" }));
        let not_here = ["Deployments", "Move control plane", "Stop using SuperCI"];
        let nor_there = ["Reapply", "CLI v"];
        theirs(|| {
            let d = acme();
            // (What changed is a page of its own: a release's notes there may well name any of them.)
            let (html, changes) = (d.planes_page(std::slice::from_ref(&v)), changes_page(std::slice::from_ref(&v), &[]));
            for words in not_here { assert!(!html.contains(words), "{words}: {html}") }
            assert!(html.contains("Take it home") && html.contains(r#"href="/home""#), "{html}");
            for words in nor_there { assert!(!changes.contains(words), "{words}: {changes}") }
            assert!(changes.contains("Up to date"), "{changes}");
            // A new version comes to it by itself, to some later than to others: said so while it has not, with nothing to press.
            let before = [PlaneView { version: Some("0.31.0".into()), ..rest_tests::seen_as(hosted(), serde_json::json!({ "label": "superci" })) }];
            let (html, changes) = (d.planes_page(&before), changes_page(&before, &[]));
            assert!(plain(&html).contains(&format!("SuperCI 0.31.0 · {DASHBOARD_VERSION} comes by itself")), "{html}");
            assert!(changes.contains(&format!("{DASHBOARD_VERSION} comes by itself")) && changes.contains("On its way") && !changes.contains("Not installed") && !changes.contains("Up to date") && !changes.contains("/plane/update"), "{changes}");
        });
        // (The same on a person's computer has each of them.)
        let mut d = Dashboard::new();
        d.aws = Some(aws::Session::for_test_until("123456789012", u64::MAX));
        d.planes = vec![of_a_computer.plane.clone()];
        let (html, changes) = (d.planes_page(std::slice::from_ref(&of_a_computer)), changes_page(std::slice::from_ref(&of_a_computer), &[]));
        for (words, page) in not_here.iter().map(|w| (w, &html)).chain(nor_there.iter().map(|w| (w, &changes))) { assert!(page.contains(words), "{words}: {page}") }
    }

    /// Where a stack makes what a CI needs in AWS, and tokens are brought by hand, what is missing is said in that place's
    /// way; and its settings are put, and taken away, as it does.
    #[test]
    fn what_is_missing_there_is_said_in_that_places_way() {
        let refused = "us-east-1: UnauthorizedOperation: You are not authorized to perform this operation. User: arn:aws:sts::123456789012:assumed-role/superci/x is not authorized to perform: ec2:RunInstances because no identity-based policy allows the ec2:RunInstances action";
        let here = plain_refusal(refused).expect("a refusal");
        theirs(|| {
            let said = plain_refusal(refused).expect("a refusal");
            assert!(said.contains("SuperCI's stack in that account does not allow") && said != here, "{said}");
            let mut d = acme();
            assert_eq!(d.aws_needed("123456789012", "why").header("content-type"), Some("text/html; charset=utf-8"));
            assert!(d.aws_needed("123456789012", "why").body_text().contains("Connect this AWS account first"));
            assert_eq!(d.modal_needed("acme"), "Bring a token of acme's first.");
            assert_eq!(d.drop_secret(&hosted(), "SECRET_X").unwrap_err(), "SECRET_X None");
            let writer = Writer { cf: None, aws: None, modal: None, modals: vec![], aws_all: vec![], own: Own::default() };
            assert_eq!(writer.drop(&hosted(), "ROUTING").unwrap_err(), "ROUTING None");
            // (No command of a computer's to sign in with there: the cloud to sign in to.)
            assert_eq!(d.login_said(&rest_tests::seen_as(hosted(), serde_json::json!({}))), sign_in(hosted().cloud()));
            let gone = remove_dialog(&rest_tests::seen_as(hosted(), serde_json::json!({})), "aws", 0, &["aws"]);
            assert!(gone.contains("Its machines, and their network and cache in each region"), "{gone}");
        });
        assert!(!here.contains("stack"), "{here}");
        // (Any other place says that it is not changed from there.)
        assert!(Dashboard::new().drop_secret(&hosted(), "SECRET_X").unwrap_err().contains("not from here"));
    }

    /// GitHub is connected with the button that place has: no dialog of making an App, before it is connected or after.
    #[test]
    fn github_is_connected_with_that_places_button() {
        let v = |github: bool| PlaneView { github, installed: github, gitlab: !github, ..rest_tests::seen_as(hosted(), serde_json::json!({ "label": "superci",
            "gitlab": if github { serde_json::Value::Null } else { serde_json::json!({ "url": "https://gitlab.com" }) } })) };
        theirs(|| {
            let d = acme();
            let nothing = d.repos_page(Some(&PlaneView { github: false, installed: false, gitlab: false, ..rest_tests::seen_as(hosted(), serde_json::json!({ "label": "superci" })) }));
            assert!(nothing.contains("Where jobs come from"), "{nothing}");
            assert!(nothing.contains("Install SuperCI") && !nothing.contains(r#"id="gh-add""#), "{nothing}");
            for page in [d.repos_page(Some(&v(false))), d.repos_page(Some(&v(true)))] { assert!(!page.contains(r#"id="gh-add""#), "{page}") }
        });
        assert!(acme().repos_page(Some(&PlaneView { gitlab: false, ..v(false) })).contains(r#"id="gh-add""#));
    }

    /// Being set up for whoever will sign in there: one question at a time, with no menu, and Settings has Access alone.
    #[test]
    fn being_set_up_its_pages_ask_one_thing_at_a_time() {
        theirs(|| {
            let mut d = Dashboard::new();
            let (first, settings) = (d.render_page("overview", &[], None), d.render_page("settings", &[], None));
            assert!(first.contains("Where should your control plane run?") && !first.contains("data-gated"), "{first}");
            assert!(settings.contains(">Access</a>") && !settings.contains(">Workspaces</a>"), "{settings}");
            // Signed in somewhere, with none found there: asked to choose where, told of the ones there are, or that there is none.
            d.aws = Some(aws::Session::for_test_until("123456789012", u64::MAX));
            assert!(d.render_page("overview", &[], None).contains("Where should your control plane run?"));
            assert!(d.plane_page().contains("Use one you already have"));
            d.show_setup = Some(false);
            assert!(d.plane_page().contains("There is none in the accounts you are signed in to."));
            d.found = vec![rest_tests::aws_plane("p1", rest_tests::NOWHERE)];
            assert!(d.plane_page().contains("There is one in your accounts already. Use it"));
            d.found.push(rest_tests::aws_plane("p2", rest_tests::NOWHERE));
            assert!(d.plane_page().contains("There are 2 in your accounts already. Use one of them"));
            // Those there are looked at: a page of its own, with a new one a button away.
            let which = d.render_page("overview", &[], None);
            assert!(which.contains("Which CI?") && which.contains("Set up a new one") && which.contains(r#"class="solo"#), "{which}");
            // A new one after all, though one was looked for: asked where. (Nothing to share, as a workspace on a computer is.)
            d.found.clear();
            assert!(d.render_page("overview", &[], None).contains("Where should your control plane run?"));
            // On its way: what comes after it is how the team signs in.
            *lock(&d.deploying) = Some(Deploy { cloud: "aws", place: "account 123456789012".into(), steps: &aws_plane::DEPLOY_STEPS, at: 0, since: vec![], form: vec![], result: None });
            assert!(d.plane_page().contains("Next: how your team signs in."));
            let v = rest_tests::seen_as(hosted(), serde_json::json!({ "label": "superci" }));
            assert_eq!(d.render_page("share", std::slice::from_ref(&v), None), d.render_page("overview", std::slice::from_ref(&v), None));
            assert!(Dashboard::framed("Keys", "settings", "<p>x</p>").body_text().contains(r#"class="layout only""#));
        });
    }

    /// Moved to a control plane known by its address, AWS is connected as it is there: not one of what comes along.
    #[test]
    fn moved_to_one_known_by_its_address_aws_is_connected_there() {
        let from = PlaneView { aws: true, ..rest_tests::seen_as(rest_tests::aws_plane("p1", rest_tests::NOWHERE), serde_json::json!({ "aws": { "account_id": "123456789012" } })) };
        let to = |plane: Plane| rest_tests::seen_as(plane, serde_json::json!({}));
        let d = Dashboard::new();
        assert_eq!(d.carry_plan(&from, &to(hosted())), []);
        assert_eq!(d.carry_plan(&from, &to(rest_tests::aws_plane("p2", rest_tests::NOWHERE))), [Carry::Comes("aws")]);
    }

    /// The card of Set up, as far as it is: jobs come from GitLab, and nothing runs them yet; and the first job waited for,
    /// with the line each code host's file has.
    #[test]
    fn set_up_says_the_line_of_the_code_host_there_is() {
        let v = |github: bool| PlaneView { github, installed: github, gitlab: !github, runners: true, ..rest_tests::seen_as(hosted(), serde_json::json!({ "label": "superci" })) };
        let (gh, gl) = (first_job(&v(true), false), first_job(&v(false), false));
        assert!(gh.contains(r#"href="/?p=workflows&move=1""#) && gh.contains("Waiting for your first job") && !gh.contains("tags: ["), "{gh}");
        assert!(gl.contains("tags: [superci]") && !gl.contains("runs-on:"), "{gl}");
        // (GitHub's App made and not installed yet: its line alone. For arm64 computers alone it names that, and says why.)
        let made = PlaneView { installed: false, ..v(true) };
        let (any, arm) = (first_job(&made, false), first_job(&made, true));
        assert!(any.contains(r#"<span class="add">runs-on: superci</span>"#) && !any.contains("tags: [") && !any.contains("Your computers are arm64"), "{any}");
        assert!(arm.contains(r#"<span class="add">runs-on: superci/arch=arm64</span>"#) && arm.contains("Your computers are arm64, so the label says that too"), "{arm}");
        assert_eq!((in_box("\na"), in_box("a<")), ("\n\na".into(), "a&lt;".into()));
    }

    /// What a dashboard looks after is taken over by another's of the same workspace only where it differs; and one told of
    /// a control plane by its address, which has one, keeps the one it has.
    #[test]
    fn what_another_dashboard_changed_is_taken_over_once() {
        let two = |url: &str, id: &str| rest_tests::aws_plane(id, url);
        let (mut mine, mut of) = (Dashboard::new(), Dashboard::new());
        (mine.planes, of.planes) = (vec![two("http://a", "p1")], vec![two("http://a", "p1")]);
        mine.views = Some((vec![], 0));
        mine.has_planes(&of);
        assert!(mine.views.is_some(), "the same: what was read stays");
        for other in [vec![two("http://a", "p2")], vec![two("http://b", "p1")], vec![Plane::Aws { account_id: "210987654321".into(), region: "us-east-1".into(), url: "http://a".into(), plane_id: "p1".into(), label: "superci".into() }], vec![]] {
            mine.views = Some((vec![], 0));
            of.planes = other;
            mine.has_planes(&of);
            assert!(mine.views.is_none() && mine.planes.iter().map(|p| (p.plane_id(), p.url(), p.place())).eq(of.planes.iter().map(|p| (p.plane_id(), p.url(), p.place()))));
        }
        mine.looks_after_given(hosted());
        assert_eq!(mine.planes[0].plane_id(), "acme1");
        mine.looks_after_given(two("http://a", "p1"));
        assert_eq!((mine.planes.len(), mine.planes[0].plane_id()), (1, "acme1"));
    }

    /// A control plane one person deletes or sets up is so for everybody, also when it could not be told at once: what
    /// the others still have never comes back over it.
    #[test]
    fn a_change_that_was_not_told_at_once_is_not_taken_back() {
        let has = |d: &Dashboard| d.planes.iter().map(|p| p.plane_id().to_string()).collect::<Vec<_>>();
        let plane = |id: &str| rest_tests::aws_plane(id, "http://a");
        let (mut first, mut ann, mut ben) = (Dashboard::new(), Dashboard::new(), Dashboard::new());
        first.planes = vec![plane("p1"), plane("p2")];
        ann.in_step_with(&mut first);
        ben.in_step_with(&mut first);
        assert_eq!((has(&ann), has(&ben)), (has(&first), has(&first)));
        // Ann deletes one, and nobody is told as it is done: from her next page on, it is gone for all of them.
        ann.planes.pop();
        ann.deleted.insert("p2".into());
        ben.found = vec![plane("p2")];
        ann.in_step_with(&mut first);
        ben.in_step_with(&mut first);
        assert_eq!((has(&first), has(&ann), has(&ben), ben.found.len()), (vec!["p1".to_string()], vec!["p1".to_string()], vec!["p1".to_string()], 0));
        // Ben sets one up; Ann, who changed nothing since, has it too.
        ben.planes.push(plane("p3"));
        ben.in_step_with(&mut first);
        ann.in_step_with(&mut first);
        assert_eq!((has(&first), has(&ann)), (has(&ben), has(&ben)));
        assert_eq!(has(&ann), ["p1", "p3"]);
    }

    /// Once a move ended, what is looked after is where it went; one that is on its way, or did not get there, changes nothing.
    #[test]
    fn once_moved_the_one_it_went_to_is_looked_after() {
        let mut d = Dashboard::new();
        d.planes = vec![rest_tests::aws_plane("p1", "http://a"), rest_tests::aws_plane("p2", "http://b")];
        for (result, to, is) in [(None, "p2", "p1"), (Some(Err("no".to_string())), "p2", "p1"), (Some(Ok(vec![])), "p3", "p1"), (Some(Ok(vec![])), "p2", "p2")] {
            *lock(&d.moving) = Some(Move { to: to.into(), at: 0, result, ended_ms: 0 });
            assert_eq!(d.looks_after().unwrap().0.plane_id(), is);
        }
    }

    /// What a workspace's folder says anew is what its dashboard goes by: a team's CI joined in it from a terminal has its
    /// clouds' sign-ins somewhere else, a list goes on without them, and what needs one says where that is.
    #[test]
    fn a_ci_joined_from_a_terminal_is_what_the_dashboard_here_shows() {
        let dir = std::env::temp_dir().join(format!("superci-joined-{}", random_token(6)));
        let store = Store::at(&dir);
        let mut d = Dashboard::signed_in(Some(store.clone()));
        d.take_in();
        assert!(d.joined().is_none());
        store.write(&Kept { plane: Some(rest_tests::aws_plane("p1", rest_tests::NOWHERE)), joined: Some(crate::store::Joined { at: "https://ci.acme.dev".into(), dashboard: None, id: "gh:1".into(), name: "Ann".into(), key: "superci_x".into(), until_ms: u64::MAX }), ..Default::default() }).unwrap();
        d.take_in();
        assert_eq!(d.joined().map(|j| j.name.as_str()), Some("Ann"));
        assert!(d.look(false).is_ok() && d.look(true).unwrap_err().contains("on the computer of whoever looks after it"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One found in a cloud signed in to says more than one only seen from there, or known by its address alone.
    #[test]
    fn what_is_found_where_it_runs_is_known_better() {
        let (runs, seen) = (rest_tests::aws_plane("p1", "http://a"), Plane::Seen { url: "http://a".into(), plane_id: "p1".into() });
        for (was, found, better) in [(&seen, &runs, true), (&seen, &seen, true), (&hosted(), &runs, true), (&hosted(), &seen, false), (&runs, &seen, false), (&runs, &runs, false)] { assert_eq!(known_better(was, found), better, "{} {}", was.place(), found.place()) }
    }

    /// Where it serves one CI, one found is for the team; and a key that is one control plane's alone is not made anew.
    #[test]
    fn a_ci_found_is_for_the_team_and_a_key_of_its_own_stays() {
        let mut d = Dashboard::new();
        d.found = vec![rest_tests::aws_plane("p1", rest_tests::NOWHERE)];
        assert!(d.found_card().contains("Use one of these in this workspace."));
        theirs(|| assert!(d.found_card().contains("Use one of these: your team signs in to it here.")));
        for key in [format!("{}read_x", superci_core::people::KEY_PREFIX), format!("{}x", cloudflare::FOLDER_KEY)] {
            d.status_key.folder = key.clone();
            d.renew_folder_key();
            assert_eq!(d.status_key.folder, key);
        }
        // (Nothing more is done before the switch, where a place has nothing to do.)
        assert!(place::Place::before_the_switch(&There, &serde_json::Value::Null, &hosted(), "k").unwrap().is_empty());
        // What is looked at again by itself: soon while its App waits to be installed.
        let v = |github: bool, installed: bool| PlaneView { github, installed, ..rest_tests::seen_as(hosted(), serde_json::json!({})) };
        assert_eq!((view::look_again("settings", &v(true, false)), view::look_again("settings", &v(true, true)) == Some(5), view::look_again("settings", &v(false, false)) == Some(5)), (Some(5), false, false));
        // One person's own: the pages that list jobs follow them, the plain address (Overview) among them; no other.
        let own = |page: &str| place::here().look_again(page, &v(true, true));
        assert_eq!(["", "overview", "jobs", "runs", "usage", "job", "settings"].map(own), [Some(5), Some(5), Some(5), Some(5), None, None, None]);
    }

    /// What the CI is called is said by its frame before its control plane was asked, and after that as it said.
    #[test]
    fn a_frame_says_the_name_known_until_the_control_plane_said_one() {
        there(|| {
            let board = Board::new(acme());
            for _ in 0..2 { assert!(board.framed(a(Role::Admin), "Keys", "settings", "x").body_text().contains("AcmeCI")) }
            let _held = lock(&board.of);
            assert!(board.framed(a(Role::Admin), "Keys", "settings", "x").status == 200);
        });
    }

    /// Its dashboard is there again after something done with it broke off, and is not waited for while it is in use.
    #[cfg(feature = "computer")]
    #[test]
    fn a_board_goes_on_after_what_broke_off() {
        let board = Board::new(acme());
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| board.with(|_| panic!("it broke off")))).is_err());
        assert_eq!(board.at_once(|d| d.about.name.clone()).as_deref(), Some("AcmeCI"));
        assert_eq!(board.with(|_| board.at_once(|_| ())), None);
    }
}
