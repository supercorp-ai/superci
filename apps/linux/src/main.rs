//! SuperCI for Linux: a window (and a tray icon, where the desktop shows them) saying where this computer stands as a
//! runner of a SuperCI CI, with Pause, its settings, and pairing. superci-host does the work, as a systemd user service
//! the app makes: it runs while the app does, and quitting stops it once the jobs running here finish. One made from
//! the command line goes on. As SuperCI for Mac does, in GNOME's own widgets.
mod host;
mod log;
mod tray;

use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use superci_app_model::api::{JustIn, SAYS_MS};
use superci_app_model::{lifecycle, since, took, versions, AppVersion, Issue, Joining, Lack, Launch, Now, Outcome, Page, Quit, RecentJob, Settings, Status, Tone};

const APP_ID: &str = "dev.superci.SuperCI";
const COMPUTER: &str = "computer";
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

/// What the app knows now, read every two seconds.
#[derive(Default)]
struct Seen { status: Option<Status>, fresh: bool, joined: bool, joining: Option<Joining>, paused: bool }

impl Seen {
    fn read() -> Seen {
        let f = host::folder();
        let (status, fresh) = f.status(now_ms());
        Seen { status, fresh, joined: f.joined(), joining: f.joining(now_ms()), paused: f.paused() }
    }
    fn now(&self, quitting: bool) -> Now<'_> { Now { joined: self.joined, joining: self.joining.is_some(), status: self.status.as_ref(), fresh: self.fresh, quitting } }
    fn running(&self) -> usize { if self.fresh { self.status.as_ref().and_then(|s| s.running.as_ref()).map_or(0, Vec::len) } else { 0 } }
}

/// What one of the app's actions does.
type Action = Box<dyn Fn(&Rc<App>)>;

struct App {
    app: adw::Application,
    window: adw::ApplicationWindow,
    pages: gtk::Stack,
    sidebar: gtk::ListBox,
    toast: adw::ToastOverlay,
    seen: RefCell<Seen>,
    /// What each live page was last drawn from (drawn again only when it changes).
    drawn: RefCell<std::collections::HashMap<Page, String>>,
    quitting: Cell<bool>,
    tray: RefCell<Option<ksni::Handle<tray::Tray>>>,
    pairing: RefCell<Option<std::process::Child>>,
    /// A control plane a superci://join link named.
    linked: RefCell<Option<String>>,
    /// The job's log shown.
    log: RefCell<Option<Rc<log::LogPage>>>,
}

fn main() -> glib::ExitCode {
    inter();
    let background = std::env::args().any(|a| a == "--background");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    let me: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    {
        let me = me.clone();
        app.connect_startup(move |app| { look(); *me.borrow_mut() = Some(App::new(app)); });
    }
    {
        let me = me.clone();
        let first = Cell::new(background);
        app.connect_activate(move |_| {
            if let Some(a) = me.borrow().as_ref() { if !first.replace(false) { a.window.present() } }
        });
    }
    {
        let me = me.clone();
        app.connect_open(move |_, files, _| {
            let Some(a) = me.borrow().clone() else { return };
            for f in files {
                let uri = f.uri();
                if let Some(plane) = superci_app_model::join_link(&uri) { *a.linked.borrow_mut() = Some(plane); a.pair(); }
                if let Some(page) = superci_app_model::page_link(&uri) { a.window.present(); a.show(page) }
            }
        });
    }
    let args: Vec<String> = std::env::args().filter(|a| a != "--background").collect();
    app.run_with_args(&args)
}

/// Inter, the dashboard's type: the app's own copy (/usr/share/superci/fonts, as the packages put it; beside the
/// source when run from it) added to this process's fonts, before any is drawn. Without it, the desktop's.
fn inter() {
    #[link(name = "fontconfig")]
    unsafe extern "C" { fn FcConfigAppFontAddFile(config: *mut std::ffi::c_void, file: *const std::ffi::c_char) -> i32; }
    let exe = std::env::current_exe().unwrap_or_default();
    let places = [exe.parent().and_then(|d| d.parent()).map(|u| u.join("share/superci/fonts")), Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fonts"))];
    let Some(file) = places.into_iter().flatten().map(|d| d.join("InterVariable.ttf")).find(|f| f.is_file()) else { return };
    let Ok(c) = std::ffi::CString::new(file.as_os_str().as_encoded_bytes()) else { return };
    // SAFETY: a NUL-ended path; a null config is fontconfig's current one.
    unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), c.as_ptr()) };
}

/// The dashboard's look over libadwaita's: its shapes, and its colours in light or dark as the desktop is set.
fn look() {
    let Some(display) = gtk::gdk::Display::default() else { return };
    let shapes = gtk::CssProvider::new();
    shapes.load_from_string(include_str!("../data/style.css"));
    let colours = gtk::CssProvider::new();
    let to = colours.clone();
    let paint = move |s: &adw::StyleManager| to.load_from_string(if s.is_dark() { include_str!("../data/dark.css") } else { include_str!("../data/light.css") });
    // (Above the application's priority, where libadwaita puts its own colours.)
    gtk::style_context_add_provider_for_display(&display, &colours, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
    gtk::style_context_add_provider_for_display(&display, &shapes, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
    // (The app's own icons, from beside the source when run from it; the packages put them in the icon theme.)
    gtk::IconTheme::for_display(&display).add_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/icons"));
    let style = adw::StyleManager::default();
    paint(&style);
    style.connect_dark_notify(paint);
}

/// A page's title, as the dashboard's.
fn page_title(page: Page) -> gtk::Label { label(&page.title(COMPUTER).replace("This computer", "This Computer"), &["page-title"]) }

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).wrap(true).build();
    for c in classes { l.add_css_class(c) }
    l
}

fn group(title: &str) -> adw::PreferencesGroup { adw::PreferencesGroup::builder().title(title).build() }

fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).build();
    if !subtitle.is_empty() { r.set_subtitle(&glib::markup_escape_text(subtitle)) }
    r
}

fn button(text: &str, classes: &[&str]) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.set_valign(gtk::Align::Center);
    for c in classes { b.add_css_class(c) }
    b
}

fn tone(l: &gtk::Label, t: Tone) {
    match t { Tone::Good => l.add_css_class("success"), Tone::Warn => l.add_css_class("warning"), Tone::Neutral => l.add_css_class("dim-label") }
}

/// A page's content: a scrolled, clamped column.
fn column() -> (gtk::ScrolledWindow, gtk::Box) {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 24);
    b.set_margin_top(28); b.set_margin_bottom(36); b.set_margin_start(32); b.set_margin_end(32);
    let clamp = adw::Clamp::builder().maximum_size(820).child(&b).build();
    (gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build(), b)
}

