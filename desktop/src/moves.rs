//! What the deck does when a hand picks it up, puts it down, turns it on its
//! face, shakes or drops it, and the guard that notices when somebody else
//! moves it. The gestures come from [`mv_deck::handling`].
use mv_deck::handling::Gesture;
use std::time::{Duration, Instant};

/// What shaking does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shake {
    Nothing,
    /// The strip lights the table in white.
    #[default]
    Torch,
    /// The seconds before and after go into a file.
    Moment,
    /// The next effect of the running lights.
    Lights,
    /// The FM radio falls silent, or sounds again.
    Radio,
}

impl Shake {
    pub const ALL: [Self; 5] = [
        Self::Nothing,
        Self::Torch,
        Self::Moment,
        Self::Lights,
        Self::Radio,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Torch => "torch",
            Self::Moment => "moment",
            Self::Lights => "lights",
            Self::Radio => "radio",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == k)
    }
}

/// What is chosen; kept in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reactions {
    /// Picked up: a light, a click, and the screen wakes. Put down: the same
    /// more quietly.
    pub lift: bool,
    /// On its face the screen and the lights go out.
    pub face: bool,
    pub fall: bool,
    pub shake: Shake,
}

impl Default for Reactions {
    fn default() -> Self {
        Self {
            lift: true,
            face: true,
            fall: true,
            shake: Shake::default(),
        }
    }
}

/// Time to put the deck down after the guard was switched on.
pub const ARMING: Duration = Duration::from_secs(10);
/// Time for the owner to end it before it gets loud.
pub const GRACE: Duration = Duration::from_secs(8);
/// It is loud for so long, and then watches again.
pub const LOUD: Duration = Duration::from_secs(60);
/// Between two buzzes.
const BUZZ: Duration = Duration::from_millis(1_500);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Watching {
    #[default]
    Off,
    Arming(Instant),
    Armed,
    /// It was moved; loud soon.
    Warned(Instant),
    Loud(Instant),
}

/// Notices when somebody moves the deck.
#[derive(Debug, Default)]
pub struct Guard {
    pub state: Watching,
    /// Movements since it was switched on, and the time of the last one,
    /// seconds since 1970.
    pub moved: u32,
    pub moved_at: Option<u64>,
    buzzed: Option<Instant>,
}

impl Guard {
    pub fn start(&mut self, now: Instant) {
        *self = Self {
            state: Watching::Arming(now),
            ..Self::default()
        };
    }

    pub fn stop(&mut self) {
        self.state = Watching::Off;
    }

    pub fn on(&self) -> bool {
        self.state != Watching::Off
    }

    pub fn loud(&self) -> bool {
        matches!(self.state, Watching::Loud(_))
    }

    /// The deck was moved.
    pub fn disturb(&mut self, now: Instant, unix_s: u64) {
        if self.state == Watching::Armed {
            self.state = Watching::Warned(now);
            self.moved += 1;
            self.moved_at = Some(unix_s);
            self.buzzed = None;
        }
    }

    /// Go on with the time. True when it is time to buzz.
    pub fn step(&mut self, now: Instant) -> bool {
        let past = |t: Instant, d| now.saturating_duration_since(t) >= d;
        self.state = match self.state {
            Watching::Arming(t) if past(t, ARMING) => Watching::Armed,
            Watching::Warned(t) if past(t, GRACE) => Watching::Loud(now),
            Watching::Loud(t) if past(t, LOUD) => Watching::Armed,
            s => s,
        };
        let buzzes = matches!(self.state, Watching::Warned(_) | Watching::Loud(_));
        let due = buzzes && self.buzzed.is_none_or(|t| past(t, BUZZ));
        if due {
            self.buzzed = Some(now);
        }
        due
    }

    /// Seconds left of a time that is running.
    pub fn left(&self, now: Instant) -> Option<u64> {
        let (t, d) = match self.state {
            Watching::Arming(t) => (t, ARMING),
            Watching::Warned(t) => (t, GRACE),
            _ => return None,
        };
        Some(
            (d.saturating_sub(now.saturating_duration_since(t)))
                .as_secs_f32()
                .ceil() as u64,
        )
    }
}

#[derive(Default)]
pub struct Moves {
    pub guard: Guard,
    /// The strip is a lamp since then, until the next shake.
    pub torch: Option<Instant>,
    /// The volume before the radio fell silent.
    pub silenced: Option<u8>,
    /// Counters for the light patterns.
    pub lifted: u64,
    pub put_down: u64,
    pub shaken: u64,
    pub fell: u64,
    /// The latest gesture, also from a try, and when.
    pub last: Option<(Gesture, Instant)>,
    /// What the motor should do because of a gesture, `haptic`.
    pub buzz: Option<u8>,
    /// The guard was switched on behind a PIN, which ends it.
    pub behind_pin: bool,
}

/// A deck that is shaken in a bag must not shine there for hours.
pub const TORCH: Duration = Duration::from_secs(300);

impl Moves {
    /// The tone of the guard now, while it is loud.
    pub fn siren(&self, now: Instant) -> Option<bool> {
        let Watching::Loud(t) = self.guard.state else {
            return None;
        };
        Some(now.saturating_duration_since(t).as_millis() % 600 < 400)
    }

    pub fn torch_shines(&self, now: Instant) -> bool {
        self.torch
            .is_some_and(|t| now.saturating_duration_since(t) < TORCH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_have_names_for_the_settings() {
        for s in Shake::ALL {
            assert_eq!(Shake::from_key(s.key()), Some(s));
        }
        assert_eq!(Shake::from_key("jump"), None);
    }

    #[test]
    fn the_guard_warns_first_and_is_loud_for_a_while() {
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        let mut g = Guard::default();
        g.disturb(at(0.0), 1);
        assert!(!g.on() && !g.step(at(0.0)), "off");
        g.start(at(0.0));
        g.disturb(at(5.0), 2);
        assert!(!g.step(at(5.0)), "it is still being put down");
        assert_eq!(g.left(at(7.5)), Some(3));
        g.step(at(10.0));
        assert_eq!(g.state, Watching::Armed);
        g.disturb(at(20.0), 3);
        g.disturb(at(20.5), 4);
        assert_eq!((g.moved, g.moved_at), (1, Some(3)));
        assert!(g.step(at(20.0)) && !g.step(at(21.0)) && g.step(at(21.6)));
        assert!(!g.loud());
        g.step(at(28.1));
        assert!(g.loud());
        g.step(at(88.2));
        assert_eq!(g.state, Watching::Armed, "and watches again");
        g.disturb(at(100.0), 9);
        assert_eq!(g.moved, 2);
        g.stop();
        assert!(!g.step(at(101.0)) && !g.on());
    }
}
