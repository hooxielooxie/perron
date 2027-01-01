//! Starts of Claude, each on a thread of its own, because Windows can hold one back for minutes.
//!
//! To Windows all Claudes are one app. When one of them installs an update, Windows closes them all,
//! and a start of any returns only after the update is done. It usually takes a few seconds and up to
//! a minute, but it has been seen to stop halfway, and then only a restart of the computer ends it.

use std::io;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;

use super::App;
use crate::config::Profile;
use crate::lang::tr;
use crate::{claude, notify, t};

/// How far a start has come.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Stage {
    Fresh,
    HeldBack,
    Stuck,
}

impl Stage {
    const HELD_BACK: Duration = Duration::from_secs(5);
    const STUCK: Duration = Duration::from_secs(120);

    fn after(time: Duration) -> Self {
        match time {
            // Only Windows updates a Claude that way.
            _ if !cfg!(windows) => Self::Fresh,
            time if time >= Self::STUCK => Self::Stuck,
            time if time >= Self::HELD_BACK => Self::HeldBack,
            _ => Self::Fresh,
        }
    }

    /// When the next one begins.
    fn end(self) -> Option<Duration> {
        match self {
            Self::Fresh => Some(Self::HELD_BACK),
            Self::HeldBack => Some(Self::STUCK),
            Self::Stuck => None,
        }
    }
}

struct Start {
    number: usize,
    profile: String,
    since: Instant,
    /// What the person has been told.
    told: Stage,
}

pub(super) struct Starts {
    under_way: Vec<Start>,
    count: usize,
    done: (Sender<(usize, io::Result<()>)>, Receiver<(usize, io::Result<()>)>),
}

impl Default for Starts {
    fn default() -> Self {
        Self { under_way: Vec::new(), count: 0, done: channel() }
    }
}

impl Starts {
    pub(super) fn is_any_under_way(&self) -> bool {
        !self.under_way.is_empty()
    }

    pub(super) fn is_under_way(&self, profile: &str) -> bool {
        self.under_way.iter().any(|start| start.profile == profile)
    }

    /// Whether Windows lets this profile's Claude wait.
    pub(super) fn is_held_back(&self, profile: &str) -> bool {
        self.under_way.iter().any(|start| start.profile == profile && start.told > Stage::Fresh)
    }
}

impl App {
    /// Has something done that may start a profile's Claude, and helps its window to appear. False if
    /// an earlier start is still held back: another one would only wait behind it.
    pub(super) fn reach(&mut self, profile: &Profile, deed: impl FnOnce(&Profile) -> io::Result<()> + Send + 'static) -> bool {
        if self.starts.is_held_back(&profile.id) {
            // As an error, so that a visit to the quick search stays open to show it.
            self.say(waits(&profile.name), true);
            if self.is_hidden {
                self.tell_outside(&profile.id);
            }
            return false;
        }
        let now = Instant::now();
        if !self.is_running(&profile.id) {
            self.starting.insert(profile.id.clone(), now);
        }
        self.starts.count += 1;
        let number = self.starts.count;
        self.starts.under_way.push(Start { number, profile: profile.id.clone(), since: now, told: Stage::Fresh });
        let (tx, ctx, profile) = (self.starts.done.0.clone(), self.outbox.ctx.clone(), profile.clone());
        thread::spawn(move || {
            let done = deed(&profile);
            let is_done = done.is_ok();
            let _ = tx.send((number, done));
            ctx.request_repaint();
            if is_done {
                claude::tend(&profile);
            }
        });
        // The window has to look at the time even if nothing else happens.
        self.outbox.ctx.request_repaint();
        true
    }

    pub(super) fn starts_tick(&mut self, ctx: &egui::Context) {
        while let Ok((number, done)) = self.starts.done.1.try_recv() {
            let Some(at) = self.starts.under_way.iter().position(|start| start.number == number) else { continue };
            let start = self.starts.under_way.remove(at);
            match &done {
                // Only now does Claude itself begin to load.
                Ok(()) => drop(self.starting.get_mut(&start.profile).map(|since| *since = Instant::now())),
                Err(_) => drop(self.starting.remove(&start.profile)),
            }
            let is_done = self.check(done);
            if !is_done && self.is_hidden {
                self.tell_outside(&start.profile);
            }
        }
        let mut news = None;
        for start in &mut self.starts.under_way {
            let (time, stage) = (start.since.elapsed(), Stage::after(start.since.elapsed()));
            if stage > start.told {
                start.told = stage;
                // Several wait for the same, so one word is enough.
                news = Some((start.profile.clone(), stage));
            }
            if let Some(end) = start.told.end() {
                ctx.request_repaint_after(end.saturating_sub(time));
            }
        }
        let Some((id, stage)) = news else { return };
        let name = self.config.get_any(&id).map(|p| p.name.clone()).unwrap_or_default();
        if stage == Stage::Stuck {
            self.say(
                tr(
                    "Windows has held Claude back for two minutes: its update seems to be stuck. Restarting the computer finishes it.",
                    "Windows уже две минуты не запускает Claude: похоже, его обновление застряло. Перезагрузка компьютера его завершит.",
                ),
                true,
            );
            thread::spawn(claude::note_stuck_start);
        } else {
            self.say(waits(&name), false);
        }
        if self.is_hidden {
            self.tell_outside(&id);
        }
    }

    /// Says what the window has just said where it is seen while the window is hidden.
    fn tell_outside(&self, id: &str) {
        let name = self.config.get_any(id).map_or("Claude", |p| &p.name);
        if let Some(toast) = &self.toast {
            notify::show(name, &toast.text);
        }
    }
}

fn waits(name: &str) -> String {
    t!(
        "Windows seems to be updating Claude. “{name}” opens as soon as that is done",
        "Похоже, Windows обновляет Claude. «{name}» откроется сразу после этого"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_start_that_takes_long_is_held_back_and_then_stuck() {
        let after = |seconds| Stage::after(Duration::from_secs(seconds));
        assert_eq!([0, 4, 5, 60, 119, 120, 900].map(after), {
            use Stage::{Fresh, HeldBack, Stuck};
            [Fresh, Fresh, HeldBack, HeldBack, HeldBack, Stuck, Stuck]
        });
        // Each stage ends where the next begins, or nobody would look at the time then.
        assert_eq!(Stage::after(Stage::Fresh.end().unwrap()), Stage::HeldBack);
        assert_eq!(Stage::after(Stage::HeldBack.end().unwrap()), Stage::Stuck);
    }

    #[test]
    fn only_the_profile_that_waits_is_held_back() {
        let start = |number, profile: &str, told| Start { number, profile: profile.into(), since: Instant::now(), told };
        let starts = Starts { under_way: vec![start(1, "a", Stage::HeldBack), start(2, "b", Stage::Fresh)], ..Starts::default() };
        assert!(starts.is_any_under_way() && starts.is_under_way("b") && !starts.is_under_way("c"));
        assert!(starts.is_held_back("a") && !starts.is_held_back("b"));
    }
}