/// Asks the desktop to let it run in the background (the Background portal): GNOME then lists it under Background Apps,
/// where it can be opened or stopped though no tray icon shows (GNOME shows none without an extension). Where there is
/// no portal, nothing is asked.
fn background() {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let options = glib::VariantDict::new(None);
    options.insert("reason", "SuperCI runs your CI's jobs while it is open.");
    options.insert("autostart", false);
    let args = glib::Variant::tuple_from_iter([glib::Variant::from(""), options.end()]);
    bus.call(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Background", "RequestBackground",
        Some(&args), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE, |_| {});
}

fn clear(b: &gtk::Box) { while let Some(c) = b.first_child() { b.remove(&c) } }

impl App {
    fn new(app: &adw::Application) -> Rc<App> {
        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        let sidebar = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        let toast = adw::ToastOverlay::new();
        let window = adw::ApplicationWindow::builder().application(app).title("SuperCI").default_width(900).default_height(640).build();
        let a = Rc::new(App { app: app.clone(), window, pages, sidebar, toast, seen: RefCell::default(), drawn: RefCell::default(), quitting: Cell::new(false),
            tray: RefCell::default(), pairing: RefCell::default(), linked: RefCell::default(), log: RefCell::default() });
        a.build();
        // (The app runs with its window closed: the host follows it, not its window.)
        std::mem::forget(app.hold());
        a.window.connect_close_request(|w| { w.set_visible(false); glib::Propagation::Stop });
        a.actions();
        a.start_tray();
        background();
        a.opened();
        a.refresh();
        // (A preview: the window opened at once on a page, to be seen: SUPERCI_APP_OPEN=this, recent, resources, …)
        if let Ok(p) = std::env::var("SUPERCI_APP_OPEN") {
            if let Some(page) = Page::ALL.into_iter().find(|x| name(*x) == p) { a.show(page) }
            // (`log`: the latest job's that failed.)
            if p == "log" { if let Some(j) = RecentJob::read(&host::folder().0.join("logs")).into_iter().find(|j| j.result == Outcome::Failed) {
                a.show_log(&j.name, &[Some(j.result.word().to_string()), j.source.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · "), superci_app_model::log::Source::ended(&j.log), j.run.clone())
            } }
            if p == "pair" { a.pair() } else if p == "quit" { a.quit() } else { a.window.present() }
        }
        let weak = Rc::downgrade(&a);
        glib::timeout_add_seconds_local(2, move || {
            let Some(a) = weak.upgrade() else { return glib::ControlFlow::Break };
            a.refresh();
            a.quit_when_finished();
            let log = a.log.borrow().clone();
            if let Some(l) = log { l.look() }
            glib::ControlFlow::Continue
        });
        a
    }

    fn build(self: &Rc<Self>) {
        for page in Page::ALL {
            let r = gtk::ListBoxRow::new();
            r.set_child(Some(&label(&page.title(COMPUTER).replace("This computer", "This Computer"), &[])));
            r.child().unwrap().set_margin_top(6); r.child().unwrap().set_margin_bottom(6); r.child().unwrap().set_margin_start(6);
            self.sidebar.append(&r);
            let (scroll, _) = column();
            self.pages.add_named(&scroll, Some(name(page)));
        }
        self.pages.add_named(&column().0, Some("log"));
        let me = Rc::downgrade(self);
        self.sidebar.connect_row_selected(move |_, r| {
            let (Some(a), Some(r)) = (me.upgrade(), r) else { return };
            // (Recent jobs' row is a log's too: selected for one, the log stays.)
            let page = Page::ALL[r.index() as usize];
            if page == Page::Recent && a.log.borrow().is_some() { return }
            a.show(page);
        });
        // (Pressed with a log open: its list.)
        let me = Rc::downgrade(self);
        self.sidebar.connect_row_activated(move |_, r| {
            let Some(a) = me.upgrade() else { return };
            if a.log.borrow().is_some() { a.show(Page::ALL[r.index() as usize]) }
        });
        let side_bar = adw::ToolbarView::new();
        let side_head = adw::HeaderBar::new();
        side_head.set_title_widget(Some(&adw::WindowTitle::new("SuperCI", "")));
        side_bar.add_top_bar(&side_head);
        side_bar.set_content(Some(&self.sidebar));
        let content = adw::ToolbarView::new();
        let head = adw::HeaderBar::new();
        let menu = gio::Menu::new();
        menu.append(Some("Open at Login"), Some("app.autostart"));
        menu.append(Some("Show Host Log"), Some("app.log"));
        menu.append(Some("About SuperCI"), Some("app.about"));
        menu.append(Some("Quit"), Some("app.quit"));
        head.pack_end(&gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).build());
        content.add_top_bar(&head);
        self.toast.set_child(Some(&self.pages));
        content.set_content(Some(&self.toast));
        let split = adw::NavigationSplitView::builder()
            .sidebar(&adw::NavigationPage::builder().title("SuperCI").child(&side_bar).build())
            .content(&adw::NavigationPage::builder().title("SuperCI").child(&content).build()).build();
        split.set_min_sidebar_width(200.0);
        self.window.set_content(Some(&split));
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 600.0, adw::LengthUnit::Sp));
        bp.add_setter(&split, "collapsed", Some(&true.to_value()));
        self.window.add_breakpoint(bp);
        self.sidebar.select_row(self.sidebar.row_at_index(0).as_ref());
        self.draw_settings();
    }

    fn show(self: &Rc<Self>, page: Page) {
        *self.log.borrow_mut() = None;
        self.pages.set_visible_child_name(name(page));
        if let Some(r) = self.sidebar.row_at_index(Page::ALL.iter().position(|p| *p == page).unwrap_or(0) as i32) {
            if !r.is_selected() { self.sidebar.select_row(Some(&r)) }
        }
    }

    /// A job's log, in the place of its list: Back, its name and the line under it, then its steps (`LogPage`).
    fn show_log(self: &Rc<Self>, title: &str, sub: &str, source: superci_app_model::log::Source, run: Option<String>) {
        let b = self.box_of("log");
        clear(&b);
        let back = button("Recent jobs", &["flat"]);
        back.set_child(Some(&adw::ButtonContent::builder().icon_name("go-previous-symbolic").label("Recent jobs").build()));
        back.set_halign(gtk::Align::Start);
        back.set_margin_start(-10);
        back.set_margin_top(-12);
        back.set_margin_bottom(-14);
        let a = Rc::downgrade(self);
        back.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.show(Page::Recent) });
        b.append(&back);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_hexpand(true);
        words.append(&label(title, &["page-title"]));
        words.append(&label(sub, &["dim-label"]));
        head.append(&words);
        if let Some(run) = run {
            let open = button("GitHub", &[]);
            let a = Rc::downgrade(self);
            open.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.open_uri(&run) });
            head.append(&open);
        }
        b.append(&head);
        let scroll = self.pages.child_by_name("log").and_downcast::<gtk::ScrolledWindow>().unwrap();
        *self.log.borrow_mut() = Some(log::LogPage::new(source, &b, &scroll));
        // (Its list's row is the one picked: from it, or from This Computer.)
        if let Some(r) = self.sidebar.row_at_index(Page::ALL.iter().position(|p| *p == Page::Recent).unwrap_or(0) as i32) { self.sidebar.select_row(Some(&r)) }
        self.pages.set_visible_child_name("log");
    }

    fn page_box(&self, page: Page) -> gtk::Box { self.box_of(name(page)) }
    fn box_of(&self, page: &str) -> gtk::Box {
        let scroll = self.pages.child_by_name(page).and_downcast::<gtk::ScrolledWindow>().unwrap();
        scroll.child().and_downcast::<gtk::Viewport>().and_then(|v| v.child()).and_downcast::<adw::Clamp>().and_then(|c| c.child()).and_downcast::<gtk::Box>().unwrap()
    }

    fn say(&self, text: &str) { self.toast.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(6).build()) }

    fn actions(self: &Rc<Self>) {
        let act = |name: &str, f: Action| {
            let a = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, _| if let Some(m) = me.upgrade() { f(&m) });
            self.app.add_action(&a);
        };
        act("quit", Box::new(|a| a.quit()));
        act("log", Box::new(|a| a.open_path(&host::folder().0.join("host.log"))));
        act("about", Box::new(|a| {
            let host = a.seen.borrow().status.as_ref().and_then(|s| s.version.clone());
            adw::AboutDialog::builder().application_name("SuperCI").application_icon(APP_ID).version(versions(Some(VERSION), host.as_deref()).trim_start_matches("SuperCI "))
                .website("https://superci.dev").license_type(gtk::License::MitX11).copyright("© Supercorp").build().present(Some(&a.window));
        }));
        let on = host::autostart_file().exists();
        let at_login = gio::SimpleAction::new_stateful("autostart", None, &on.to_variant());
        let me = Rc::downgrade(self);
        at_login.connect_activate(move |s, _| {
            let next = !s.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
            match host::set_autostart(next) { Ok(()) => s.set_state(&next.to_variant()), Err(e) => if let Some(a) = me.upgrade() { a.say(&e.to_string()) } }
        });
        self.app.add_action(&at_login);
        self.app.set_accels_for_action("app.quit", &["<Control>q"]);
    }

    fn open_path(&self, p: &std::path::Path) {
        gtk::FileLauncher::new(Some(&gio::File::for_path(p))).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
    }
    fn open_uri(&self, uri: &str) { gtk::UriLauncher::new(uri).launch(Some(&self.window), gio::Cancellable::NONE, |_| {}); }

    fn start_tray(self: &Rc<Self>) {
        let (tell, heard) = async_channel::unbounded();
        let t = tray::Tray { icon: "dev.superci.SuperCI-out-symbolic", state: "SuperCI".into(), paused: false, can_pause: false, tell };
        let service = ksni::TrayService::new(t);
        *self.tray.borrow_mut() = Some(service.handle());
        service.spawn();
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(ask) = heard.recv().await {
                let Some(a) = me.upgrade() else { break };
                match ask { tray::Ask::Open => a.window.present(), tray::Ask::Pause => a.pause(), tray::Ask::Quit => a.quit() }
            }
        });
    }

    // MARK: the host follows the app

    /// As the app opens: a pause made only to quit taken back, then its service started, or taken as the app's.
    fn opened(self: &Rc<Self>) {
        let mut k = host::kept();
        let f = host::folder();
        if k.paused_to_quit == Some(true) { let _ = f.set_paused(false); k.paused_to_quit = None; }
        let joined = f.joined();
        let adopted = k.adopted == Some(true);
        k.adopted = Some(true);
        let _ = k.write(&host::kept_file());
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let service = if joined { gio::spawn_blocking(host::service).await.ok().flatten() } else { None };
            if let Launch::Start | Launch::Adopt = lifecycle::launch(joined, service, adopted) {
                let (ok, said) = gio::spawn_blocking(|| host::serve(&host::settings())).await.unwrap_or((false, String::new()));
                if !ok { if let Some(a) = me.upgrade() { a.say(&format!("Not started: {said}")) } }
            }
        });
    }

    fn quit(self: &Rc<Self>) {
        let running = self.seen.borrow().running();
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let service = gio::spawn_blocking(host::service).await.ok().flatten();
            let Some(a) = me.upgrade() else { return };
            match lifecycle::quit(service, running) {
                Quit::Now { stop } => {
                    if stop { let _ = gio::spawn_blocking(|| host::stop(false)).await; }
                    a.app.quit();
                }
                Quit::Ask { running } => a.ask_quit(running),
            }
        });
    }

    fn ask_quit(self: &Rc<Self>, running: usize) {
        let (title, detail, buttons) = lifecycle::question(running, COMPUTER);
        let d = adw::AlertDialog::new(Some(&title), Some(&detail));
        d.add_responses(&[("cancel", buttons[2]), ("stop", buttons[1]), ("wait", buttons[0])]);
        d.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
        d.set_response_appearance("wait", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("wait"));
        d.set_close_response("cancel");
        let me = Rc::downgrade(self);
        d.connect_response(None, move |_, r| {
            let Some(a) = me.upgrade() else { return };
            match r {
                "wait" => {
                    let f = host::folder();
                    if !f.paused() { let mut k = host::kept(); k.paused_to_quit = Some(true); let _ = k.write(&host::kept_file()); let _ = f.set_paused(true); }
                    a.quitting.set(true);
                    a.refresh();
                }
                "stop" => {
                    let app = a.app.clone();
                    glib::spawn_future_local(async move { let _ = gio::spawn_blocking(|| host::stop(true)).await; app.quit(); });
                }
                _ => {}
            }
        });
        self.window.present();
        d.present(Some(&self.window));
    }

    /// Waiting to quit: once no job runs, its service stopped (and the pause made to quit taken back), then quits.
    fn quit_when_finished(self: &Rc<Self>) {
        if !self.quitting.get() || self.seen.borrow().running() > 0 { return }
        self.quitting.set(false);
        let app = self.app.clone();
        glib::spawn_future_local(async move {
            let _ = gio::spawn_blocking(|| host::stop(false)).await;
            let mut k = host::kept();
            if k.paused_to_quit.take() == Some(true) { let _ = host::folder().set_paused(false); let _ = k.write(&host::kept_file()); }
            app.quit();
        });
    }

    /// Keeps running after all: the wait to quit undone.
    fn keep_running(self: &Rc<Self>) {
        self.quitting.set(false);
        let mut k = host::kept();
        if k.paused_to_quit.take() == Some(true) { let _ = host::folder().set_paused(false); let _ = k.write(&host::kept_file()); }
        self.refresh();
    }

    fn pause(self: &Rc<Self>) {
        let f = host::folder();
        if let Err(e) = f.set_paused(!f.paused()) { self.say(&e.to_string()) }
        self.refresh();
    }

    fn start(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let (ok, said) = gio::spawn_blocking(|| host::serve(&host::settings())).await.unwrap_or((false, String::new()));
            if let Some(a) = me.upgrade() { if !ok { a.say(&said) } a.refresh() }
        });
    }

    // MARK: drawing

    fn refresh(self: &Rc<Self>) {
        *self.seen.borrow_mut() = Seen::read();
        let seen = self.seen.borrow();
        let now = seen.now(self.quitting.get());
        let (state, _) = now.state();
        let n = now.count();
        if let Some(t) = self.tray.borrow().as_ref() {
            let (icon, paused, can) = (now.look().icon(), seen.paused, seen.joined && seen.fresh && !self.quitting.get());
            let said = if n > 0 { format!("{state} · {n} job{}", if n == 1 { "" } else { "s" }) } else { state.clone() };
            t.update(move |t| { t.icon = icon; t.state = said; t.paused = paused; t.can_pause = can; });
        }
        drop(seen);
        self.draw_live();
    }

    /// The pages that show what the host says now: drawn again when what they show changes.
    fn draw_live(self: &Rc<Self>) {
        let seen = self.seen.borrow();
        let key = format!("{}|{}|{}|{:?}|{:?}|{}", seen.joined, seen.fresh, self.quitting.get(), seen.status, seen.joining, seen.paused);
        let logs = host::folder().0.join("logs");
        let recent_key = std::fs::read_dir(&logs).map(|d| d.flatten().filter_map(|e| e.metadata().ok()?.modified().ok()).max().map(|t| format!("{t:?}")).unwrap_or_default()).unwrap_or_default();
        drop(seen);
        let mut drawn = self.drawn.borrow_mut();
        for (page, k) in [(Page::ThisComputer, key.clone()), (Page::Workspaces, key.clone()), (Page::General, key.clone()), (Page::Recent, format!("{recent_key}|{key}"))] {
            // (Times said as "for 3m 10s" move on: the running jobs' page each time.)
            if drawn.get(&page) == Some(&k) && page != Page::ThisComputer { continue }
            if drawn.get(&page) == Some(&k) && self.seen.borrow().running() == 0 { continue }
            drawn.insert(page, k);
            match page {
                Page::ThisComputer => self.draw_this(),
                Page::Workspaces => self.draw_workspaces(),
                Page::General => self.draw_general(),
                _ => self.draw_recent(),
            }
        }
    }

    fn draw_this(self: &Rc<Self>) {
        let b = self.page_box(Page::ThisComputer);
        clear(&b);
        b.append(&page_title(Page::ThisComputer));
        let seen = self.seen.borrow();
        let now = seen.now(self.quitting.get());
        let (state, t) = now.state();
        let m = host::machine();
        let head = group("");
        let me = row(&host::machine_name(), &format!("{} cores · {} GB RAM", m.cpus, m.memory_gb));
        me.add_prefix(&gtk::Image::builder().icon_name("dev.superci.SuperCI-computer-symbolic").pixel_size(32).build());
        let s = label(&state, &["heading"]);
        s.set_wrap(false);
        tone(&s, t);
        me.add_suffix(&s);
        head.add(&me);
        // (What its jobs start from, while it is being made: how far.)
        if let Some(i) = seen.status.as_ref().filter(|s| seen.fresh && s.getting_ready()).and_then(|s| s.image.as_ref()) {
            let (far, words) = i.progress();
            let r = row("Getting the image jobs start from", &format!("{words} · Once, then a job starts in seconds."));
            let bar = gtk::ProgressBar::builder().valign(gtk::Align::Center).width_request(160).build();
            match far { Some(f) => bar.set_fraction(f), None => { r.add_suffix(&gtk::Spinner::builder().spinning(true).build()); bar.set_visible(false) } }
            r.add_suffix(&bar);
            head.add(&r);
        }
        b.append(&head);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let a = Rc::downgrade(self);
        let on = move |f: fn(&Rc<App>)| { let a = a.clone(); move |_: &gtk::Button| if let Some(a) = a.upgrade() { f(&a) } };
        if seen.joined && seen.fresh {
            if self.quitting.get() {
                let k = button("Keep Running", &["pill"]); k.connect_clicked(on(App::keep_running)); actions.append(&k);
            } else {
                let p = button(if seen.paused { "Resume" } else { "Pause" }, &["pill"]); p.connect_clicked(on(App::pause)); actions.append(&p);
            }
        } else if seen.joined {
            let s = button("Start", &["pill", "suggested-action"]); s.connect_clicked(on(App::start)); actions.append(&s);
        } else {
            let p = button(&format!("Pair this {COMPUTER}"), &["pill", "suggested-action"]); p.connect_clicked(on(App::pair)); actions.append(&p);
        }
        let r = button("Recent jobs", &["pill"]);
        let a2 = Rc::downgrade(self);
        r.connect_clicked(move |_| if let Some(a) = a2.upgrade() { a.show(Page::Recent) });
        actions.append(&r);
        b.append(&actions);
        if let Some(j) = &seen.joining {
            let g = group("Pairing");
            let code = row(j.code.as_deref().unwrap_or("…"), "Approve on your dashboard: Providers → Your computers, or superci hosts approve.");
            code.add_css_class("property");
            let copy = button("Copy", &["flat"]);
            let c = j.code.clone().unwrap_or_default();
            copy.connect_clicked(move |w| w.clipboard().set_text(&c));
            code.add_suffix(&copy);
            g.add(&code);
            b.append(&g);
        }
        if let Some(s) = seen.status.as_ref().filter(|_| seen.fresh) {
            let free = s.room.as_ref().and_then(|r| r.free_disk_gb);
            let notes = s.room.as_ref().and_then(|r| r.notes.clone()).unwrap_or_default();
            let (loud, known): (Vec<&Lack>, Vec<&Lack>) = s.lacks().into_iter().partition(|l| l.bad());
            // (What keeps jobs from coming, and what is up here; then what is only worth knowing.)
            if !loud.is_empty() || !notes.is_empty() {
                let g = group("Needs a look");
                for l in loud { g.add(&self.lack_row(l)) }
                for n in &notes {
                    let i = Issue::of(n, free);
                    let r = row(&i.title, &i.detail);
                    r.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
                    for fix in i.fixes {
                        let f = button(&fix.fixing(COMPUTER), &["flat"]);
                        let a = Rc::downgrade(self);
                        f.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.show(fix) });
                        r.add_suffix(&f);
                    }
                    g.add(&r);
                }
                b.append(&g);
            }
            if !known.is_empty() {
                let g = group("");
                for l in known { g.add(&self.lack_row(l)) }
                b.append(&g);
            }
            let running = s.running.clone().unwrap_or_default();
            let g = group("Active jobs");
            if running.is_empty() { g.add(&row(now.no_jobs(), "")) }
            for j in running {
                let mut sub = vec![j.repo.clone().unwrap_or_default(), format!("{} CPUs · {} GB", j.cpu, j.memory_mb / 1024)];
                if let Some(ms) = j.started_ms { sub.push(format!("for {}", since(ms, now_ms()))) }
                let r = row(j.title.as_deref().unwrap_or(&j.name), &sub.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
                r.add_prefix(&gtk::Spinner::builder().spinning(true).build());
                if let Some(steps) = j.steps.clone() {
                    let log = button("Log", &["flat"]);
                    let (a, title, repo) = (Rc::downgrade(self), j.title.clone().unwrap_or_else(|| j.name.clone()), j.repo.clone().unwrap_or_default());
                    log.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.show_log(&title, &repo, superci_app_model::log::Source::running(&steps), None) });
                    r.add_suffix(&log);
                }
                g.add(&r);
            }
            b.append(&g);
            let rows = superci_app_model::view::allocated(s);
            if !rows.is_empty() {
                let g = group("Room for jobs");
                for r in rows { g.add(&row(&r.title, &r.detail)) }
                let edit = button("Resources", &["flat"]);
                let a = Rc::downgrade(self);
                edit.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.show(Page::Resources) });
                g.set_header_suffix(Some(&edit));
                b.append(&g);
            }
        }
    }

    /// What is left until a workspace's jobs come here, with the page of its dashboard's where it is done.
    fn lack_row(self: &Rc<Self>, l: &Lack) -> adw::ActionRow {
        let r = row(&l.title, &l.detail);
        r.add_prefix(&gtk::Image::from_icon_name(if l.bad() { "dialog-warning-symbolic" } else { "dialog-information-symbolic" }));
        if let Some(f) = self.page_button(l, &["flat"]) { r.add_suffix(&f) }
        r
    }

    /// The button of what is left: a page of its dashboard's, or one of this app's own.
    fn page_button(self: &Rc<Self>, l: &Lack, classes: &[&str]) -> Option<gtk::Button> {
        if let Some((label, page)) = l.here() {
            let (b, a) = (button(label, classes), Rc::downgrade(self));
            b.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.show(page) });
            return Some(b);
        }
        let (label, page) = l.way()?;
        let (b, a, page) = (button(&format!("{label} ↗"), classes), Rc::downgrade(self), page.to_string());
        b.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.open_uri(&page) });
        Some(b)
    }

    fn draw_recent(self: &Rc<Self>) {
        let b = self.page_box(Page::Recent);
        clear(&b);
        b.append(&page_title(Page::Recent));
        let jobs = RecentJob::read(&host::folder().0.join("logs"));
        let g = group("");
        g.set_description(Some("The latest jobs this computer ran, from the consoles it keeps."));
        if jobs.is_empty() { g.add(&row("No jobs yet", "Jobs this computer runs show here.")) }
        let now = (now_ms() / 1000) as i64;
        for j in jobs {
            let mut sub = vec![j.result.word().to_string(), superci_app_model::recent::ago(now - j.started)];
            if let Some(s) = j.seconds { sub.push(took(s)) }
            if let Some(src) = &j.source { sub.push(src.clone()) }
            if let Some(e) = j.github_estimate() { sub.push(format!("${e:.3} on GitHub")) }
            let r = row(&j.name, &sub.join(" · "));
            let icon = match j.result { Outcome::Passed => "passed", Outcome::Failed => "failed", Outcome::Cancelled => "cancelled", Outcome::Unknown => "unknown" };
            let mark = gtk::Image::from_icon_name(&format!("{APP_ID}-{icon}-symbolic"));
            mark.add_css_class(match j.result { Outcome::Passed => "success", Outcome::Failed => "error", _ => "dim-label" });
            r.add_prefix(&mark);
            if let Some(alloc) = &j.allocation { r.set_tooltip_text(Some(alloc)) }
            let log = button("Log", &["flat"]);
            let (a, j2, under) = (Rc::downgrade(self), j.clone(), sub.join(" · "));
            log.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.show_log(&j2.name, &under, superci_app_model::log::Source::ended(&j2.log), j2.run.clone()) });
            r.add_suffix(&log);
            if let Some(run) = j.run.clone() {
                let open = button("Run", &["flat"]);
                let a = Rc::downgrade(self);
                open.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.open_uri(&run) });
                r.add_suffix(&open);
            }
            g.add(&r);
        }
        b.append(&g);
    }

    fn draw_workspaces(self: &Rc<Self>) {
        let b = self.page_box(Page::Workspaces);
        clear(&b);
        b.append(&page_title(Page::Workspaces));
        let seen = self.seen.borrow();
        let g = group("");
        let add = button("Add workspace", &["flat"]);
        let a = Rc::downgrade(self);
        add.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.pair() });
        g.set_header_suffix(Some(&add));
        let cis = if seen.fresh { seen.status.as_ref().and_then(|s| s.joins.clone()).unwrap_or_default() } else { vec![] };
        if cis.is_empty() {
            g.add(&if seen.joined { row("No workspace answers yet", "The host lists them once it runs.") } else { row("Not in a workspace", "Pair this computer to take a workspace's jobs.") });
        } else {
            g.set_description(Some("All workspaces share this computer's limits and pause state."));
        }
        for ci in &cis {
            let r = row(ci.title(), &ci.plane);
            // (Paired, not connected: whether its jobs reach it is another matter, said on this computer's page.)
            let s = label(if ci.answers() { "Paired" } else { "Can't reach it" }, &[]);
            tone(&s, if ci.answers() { Tone::Good } else { Tone::Warn });
            r.add_suffix(&s);
            g.add(&r);
        }
        b.append(&g);
        if seen.joined {
            let leave = button(if cis.len() > 1 { "Leave all workspaces…" } else { "Leave workspace…" }, &["destructive-action", "pill"]);
            leave.set_halign(gtk::Align::Start);
            let a = Rc::downgrade(self);
            leave.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.leave() });
            b.append(&leave);
        }
    }

    fn leave(self: &Rc<Self>) {
        let many = self.seen.borrow().status.as_ref().and_then(|s| s.joins.as_ref()).is_some_and(|j| j.len() > 1);
        let d = adw::AlertDialog::new(Some(if many { "Leave every workspace?" } else { "Leave this workspace?" }), Some("Its jobs stop and this computer's key, images and caches are removed."));
        d.add_responses(&[("cancel", "Cancel"), ("leave", "Leave")]);
        d.set_response_appearance("leave", adw::ResponseAppearance::Destructive);
        d.set_close_response("cancel");
        let me = Rc::downgrade(self);
        d.connect_response(Some("leave"), move |_, _| {
            let me = me.clone();
            glib::spawn_future_local(async move {
                let (ok, out) = gio::spawn_blocking(|| host::run(&["delete", "--confirm"])).await.unwrap_or((false, String::new()));
                if let Some(a) = me.upgrade() { a.say(if ok { "This computer left. Its images and caches were removed." } else { &out }); a.refresh() }
            });
        });
        d.present(Some(&self.window));
    }

    fn draw_general(self: &Rc<Self>) {
        let b = self.page_box(Page::General);
        clear(&b);
        b.append(&page_title(Page::General));
        let seen = self.seen.borrow();
        let host_v = seen.status.as_ref().filter(|_| seen.fresh).and_then(|s| s.version.clone());
        let g = group("SuperCI");
        let v = row(&versions(Some(VERSION), host_v.as_deref()), "SuperCI Host updates itself with your control plane.");
        g.add(&v);
        match AppVersion::of(host_v.as_deref(), Some(VERSION), Some(VERSION)) {
            AppVersion::Available(n) => {
                let r = row(&format!("SuperCI {n} is out"), "Update with your package manager, or download it from the release.");
                let get = button("Download", &["flat"]);
                let a = Rc::downgrade(self);
                get.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.open_uri("https://github.com/supercorp-ai/superci/releases/latest") });
                r.add_suffix(&get);
                g.add(&r);
            }
            AppVersion::Restart(_) | AppVersion::Current => {}
        }
        let login = adw::SwitchRow::builder().title("Open at login").subtitle("SuperCI runs jobs while it is open.").active(host::autostart_file().exists()).build();
        let a = Rc::downgrade(self);
        login.connect_active_notify(move |s| if let Err(e) = host::set_autostart(s.is_active()) { if let Some(a) = a.upgrade() { a.say(&e.to_string()) } });
        g.add(&login);
        let log = row("Host log", &host::folder().0.join("host.log").display().to_string());
        let open = button("Open", &["flat"]);
        let a = Rc::downgrade(self);
        open.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.open_path(&host::folder().0.join("host.log")) });
        log.add_suffix(&open);
        g.add(&log);
        b.append(&g);
        let q = button("Quit SuperCI", &["pill"]);
        q.set_halign(gtk::Align::Start);
        let a = Rc::downgrade(self);
        q.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.quit() });
        b.append(&q);
    }

    /// Resources, and Images & cache: what this computer gives jobs, saved to the host when Save is pressed.
    fn draw_settings(self: &Rc<Self>) {
        let s = host::settings();
        let m = host::machine();
        let draft = Rc::new(RefCell::new(s.clone()));
        // (How many fit, as the numbers change, before they are saved.)
        let counts: [gtk::Label; 3] = [label("", &["heading"]), label("", &["heading"]), label("", &["dim-label"])];
        // (A count is one line, however narrow its place.)
        counts[..2].iter().for_each(|c| c.set_wrap(false));
        // (And what makes room for the jobs that get none by the cores and memory given, on a computer that has them.)
        let (make, words) = (button("", &[]), label("", &[]));
        words.set_wrap(true);
        make.set_child(Some(&words));
        make.set_halign(gtk::Align::Start);
        let fits = {
            let (d, me, [private, public, held], make) = (draft.clone(), Rc::downgrade(self), counts.clone(), make.clone());
            Rc::new(move || {
                let Some(a) = me.upgrade() else { return };
                let seen = a.seen.borrow();
                let f = superci_app_model::api::fits(&d.borrow(), m, COMPUTER, seen.status.as_ref().filter(|_| seen.fresh));
                private.set_label(&f.private);
                public.set_label(&f.public);
                held.set_label(f.held.as_deref().unwrap_or_default());
                held.set_visible(f.held.is_some());
                words.set_label(f.make.as_ref().map_or("", |(_, said)| said));
                make.set_visible(f.make.is_some());
            })
        };
        let spin = |title: &str, sub: &str, v: u32, lo: u32, hi: u32, set: fn(&mut Settings, u32)| {
            let r = adw::SpinRow::with_range(lo as f64, hi.max(lo) as f64, 1.0);
            r.set_title(title);
            if !sub.is_empty() { r.set_subtitle(sub) }
            r.set_value(v as f64);
            let (d, fits) = (draft.clone(), fits.clone());
            r.connect_value_notify(move |r| { set(&mut d.borrow_mut(), r.value() as u32); fits() });
            r
        };
        let b = self.page_box(Page::Resources);
        clear(&b);
        b.append(&page_title(Page::Resources));
        let total = group("All jobs together");
        total.set_description(Some(&format!("This computer has {} cores and {} GB of memory.", m.cpus, m.memory_gb)));
        let (cores, memory) = (spin("Cores", "", s.total.cpus, 1, m.cpus, |s, v| s.total.cpus = v), spin("Memory", "GB", s.total.memory_gb, 2, m.memory_gb, |s, v| s.total.memory_gb = v));
        total.add(&cores);
        total.add(&memory);
        total.add(&spin("Job disks", &format!("GB. {}", superci_app_model::JOB_DISKS), s.total_disk_gb, 14, 16000, |s, v| s.total_disk_gb = v));
        total.add(&spin("Jobs at once", "", s.jobs, 1, 16, |s, v| s.jobs = v));
        b.append(&total);
        let each = group("Limits for each job");
        let (job_cores, job_memory) = (spin("Cores", "", s.cpus, 1, m.cpus, |s, v| s.cpus = v), spin("Memory", "GB", s.memory_gb, 2, m.memory_gb, |s, v| s.memory_gb = v));
        each.add(&job_cores);
        each.add(&job_memory);
        each.add(&spin("Disk", "GB", s.disk_gb, 14, 1000, |s, v| s.disk_gb = v));
        let fit = group("How many jobs fit at once");
        fit.set_description(Some(superci_app_model::GITHUB_SIZES));
        for (n, (title, sub)) in counts.iter().zip([("Private GitHub repository", "2 cores · 8 GB of memory"), ("Public GitHub repository", "4 cores · 16 GB of memory")]) {
            let r = row(title, sub);
            r.add_suffix(n);
            fit.add(&r);
        }
        b.append(&fit);
        let d = draft.clone();
        make.connect_clicked(move |_| {
            let mut s = d.borrow().clone();
            let Some(more) = s.room_to_make(m) else { return };
            s.allow_job(m, more.public);
            // (Each row sets its own number, and what fits is said again.)
            for (row, v) in [(&cores, s.total.cpus), (&memory, s.total.memory_gb), (&job_cores, s.cpus), (&job_memory, s.memory_gb)] { row.set_value(v as f64) }
        });
        // (Why some do not fit, and what allows them, right under those that do not: in sight as the page opens.)
        b.append(&counts[2]);
        b.append(&make);
        b.append(&each);
        fits();
        b.append(&self.save_button(draft.clone()));
        let b = self.page_box(Page::Images);
        clear(&b);
        b.append(&page_title(Page::Images));
        let g = group("");
        let image = adw::ComboRow::builder().title("Image").subtitle(superci_app_model::image_words(std::env::consts::ARCH)).model(&gtk::StringList::new(&["Full", "Slim"])).selected(u32::from(s.slim)).build();
        let d = draft.clone();
        image.connect_selected_notify(move |r| d.borrow_mut().slim = r.selected() == 1);
        g.add(&image);
        let sizes = [0u32, 10, 25, 50, 100, 250];
        let cache = adw::ComboRow::builder().title("Caches and artifacts").subtitle("The most disk space they can use. Automatic uses up to half the free space and leaves at least 30 GB.")
            .model(&gtk::StringList::new(&["Automatic", "10 GB", "25 GB", "50 GB", "100 GB", "250 GB"])).selected(sizes.iter().position(|c| *c == s.cache_gb).unwrap_or(0) as u32).build();
        let d = draft.clone();
        cache.connect_selected_notify(move |r| d.borrow_mut().cache_gb = sizes[r.selected() as usize]);
        g.add(&cache);
        b.append(&g);
        // (What all of it takes, as the host said last. The image not chosen any more goes once the other is made.)
        let seen = self.seen.borrow();
        if let Some(s) = seen.status.as_ref().filter(|_| seen.fresh) {
            let takes = s.takes.map(|t| t.parts()).unwrap_or_default();
            if !takes.is_empty() {
                let g = group("On this disk now");
                if let Some(r) = superci_app_model::view::allocated(s).last() { g.set_description(Some(&format!("{}.", r.detail))) }
                for (title, bytes) in takes { let r = row(title, ""); r.add_suffix(&label(&superci_app_model::gb(bytes), &["heading"])); g.add(&r) }
                b.append(&g);
            }
        }
        drop(seen);
        b.append(&self.save_button(draft));
    }

    fn save_button(self: &Rc<Self>, draft: Rc<RefCell<Settings>>) -> gtk::Button {
        let save = button("Save", &["pill", "suggested-action"]);
        save.set_halign(gtk::Align::End);
        let a = Rc::downgrade(self);
        save.connect_clicked(move |_| {
            let Some(a) = a.upgrade() else { return };
            let s = draft.borrow().clone();
            if !s.valid() { a.say("Each job's cores and memory must fit in what all jobs get, and job disks need 14 to 16000 GB."); return }
            let mut k = host::kept();
            s.save(&mut k);
            if let Err(e) = k.write(&host::kept_file()) { a.say(&e.to_string()); return }
            let joined = a.seen.borrow().joined;
            let me = Rc::downgrade(&a);
            glib::spawn_future_local(async move {
                let (ok, said) = if joined { gio::spawn_blocking(move || host::serve(&s)).await.unwrap_or((false, String::new())) } else { (true, String::new()) };
                if let Some(a) = me.upgrade() { a.say(if ok { "Saved." } else { &said }); a.draw_settings() }
            });
        });
        save
    }

    /// Pairing: the control plane's address (a superci://join link fills it) and this computer's name; then the code
    /// to approve, until it is approved, refused, cancelled or expires.
    fn pair(self: &Rc<Self>) {
        let d = adw::Dialog::builder().title(format!("Pair this {COMPUTER}")).content_width(420).build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_top(12); body.set_margin_bottom(24); body.set_margin_start(24); body.set_margin_end(24);
        let fields = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        let plane = adw::EntryRow::builder().title("Control plane address").text(self.linked.borrow_mut().take().unwrap_or_default()).build();
        let name = adw::EntryRow::builder().title("Computer name").text(host::machine_name()).build();
        fields.append(&plane); fields.append(&name);
        // (The form stays, out of sight, while its code waits: a join that ends without this computer in comes back to it.)
        let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.append(&form);
        form.append(&label("Paste the address from your dashboard: Providers, Your computers, Add a computer. On SuperCI Cloud, the address of any page of your workspace works.", &["dim-label"]));
        form.append(&fields);
        let said = label("", &["warning"]);
        said.set_visible(false);
        form.append(&said);
        let go = button("Get pairing code", &["pill", "suggested-action"]);
        go.set_halign(gtk::Align::Center);
        form.append(&go);
        // (Where a workspace's address is, until there is one here.)
        let cloud = button("Open SuperCI Cloud ↗", &["flat"]);
        cloud.set_halign(gtk::Align::Center);
        { let a = Rc::downgrade(self); cloud.connect_clicked(move |_| if let Some(a) = a.upgrade() { a.open_uri("https://superci.dev/cloud") }); }
        form.append(&cloud);
        let check = { let go = go.clone(); move |p: &adw::EntryRow| { let is = superci_app_model::api::is_address(&p.text()); go.set_sensitive(is); cloud.set_visible(!is) } };
        check(&plane);
        plane.connect_changed(check);
        let tool = adw::ToolbarView::new();
        tool.add_top_bar(&adw::HeaderBar::new());
        tool.set_content(Some(&body));
        d.set_child(Some(&tool));
        // (Enter in either field is the button's press.)
        plane.set_activates_default(true);
        name.set_activates_default(true);
        d.set_default_widget(Some(&go));
        d.set_focus(Some(&plane));
        let me = Rc::downgrade(self);
        let dialog = d.clone();
        go.connect_clicked(move |go| {
            let Some(a) = me.upgrade() else { return };
            go.set_sensitive(false);
            go.set_label("Asking…");
            let (p, n) = (plane.text().trim().to_string(), name.text().trim().to_string());
            // (Not let in: what was typed again, with why, to try once more.)
            let back = { let (d, plane, form, said, go) = (dialog.clone(), plane.clone(), form.clone(), said.clone(), go.clone()); move |why: &str| {
                said.set_label(why);
                said.set_visible(true);
                go.set_sensitive(true);
                go.set_label("Get pairing code");
                form.set_visible(true);
                // (GTK takes Enter from a button that goes out of sight, and gives it back to none. The address asks for
                // the keys itself: given to its row, nothing is typed anywhere.)
                d.set_default_widget(gtk::Widget::NONE);
                d.set_default_widget(Some(&go));
                plane.grab_focus();
            } };
            match host::join(&p, &n) {
                Err(e) => back(&e.to_string()),
                Ok(child) => {
                    *a.pairing.borrow_mut() = Some(child);
                    form.set_visible(false);
                    a.waiting(&dialog, &body, &p, back);
                }
            }
        });
        let me = Rc::downgrade(self);
        d.connect_closed(move |_| if let Some(a) = me.upgrade() { if let Some(mut c) = a.pairing.borrow_mut().take() { let _ = c.kill(); let _ = c.wait(); } });
        self.window.present();
        d.present(Some(&self.window));
    }

    /// The code to approve and the time it has left, until the join ends: then served, or `back` with why not.
    fn waiting(self: &Rc<Self>, d: &adw::Dialog, body: &gtk::Box, plane: &str, back: impl Fn(&str) + 'static) {
        let wait = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.append(&wait);
        let title = label("Approve on your dashboard", &["title-2"]);
        title.set_halign(gtk::Align::Center);
        let hint = label("Providers → Your computers, or superci hosts approve.", &["dim-label"]);
        hint.set_halign(gtk::Align::Center);
        let code = label("…", &["title-1", "monospace"]);
        code.set_halign(gtk::Align::Center);
        code.set_selectable(true);
        let left = label("Waiting for approval", &["dim-label", "numeric"]);
        left.set_halign(gtk::Align::Center);
        let copy = button("Copy", &["pill"]);
        copy.set_halign(gtk::Align::Center);
        { let code = code.clone(); copy.connect_clicked(move |w| w.clipboard().set_text(&code.label())); }
        for w in [title.upcast_ref::<gtk::Widget>(), hint.upcast_ref(), code.upcast_ref(), left.upcast_ref(), copy.upcast_ref()] { wait.append(w) }
        // (Else the code has the keys, and their mark before its first letter reads as one more.)
        d.set_focus(Some(&copy));
        let back = { let (body, wait) = (body.clone(), wait.clone()); Rc::new(move |why: &str| { body.remove(&wait); back(why) }) };
        let (me, d, plane, body) = (Rc::downgrade(self), d.clone(), plane.to_string(), body.clone());
        glib::timeout_add_seconds_local(1, move || {
            let Some(a) = me.upgrade() else { return glib::ControlFlow::Break };
            if let Some(j) = host::folder().joining(now_ms()).filter(|j| j.plane.as_deref() == Some(plane.as_str())) {
                code.set_label(j.code.as_deref().unwrap_or("…"));
                let s = (j.at_ms.unwrap_or(0) + 600_000).saturating_sub(now_ms()) / 1000;
                left.set_label(&format!("Waiting for approval · expires in {}:{:02}", s / 60, s % 60));
            }
            let mut slot = a.pairing.borrow_mut();
            let Some(child) = slot.as_mut() else { return glib::ControlFlow::Break };
            let Ok(Some(status)) = child.try_wait() else { return glib::ControlFlow::Continue };
            let child = slot.take().unwrap();
            drop(slot);
            let out = child.wait_with_output().map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))).unwrap_or_default();
            if !status.success() { back(out.trim().lines().last().filter(|l| !l.is_empty()).unwrap_or("Not paired.")); return glib::ControlFlow::Break }
            let (d, me, plane, body, back) = (d.clone(), Rc::downgrade(&a), plane.clone(), body.clone(), back.clone());
            let host_there = superci_app_model::api::joined_as(&out).to_string();
            code.set_visible(false);
            copy.set_visible(false);
            left.set_label("Paired. Asking what is left to do…");
            glib::spawn_future_local(async move {
                // (Served already: that serve takes this workspace on.)
                let serving = host::folder().status(now_ms()).1;
                let (ok, why) = if serving { (true, String::new()) } else { gio::spawn_blocking(|| host::serve(&host::settings())).await.unwrap_or((false, String::new())) };
                // (What is left there, once its workspace says so: one from before never does.)
                let since = now_ms();
                let is = loop {
                    let (status, fresh) = host::folder().status(now_ms());
                    let is = JustIn::of(status.as_ref().filter(|_| fresh), &plane, &host_there);
                    if !ok || is.said || now_ms().saturating_sub(since) > SAYS_MS { break is }
                    glib::timeout_future_seconds(1).await;
                };
                if let Some(a) = me.upgrade() { if ok { a.paired(&d, &body, &is) } else { back(&why) } a.refresh() }
            });
            glib::ControlFlow::Break
        });
    }

    /// Paired: the one thing left until its jobs come here, with the page where it is done; or that nothing is.
    fn paired(self: &Rc<Self>, d: &adw::Dialog, body: &gtk::Box, is: &JustIn) {
        clear(body);
        let line = |text: &str, class: &str| { let l = label(text, &[class]); l.set_halign(gtk::Align::Center); l.set_justify(gtk::Justification::Center); l.set_wrap(true); body.append(&l) };
        line(&match &is.title { Some(t) => format!("This {COMPUTER} is in {t}"), None => format!("This {COMPUTER} is paired") }, "title-2");
        match &is.left {
            Some(l) => {
                line("One thing is left to set up.", "dim-label");
                line(&l.title, "heading");
                line(&l.detail, "body");
                if let Some(b) = self.page_button(l, &["pill", "suggested-action"]) {
                    b.set_halign(gtk::Align::Center);
                    // (A page of this window's, behind the dialog.)
                    if l.here().is_some() { let d = d.clone(); b.connect_clicked(move |_| { d.close(); }); }
                    body.append(&b)
                }
            }
            None => line(if is.making { "Its jobs can run here once the image they start from is made. That happens once, by itself, and takes a while." } else { "Its jobs can run here now." }, "body"),
        }
        let close = button(if is.left.is_some() { "Later" } else { "Done" }, &["pill"]);
        close.set_halign(gtk::Align::Center);
        let d = d.clone();
        close.connect_clicked(move |_| { d.close(); });
        body.append(&close);
    }
}

fn name(p: Page) -> &'static str {
    match p { Page::ThisComputer => "this", Page::Recent => "recent", Page::Resources => "resources", Page::Images => "images", Page::Workspaces => "workspaces", Page::General => "general" }
}

#[cfg(test)]
mod tests {
    /// The icons and font the app draws with are beside its source, where the packages take them from.
    #[test]
    fn its_icons_and_font_are_there() {
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for icon in ["computer", "passed", "failed", "cancelled", "unknown"] {
            let f = here.join(format!("data/icons/{}-{icon}-symbolic.svg", super::APP_ID));
            assert!(std::fs::read_to_string(&f).is_ok_and(|s| s.starts_with("<svg ")), "{}", f.display());
        }
        assert!(here.join("../fonts/InterVariable.ttf").is_file());
        for css in [include_str!("../data/light.css"), include_str!("../data/dark.css")] {
            // (Each colour the shapes use is defined in both appearances.)
            for name in include_str!("../data/style.css").split('@').skip(1).filter_map(|w| w.split(|c: char| !(c.is_alphanumeric() || c == '_')).next()) {
                if name.starts_with("super_") || name.ends_with("_color") { assert!(css.contains(&format!("@define-color {name} ")), "{name}") }
            }
        }
    }
}
