//! The running lights round the deck's edge: what they should do now, and
//! telling the controller. What an effect looks like is in
//! `protocol/src/lights.rs`, the same for the strip and for this screen.
use crate::live::Live;
use mv_deck::hal::PATTERN;
use mv_deck::link::LinkState;
use mv_deck::protocol::lights::{
    closing, colour, effect, opening, Cue, Picture, Wish, GLOW_MS, MEET_MS,
};
use mv_deck::protocol::{field::lights as f, subsystem::LIGHTS as SUB};
use std::time::{Duration, Instant};

/// Ask again when the controller has not done what it was asked.
const AGAIN: Duration = Duration::from_millis(1_500);
/// The effect comes last: the lights go on with the right colour.
const ORDER: [u8; 4] = [f::COLOUR, f::BRIGHTNESS, f::SPEED, f::EFFECT];

/// Why the lights do something else than was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A protection of the DC supply has tripped.
    Alarm,
    /// Their current and data line disturb a receiver.
    Receiver,
    Battery,
    /// The screen is dark as well.
    Rest,
    /// Somebody moves the guarded deck.
    Guard,
    /// Shaken into a lamp.
    Torch,
}

/// The state of the deck that matters here.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub alarm: bool,
    pub guard: bool,
    pub torch: bool,
    /// The receiver runs, or the camera looks for a small reflection.
    pub receiver: bool,
    pub battery_low: bool,
    pub dark: bool,
    /// They play patterns, so an alarm shows even on dark lights.
    pub patterns: bool,
}

/// What they should show. Chosen dark and without patterns they stay dark,
/// alarm or not.
pub fn wanted(chosen: Wish, now: Now) -> (Wish, Option<Reason>) {
    let off = Wish {
        effect: effect::OFF,
        ..chosen
    };
    let alarm = Wish {
        effect: effect::BLINK,
        colour: colour::RED,
        brightness: chosen.brightness.max(40),
        speed: 4,
    };
    if now.guard {
        (alarm, Some(Reason::Guard))
    } else if now.torch && !now.battery_low && !now.alarm {
        let lamp = Wish {
            effect: effect::STEADY,
            colour: colour::WHITE,
            brightness: 100,
            ..chosen
        };
        (lamp, Some(Reason::Torch))
    } else if chosen.effect == effect::OFF && !now.patterns {
        (chosen, None)
    } else if now.battery_low {
        (off, Some(Reason::Battery))
    } else if now.receiver {
        (off, Some(Reason::Receiver))
    } else if now.alarm {
        (alarm, Some(Reason::Alarm))
    } else if now.dark {
        (off, Some(Reason::Rest))
    } else {
        (chosen, None)
    }
}

/// The show of the start on this screen: the light that waits for the
/// computer goes round for so long, then all go out.
const WAIT_MS: u32 = 3_000;

/// A picture of the show, or `None` when it is over.
fn show(ms: u32) -> Option<Picture> {
    let end = MEET_MS + GLOW_MS + WAIT_MS;
    match ms.checked_sub(end) {
        None => Some(opening(ms)),
        Some(ms) => closing(&opening(end), ms),
    }
}

#[derive(Default)]
pub struct Lights {
    pub shown: Wish,
    pub reason: Option<Reason>,
    asked: Option<(Wish, Instant)>,
    /// Since when this screen plays the show of the start.
    played: Option<Instant>,
    /// The pattern that plays once, and whether the strip has yet to be
    /// told.
    once: Option<(Cue, Instant)>,
    tell: bool,
    /// The one that stays.
    stays: Option<(Cue, Instant)>,
    /// One that would stay, on trial for a moment.
    trial: Option<(Cue, Instant)>,
    asked_stay: Option<(Cue, Instant)>,
    /// The page of the list of patterns that is open.
    pub list: Option<u8>,
}

/// A pattern that stays is shown for so long when it is tried.
const TRIAL: Duration = Duration::from_millis(2_500);

impl Lights {
    /// Play what the lights do when the deck is switched on, here only.
    pub fn play(&mut self, now: Instant) {
        self.played = Some(now);
    }

