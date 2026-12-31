//! Hidden devices: what the page keeps while a room is looked through. The
//! searching itself is in [`mv_deck::hidden`]. Nothing is stored or logged.
use crate::bluetooth::Device;
use crate::camera::Picture;
use mv_deck::hal::SpectrumSource;
use mv_deck::hidden::{Find, Follow, Glint, Lenses, Range, SimFlat, Survey, Tracker};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Lenses,
    Transmitters,
    /// One object after another, with a loop on the receiver's cable.
    Objects,
    Trackers,
}

impl Tab {
    /// What its survey begins with.
    pub fn range(self) -> Range {
        match self {
            Self::Objects => Range::Object,
            _ => Range::All,
        }
    }
}

/// A tracker and since when it is near.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Near {
    pub address: String,
    pub kind: Tracker,
    pub rssi: Option<i16>,
    pub since: Instant,
}

pub struct Hidden {
    pub tab: Tab,
    pub lenses: Lenses,
    pub glints: Vec<Glint>,
    pub survey: Survey,
    pub finds: Vec<Find>,
    /// The lines of an object lie on this clock for sound, in Hz.
    pub clock: Option<u32>,
    pub follow: Option<Follow>,
    /// The invented flat, camera and trackers.
    pub flat: Option<SimFlat>,
    pub trackers: Vec<Near>,
    /// Why the last search ended.
    pub trouble: Option<String>,
    /// Counts what was found, for the vibration.
    pub found: u64,
    /// Where the receiver was tuned before this page took it.
    pub back_to: Option<u64>,
    seen: Option<u64>,
    last: Option<Instant>,
}

impl Default for Hidden {
    fn default() -> Self {
        Self {
            tab: Tab::default(),
            lenses: Lenses::default(),
            glints: Vec::new(),
            survey: Survey::new(Range::default()),
            finds: Vec::new(),
            clock: None,
            follow: None,
            flat: None,
            trackers: Vec::new(),
            trouble: None,
            found: 0,
            back_to: None,
            seen: None,
            last: None,
        }
    }
}

impl Hidden {
    /// The receiver is needed now.
    pub fn listens(&self) -> bool {
        self.survey.running().is_some() || self.follow.is_some()
    }

    /// Compare the camera's picture number `count` with the one before.
    pub fn look(&mut self, picture: &Picture, count: u64) {
        if self.seen.replace(count) == Some(count) {
            return;
        }
        let red: Vec<u8> = picture.rgb.iter().step_by(3).copied().collect();
        self.lenses.feed(&red, picture.size);
        let before = self.glints.len();
        self.glints = self.lenses.found();
        self.found += self.glints.len().saturating_sub(before) as u64;
    }

    pub fn look_anew(&mut self) {
        self.lenses = Lenses::default();
        self.glints.clear();
        self.seen = None;
    }

    /// Go on with the survey or with following. `source` is not used while
    /// the flat is invented.
    pub fn listen(&mut self, source: &mut dyn SpectrumSource, now: Instant) {
        let us = |t: Instant| now.saturating_duration_since(t).as_micros() as u64;
        let dt = self.last.replace(now).map_or(0, us);
        // The invented receiver is quick, so that nobody waits for it.
        let (steps, dt) = match self.flat {
            Some(_) if self.follow.is_some() => (2, dt.min(50_000) / 2),
            Some(_) if self.tab == Tab::Objects => (8, 16_000),
            Some(_) => (60, 4_000),
            None => (4, dt),
        };
        for _ in 0..steps {
            let from: &mut dyn SpectrumSource = match &mut self.flat {
                Some(f) => {
                    f.inside = self.follow.is_some()
                        || self.survey.running() == Some(mv_deck::hidden::Where::Room);
                    f
                }
                None => source,
            };
            let done = match &mut self.follow {
                Some(f) => f.poll(from, dt),
                None => self.survey.poll(from, dt),
            };
            if let Err(e) = done {
                self.trouble = Some(e);
                self.follow = None;
                self.survey.stop();
                return;
            }
        }
        if self.follow.is_none() {
            let before = self.finds.len();
            self.finds = self.survey.found();
            self.clock = mv_deck::hidden::sound_clock(&self.finds);
            self.found += self.finds.len().saturating_sub(before) as u64;
        }
    }

    pub fn rest(&mut self) {
        self.survey.stop();
        self.follow = None;
        self.last = None;
    }

    /// Keep what is a tracker of the devices heard now.
    pub fn note(&mut self, devices: &[Device], now: Instant) {
        let before = self.trackers.len();
        for d in devices {
            let Some(kind) = d.tracker.filter(|_| d.rssi.is_some()) else {
                continue;
            };
            match self.trackers.iter_mut().find(|t| t.address == d.address) {
                Some(t) => t.rssi = d.rssi,
                None => self.trackers.push(Near {
                    address: d.address.clone(),
                    kind,
                    rssi: d.rssi,
                    since: now,
                }),
            }
        }
        self.found += (self.trackers.len() - before) as u64;
        self.trackers
            .sort_by_key(|t| std::cmp::Reverse(t.rssi.unwrap_or(i16::MIN)));
    }

    /// Invented findings on all three tabs, or the real devices.
    pub fn example(&mut self, on: bool) {
        let (tab, found) = (self.tab, self.found);
        *self = Self {
            tab,
            found,
            flat: on.then(SimFlat::default),
            survey: Survey::new(tab.range()),
            ..Self::default()
        };
        if on {
            let device = |n: u8, tracker, rssi| Device {
                address: format!("02:00:00:00:00:{n:02X}"),
                rssi: Some(rssi),
                tracker: Some(tracker),
                ..Device::default()
            };
            let all = [
                device(1, Tracker::Apple, -52),
                device(2, Tracker::Samsung, -81),
            ];
            self.note(&all, Instant::now());
        }
    }
}
