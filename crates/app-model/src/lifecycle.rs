//! The host follows the app (Lifecycle.swift): a service the app made (`service create --by-app`) runs while the app
//! does. Quitting stops it, after the jobs running here finish (or ends them, when asked); opening the app starts it
//! again. A service made from the command line is not the app's: the app leaves it running, as it found it.
use serde::{Deserialize, Serialize};

/// Whether superci-host is kept running as a service for this computer's folder, and whose it is
/// (`superci-host service retrieve`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostService { pub service: bool, pub by_app: bool }

/// What opening the app does to the service: start it, take it as the app's (an unmarked one, the first time), or
/// nothing (the app's already, or the command line's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch { Start, Adopt, Nothing }

pub fn launch(joined: bool, service: Option<HostService>, adopted: bool) -> Launch {
    let Some(s) = service.filter(|_| joined) else { return Launch::Nothing };
    if !s.service { Launch::Start } else if !s.by_app && !adopted { Launch::Adopt } else { Launch::Nothing }
}

/// What quitting does: quit at once (stopping the service when it is the app's), or ask about the jobs running first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quit { Now { stop: bool }, Ask { running: usize } }

pub fn quit(service: Option<HostService>, running: usize) -> Quit {
    match service {
        Some(HostService { service: true, by_app: true }) if running > 0 => Quit::Ask { running },
        Some(HostService { service: true, by_app: true }) => Quit::Now { stop: true },
        _ => Quit::Now { stop: false },
    }
}

/// The question asked, in its words (`computer`: Mac, PC, computer): its title, what it says, and its buttons (the
/// first the default).
pub fn question(running: usize, computer: &str) -> (String, String, [&'static str; 3]) {
    let one = running == 1;
    (format!("{} running on this {computer}", if one { "1 job is".to_string() } else { format!("{running} jobs are") }),
     format!("SuperCI stops when you quit. It can take no new jobs and quit when {}, or stop {} now: a stopped job fails.",
        if one { "this one finishes" } else { "these finish" }, if one { "it" } else { "them" }),
     ["Quit When Finished", "Stop Jobs and Quit", "Cancel"])
}

/// How it stands while it waits to quit.
pub fn quitting(running: usize) -> String { if running == 1 { "Quitting after 1 job".into() } else { format!("Quitting after {running} jobs") } }