    pub fn playing(&self, now: Instant) -> Option<Picture> {
        let ms = now.saturating_duration_since(self.played?).as_millis();
        show(u32::try_from(ms).ok()?)
    }

    /// Play a pattern from the list.
    pub fn try_out(&mut self, c: Cue, now: Instant) {
        self.played = None;
        if c.stays() {
            self.trial = Some((c, now));
        } else {
            (self.once, self.tell) = (Some((c, now)), true);
        }
    }

    /// What the deck wants to show now. While the lights have to be dark
    /// there are no patterns either.
    pub fn patterns(&mut self, once: Option<Cue>, stays: Cue, now: Instant) {
        if matches!(
            self.reason,
            Some(Reason::Battery | Reason::Receiver | Reason::Rest)
        ) {
            (self.once, self.stays, self.trial) = (None, None, None);
            return;
        }
        if let Some(c) = once {
            (self.once, self.tell) = (Some((c, now)), true);
        }
        let trial = self
            .trial
            .filter(|(_, at)| now.saturating_duration_since(*at) < TRIAL);
        self.trial = trial;
        let stays = trial.map_or(stays, |t| t.0);
        if stays == Cue::NONE {
            self.stays = None;
        } else {
            // Another amount goes on where it was.
            let same = self.stays.filter(|s| s.0.shape == stays.shape);
            self.stays = Some((stays, same.map_or(now, |s| s.1)));
        }
    }

    /// The picture on the strip now, for the screen.
    pub fn drawn(&self, w: Wish, ms: u32, now: Instant) -> Picture {
        let mut p = w.picture(ms);
        for (cue, at) in [self.stays, self.once].into_iter().flatten() {
            let ms = now.saturating_duration_since(at).as_millis();
            let ms = u32::try_from(ms).unwrap_or(u32::MAX);
            p = cue.over(&p, ms, w.brightness).unwrap_or(p);
        }
        p
    }

    /// Tell the controller about patterns, if it knows them.
    fn tell(&mut self, link: &mut Live, now: Instant) {
        let Some(is) = link.devices.field(SUB, f::CUE).filter(|v| v.writable) else {
            self.tell = false;
            return;
        };
        let is = is.value;
        if let Some((c, _)) = self.once.filter(|_| std::mem::take(&mut self.tell)) {
            let _ = link.set(SUB, f::CUE, c.code(), PATTERN);
        }
        let want = self.stays.map_or(Cue::NONE, |s| s.0);
        let waits = self
            .asked_stay
            .is_some_and(|(c, at)| c == want && now.saturating_duration_since(at) < AGAIN);
        if is == want.code() {
            self.asked_stay = None;
        } else if !waits {
            self.asked_stay = Some((want, now));
            let _ = link.set(SUB, f::CUE, want.code(), PATTERN);
        }
    }

