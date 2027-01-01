//! Where this computer stands, in the app's words and its tray icon's look (Popover.swift's `state`, App.swift's
//! `refresh`): the same on every platform.
use crate::{lifecycle, Status};

/// The colour a word is said in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone { Neutral, Good, Warn }

/// What the app knows now: whether it joined, a join waiting, the host's status and whether it is fresh, and whether
/// the app waits to quit.
#[derive(Clone, Copy, Debug)]
pub struct Now<'a> { pub joined: bool, pub joining: bool, pub status: Option<&'a Status>, pub fresh: bool, pub quitting: bool }

impl Now<'_> {
    fn running(&self) -> usize { self.status.and_then(|s| s.running.as_ref()).map_or(0, Vec::len) }

    /// Its state in a few words, and their tone.
    pub fn state(&self) -> (String, Tone) {
        if !self.joined { return ((if self.joining { "Waiting for approval" } else { "Not paired" }).into(), Tone::Neutral) }
        let Some(s) = self.status.filter(|_| self.fresh) else { return ("Host stopped".into(), Tone::Warn) };
        let n = self.running();
        if self.quitting { return (lifecycle::quitting(n), Tone::Neutral) }
        match s.state.as_str() {
            "paused" => (if n > 0 { format!("Paused, finishing {n}") } else { "Paused".into() }, Tone::Neutral),
            "off" => ("Can't reach its control plane".into(), Tone::Warn),
            _ if n > 0 => ("Running".into(), Tone::Good),
            // (Somebody's to do, so said before what the computer does by itself.)
            _ if s.unheard() => ("No jobs can come yet".into(), Tone::Warn),
            _ if s.getting_ready() => ("Getting ready".into(), Tone::Neutral),
            _ if s.blocked() => ("Can't take jobs".into(), Tone::Warn),
            _ => ("Ready for jobs".into(), Tone::Good),
        }
    }

    /// What the jobs list says with none running (of a host that stopped, no more than that).
    pub fn no_jobs(&self) -> &'static str {
        match self.status.filter(|_| self.fresh) {
            Some(s) if s.unheard() => "None can come yet",
            Some(s) if s.getting_ready() => "None yet: their image is being made",
            Some(s) if s.blocked() => "No room for a job now",
            Some(s) if s.state == "on" => "Idle · waiting for a compatible job",
            _ => "No jobs running",
        }
    }

    /// The tray icon's look.
    pub fn look(&self) -> Look {
        if !self.joined { return if self.joining { Look::Joining } else { Look::Out } }
        match self.status.filter(|_| self.fresh) {
            Some(s) if s.state == "paused" => Look::Paused,
            Some(s) if s.state == "on" && !s.room.as_ref().and_then(|r| r.notes.as_ref()).is_none_or(Vec::is_empty) => Look::Attention,
            // (With jobs running, what some others lack here is no alarm.)
            Some(s) if s.state == "on" && self.running() == 0 && s.lacks().iter().any(|l| l.bad()) => Look::Attention,
            Some(s) if s.state == "on" => if self.running() == 0 { Look::Idle } else { Look::Running },
            _ => Look::Attention,
        }
    }

    /// The jobs running beside the icon (none when idle, out or not fresh).
    pub fn count(&self) -> usize { if self.joined && self.fresh { self.running() } else { 0 } }
}

/// The tray icon: not in a CI (dashed), being approved (faint), on and idle (outlined), running jobs (filled), paused
/// (filled, faint), or something to look at (a dot).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look { Out, Joining, Idle, Running, Paused, Attention }

impl Look {
    /// Its icon's name (`scripts/app-icons.py` draws them).
    pub fn icon(self) -> &'static str {
        match self {
            Look::Out => "dev.superci.SuperCI-out-symbolic",
            Look::Joining => "dev.superci.SuperCI-joining-symbolic",
            Look::Idle => "dev.superci.SuperCI-idle-symbolic",
            Look::Running => "dev.superci.SuperCI-running-symbolic",
            Look::Paused => "dev.superci.SuperCI-paused-symbolic",
            Look::Attention => "dev.superci.SuperCI-attention-symbolic",
        }
    }
}
