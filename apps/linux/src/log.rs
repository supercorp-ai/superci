//! A job's log in the window, as the dashboard's job page: its steps, each with how it went, its time and its lines, to
//! open, search and copy; followed as they are written while the job runs (`superci_app_model::log`).
use crate::{button, clear, label, APP_ID};
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use superci_app_model::log::{lines, steps, time, Source, Step};

/// The most lines a step shows (its last).
const SHOWN: usize = 5000;

pub struct LogPage {
    source: Source,
    steps: RefCell<Vec<Step>>,
    read: Cell<bool>,
    open: RefCell<HashSet<usize>>,
    /// Steps the person opened or closed: not opened or closed for them again.
    touched: RefCell<HashSet<usize>>,
    list: gtk::Box,
    find: gtk::SearchEntry,
    scroll: gtk::ScrolledWindow,
}

/// How a step went, as its mark's name and its colour.
fn mark(state: &str) -> (&'static str, &'static str) {
    match state { "success" => ("passed", "success"), "failure" => ("failed", "error"), "console" => ("computer", "dim-label"), _ => ("cancelled", "dim-label") }
}

impl LogPage {
    /// The page's parts put in `into` (its list scrolled by `scroll`): its search, its Copy, then the steps.
    pub fn new(source: Source, into: &gtk::Box, scroll: &gtk::ScrolledWindow) -> Rc<LogPage> {
        let find = gtk::SearchEntry::builder().placeholder_text("Find in the log").hexpand(true).build();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 5);
        let p = Rc::new(LogPage { source, steps: RefCell::default(), read: Cell::new(false), open: RefCell::default(), touched: RefCell::default(), list, find, scroll: scroll.clone() });
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.append(&p.find);
        let copy = button("Copy", &[]);
        let me = Rc::downgrade(&p);
        copy.connect_clicked(move |b| if let Some(p) = me.upgrade() { b.clipboard().set_text(&p.text()); b.set_label("Copied") });
        bar.append(&copy);
        into.append(&bar);
        into.append(&p.list);
        let me = Rc::downgrade(&p);
        p.find.connect_search_changed(move |_| if let Some(p) = me.upgrade() { p.draw() });
        p.look();
        p
    }

    fn running(&self) -> bool { self.source.console.is_none() }

    /// Its steps now (again as it runs), drawn when they changed. A failed step and the one running are open.
    pub fn look(self: &Rc<Self>) {
        if self.read.get() && !self.running() { return }
        let now = steps(&self.source).0;
        if self.read.replace(true) && now == *self.steps.borrow() { return }
        for (i, s) in now.iter().enumerate().filter(|(i, _)| !self.touched.borrow().contains(i)) {
            if s.state == "failure" || s.state == "running" || now.len() == 1 { self.open.borrow_mut().insert(i); } else { self.open.borrow_mut().remove(&i); }
        }
        *self.steps.borrow_mut() = now;
        self.draw();
        // (A running job's newest lines in sight, once they are laid out.)
        if self.running() && self.find.text().is_empty() {
            let v = self.scroll.vadjustment();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || v.set_value(v.upper()));
        }
    }

    /// The whole log as text (without what the machine said, unless that is all there is).
    fn text(&self) -> String {
        let steps = self.steps.borrow();
        steps.iter().filter(|s| s.state != "console" || steps.len() == 1).flat_map(|s| lines(&self.source, s, "", usize::MAX).0)
            .map(|l| l.text.iter().map(|p| p.text.as_str()).chain(["\n"]).collect::<String>()).collect()
    }

    fn draw(self: &Rc<Self>) {
        clear(&self.list);
        let find = self.find.text().trim().to_string();
        for (i, s) in self.steps.borrow().iter().enumerate() {
            let has = s.to > s.from;
            let open = has && (!find.is_empty() || self.open.borrow().contains(&i));
            let got = if open { Some(lines(&self.source, s, &find, SHOWN)) } else { None };
            if !find.is_empty() && got.as_ref().is_none_or(|g| g.0.is_empty()) { continue }
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let arrow = gtk::Image::from_icon_name(if open { "pan-down-symbolic" } else { "pan-end-symbolic" });
            arrow.add_css_class("dim-label");
            arrow.set_opacity(if has { 1.0 } else { 0.0 });
            head.append(&arrow);
            if s.state == "running" { head.append(&gtk::Spinner::builder().spinning(true).build()) } else {
                let (icon, class) = mark(&s.state);
                let m = gtk::Image::from_icon_name(&format!("{APP_ID}-{icon}-symbolic"));
                m.add_css_class(class);
                head.append(&m);
            }
            let name = label(&s.name, if s.state == "skipped" { &["dim-label"] } else { &[] });
            name.set_wrap(false);
            name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            name.set_hexpand(true);
            head.append(&name);
            head.append(&label(&if s.state == "skipped" { "Skipped".to_string() } else { time(s) }, &["dim-label", "numeric"]));
            let b = gtk::Button::builder().child(&head).css_classes(["log-step"]).sensitive(has).build();
            let me = Rc::downgrade(self);
            b.connect_clicked(move |_| if let Some(p) = me.upgrade() {
                p.touched.borrow_mut().insert(i);
                if !p.open.borrow_mut().remove(&i) { p.open.borrow_mut().insert(i); }
                p.draw();
            });
            self.list.append(&b);
            if let Some((lines, left)) = got { self.list.append(&view(&lines, left)) }
        }
        if self.list.first_child().is_none() {
            let l = label(if !find.is_empty() { "No lines match" } else if self.running() { "Starting. Its steps show here as they run." } else { "Nothing was kept of this job." }, &["dim-label"]);
            l.set_xalign(0.5);
            l.set_margin_top(40);
            self.list.append(&l);
        }
    }
}

