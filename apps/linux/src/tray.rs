//! The tray icon (a StatusNotifierItem: KDE, and GNOME with Ubuntu's AppIndicator extension): the mark in its look,
//! the jobs running in its tooltip, and a menu (where it stands, Pause or Resume, Open SuperCI, Quit SuperCI).
use async_channel::Sender;

/// What the tray asks the app to do.
#[derive(Clone, Copy, Debug)]
pub enum Ask { Open, Pause, Quit }

pub struct Tray { pub icon: &'static str, pub state: String, pub paused: bool, pub can_pause: bool, pub tell: Sender<Ask> }

impl ksni::Tray for Tray {
    fn id(&self) -> String { "dev.superci.SuperCI".into() }
    fn title(&self) -> String { "SuperCI".into() }
    fn icon_name(&self) -> String { self.icon.into() }
    fn category(&self) -> ksni::Category { ksni::Category::ApplicationStatus }
    fn tool_tip(&self) -> ksni::ToolTip { ksni::ToolTip { title: "SuperCI".into(), description: self.state.clone(), ..Default::default() } }
    fn activate(&mut self, _x: i32, _y: i32) { let _ = self.tell.send_blocking(Ask::Open); }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};
        let ask = |a: Ask| -> Box<dyn Fn(&mut Tray) + Send> { Box::new(move |t: &mut Tray| { let _ = t.tell.send_blocking(a); }) };
        vec![
            StandardItem { label: self.state.clone(), enabled: false, ..Default::default() }.into(),
            MenuItem::Separator,
            StandardItem { label: (if self.paused { "Resume" } else { "Pause" }).into(), enabled: self.can_pause, activate: ask(Ask::Pause), ..Default::default() }.into(),
            StandardItem { label: "Open SuperCI".into(), activate: ask(Ask::Open), ..Default::default() }.into(),
            MenuItem::Separator,
            StandardItem { label: "Quit SuperCI".into(), activate: ask(Ask::Quit), ..Default::default() }.into(),
        ]
    }
}