    /// Tell the controller what it does not do yet.
    pub fn drive(&mut self, link: &mut Live, now: Instant) {
        if link.state() != Some(LinkState::Live) || link.source.is_recording() {
            self.asked = None;
            self.asked_stay = None;
            self.tell = false;
            return;
        }
        self.tell(link, now);
        let differs = |x: &u8| {
            let is = link.devices.field(SUB, *x).filter(|v| v.writable);
            is.is_some_and(|v| Some(v.value) != self.shown.get(*x))
        };
        // While dark the rest does not matter; one request is enough.
        let dark = self.shown.effect == effect::OFF;
        let todo: Vec<u8> = ORDER
            .into_iter()
            .filter(|x| *x == f::EFFECT || !dark)
            .filter(differs)
            .collect();
        if todo.is_empty() {
            self.asked = None;
            return;
        }
        let waits = self
            .asked
            .is_some_and(|(w, at)| w == self.shown && now.saturating_duration_since(at) < AGAIN);
        if !waits {
            self.asked = Some((self.shown, now));
            for x in todo {
                let _ = link.set(SUB, x, self.shown.get(x).unwrap_or(0), "lights");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mv_deck::protocol::lights::CLOSING_MS;

    fn run() -> Wish {
        Wish {
            effect: effect::RUN,
            ..Wish::default()
        }
    }

    #[test]
    fn the_show_is_played_once_from_its_beginning() {
        let mut l = Lights::default();
        let now = Instant::now();
        assert_eq!(l.playing(now), None);
        l.play(now);
        let at = |ms| l.playing(now + Duration::from_millis(ms));
        assert_eq!(at(0), Some(opening(0)));
        assert_eq!(at(2_000), Some(opening(2_000)));
        let end = u64::from(MEET_MS + GLOW_MS + WAIT_MS + CLOSING_MS);
        assert!(at(end - 1).is_some() && at(end).is_none());
    }

    #[test]
    fn they_go_dark_for_the_battery_and_the_receiver() {
        let all = Now {
            guard: false,
            torch: true,
            alarm: true,
            receiver: true,
            battery_low: true,
            dark: true,
            patterns: false,
        };
        assert_eq!(wanted(run(), Now::default()), (run(), None));
        let (w, why) = wanted(run(), all);
        assert_eq!((w.effect, why), (effect::OFF, Some(Reason::Battery)));
        let now = Now {
            battery_low: false,
            ..all
        };
        let (w, why) = wanted(run(), now);
        assert_eq!((w.effect, why), (effect::OFF, Some(Reason::Receiver)));
        // An alarm is seen even when the screen is dark.
        let now = Now {
            receiver: false,
            ..now
        };
        let (w, why) = wanted(run(), now);
        assert_eq!((w.effect, w.colour), (effect::BLINK, colour::RED));
        assert_eq!(why, Some(Reason::Alarm));
        let now = Now {
            alarm: false,
            ..now
        };
        // The lamp shines on a dark deck, and only the guard is louder.
        let (w, why) = wanted(Wish::default(), now);
        assert_eq!((w.effect, w.colour), (effect::STEADY, colour::WHITE));
        assert_eq!(why, Some(Reason::Torch));
        let (w, why) = wanted(run(), Now { guard: true, ..all });
        assert_eq!((w.colour, why), (colour::RED, Some(Reason::Guard)));
        let now = Now {
            torch: false,
            ..now
        };
        assert_eq!(wanted(run(), now).1, Some(Reason::Rest));
        // Who wants none gets none.
        assert_eq!(wanted(Wish::default(), all), (Wish::default(), None));
        // With patterns an alarm shows on dark lights too.
        let now = Now {
            alarm: true,
            patterns: true,
            ..Now::default()
        };
        assert_eq!(wanted(Wish::default(), now).1, Some(Reason::Alarm));
    }

    #[test]
    fn patterns_are_drawn_over_the_effect_and_wait_for_nobody() {
        use mv_deck::protocol::lights::{shape, COUNT, CUE_MS};
        let mut l = Lights::default();
        let t = Instant::now();
        let later = |ms: u32| t + Duration::from_millis(ms.into());
        let dark = [[0; 3]; COUNT];
        let glow = Cue::new(shape::GLOW, colour::CYAN);
        let bar = Cue::bar(colour::GREEN, 50);
        let at = |l: &Lights, ms| l.drawn(Wish::default(), 0, later(ms));
        l.patterns(Some(glow), Cue::NONE, t);
        assert!(at(&l, 200) != dark && at(&l, CUE_MS) == dark);
        l.patterns(None, bar, later(CUE_MS));
        assert!(at(&l, 9_000) != dark);
        // A trial takes its place for a moment.
        l.try_out(Cue::new(shape::HOLD, colour::RED), later(9_000));
        l.patterns(None, bar, later(9_100));
        assert!(at(&l, 9_100)[7][0] > 0);
        l.patterns(None, bar, later(11_500));
        assert_eq!(at(&l, 11_500)[7], [0; 3]);
        // Dark for the battery is dark.
        l.reason = Some(Reason::Battery);
        l.patterns(Some(glow), bar, later(12_000));
        assert_eq!(at(&l, 12_100), dark);
    }
}