/// A step's lines as text to select: their numbers, the terminal's colours, errors and warnings in theirs.
fn view(lines: &[superci_app_model::log::Line], left: usize) -> gtk::TextView {
    let v = gtk::TextView::builder().editable(false).cursor_visible(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).left_margin(12).right_margin(8).top_margin(4).bottom_margin(8).css_classes(["log-lines"]).build();
    let b = v.buffer();
    let dark = adw::StyleManager::default().is_dark();
    let colour = |name: &str| match (name, dark) {
        ("red" | "error", false) => "#C93A3A", ("red" | "error", true) => "#F87171",
        ("green", false) => "#1E8A42", ("green", true) => "#4ADE80",
        ("yellow" | "warning", false) => "#9A6700", ("yellow" | "warning", true) => "#E5B454",
        ("blue" | "command", false) => "#2563EB", ("blue" | "command", true) => "#6EA8FF",
        ("magenta", false) => "#9333EA", ("magenta", true) => "#C79BFF",
        ("cyan", false) => "#0E7490", ("cyan", true) => "#5CCFE6",
        (_, false) => "#8A8A90", (_, true) => "#7C7D84",
    };
    for name in ["red", "error", "green", "yellow", "warning", "blue", "command", "magenta", "cyan", "black", "number"] { b.create_tag(Some(name), &[("foreground", &colour(name))]); }
    b.create_tag(Some("bold"), &[("weight", &700)]);
    let mut at = b.end_iter();
    if left > 0 { b.insert_with_tags_by_name(&mut at, &format!("{left} earlier lines are in the file\n"), &["number"]) }
    for (i, l) in lines.iter().enumerate() {
        if i > 0 { b.insert(&mut at, "\n") }
        b.insert_with_tags_by_name(&mut at, &format!("{:>5}  ", l.n), &["number"]);
        for p in &l.text {
            let mut tags = vec![];
            if p.bold || l.kind == "group" { tags.push("bold") }
            // (White is the page's own ink.)
            if !["", "white"].contains(&p.color) { tags.push(p.color) } else if ["error", "warning", "command"].contains(&l.kind) { tags.push(l.kind) }
            b.insert_with_tags_by_name(&mut at, &p.text, &tags);
        }
    }
    v
}
