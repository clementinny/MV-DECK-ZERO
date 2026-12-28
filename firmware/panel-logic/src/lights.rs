//! The running lights: what the host asks for, and when they go dark.
use crate::sound::{Answer, Answers};
use mv_deck_protocol::lights::{effect, opening, Picture, Wish, SILENT_US};
use mv_deck_protocol::{command, field::lights as f, status, subsystem};

const FIELDS: [u8; 4] = [f::EFFECT, f::COLOUR, f::BRIGHTNESS, f::SPEED];

/// Without a computer the show of the start ends after this: something is
/// wrong, and the battery is not for that.
const OPENING_US: u64 = 60_000_000;
/// The computer is there but asks for no lights: it wants them dark.
const GRACE_US: u64 = 2_000_000;

#[derive(Clone, Copy, Debug)]
struct Opening {
    begun: u64,
    /// When the computer was first heard.
    host: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Lights {
    pub wish: Wish,
    opening: Option<Opening>,
}

impl Lights {
    /// The deck was just switched on. After any other start of this program,
    /// as by the watchdog, they are dark ([`Self::default`]).
    pub fn switched_on(now_us: u64) -> Self {
        Self {
            wish: Wish::default(),
            opening: Some(Opening {
                begun: now_us,
                host: None,
            }),
        }
    }

    pub fn on(&self) -> bool {
        self.asked() || self.opening.is_some()
    }

    fn asked(&self) -> bool {
        self.wish.effect != effect::OFF
    }

    /// `since`: ms since they came on.
    pub fn picture(&self, now_ms: u32, since: u32) -> Picture {
        match self.opening {
            Some(_) => opening(since),
            None => self.wish.picture(now_ms),
        }
    }

    /// Ends the show of the start. Called for every picture, because nobody
    /// calls [`Self::tick`] before a computer is there.
    pub fn settle(&mut self, now_us: u64, heard_us: u64) {
        let Some(o) = &mut self.opening else { return };
        if heard_us > o.begun {
            o.host.get_or_insert(now_us);
        }
        let past = |t: u64, d| now_us.saturating_sub(t) >= d;
        if past(o.begun, OPENING_US) || o.host.is_some_and(|t| past(t, GRACE_US)) {
            self.opening = None;
        }
    }

    fn state(&self, field: u8) -> Answer {
        let v = self.wish.get(field).unwrap_or(0);
        Answer::State(subsystem::LIGHTS, field, v, true)
    }

    /// Dark when the host has been silent for too long: the application
    /// has ended, and nobody could switch them off. True when it did.
    pub fn tick(&mut self, now_us: u64, heard_us: u64) -> bool {
        let lost = self.asked() && now_us.saturating_sub(heard_us) >= SILENT_US;
        if lost {
            self.wish.effect = effect::OFF;
        }
        lost
    }

    /// What to tell the host after [`Self::tick`].
    pub fn gone(&self) -> Answer {
        self.state(f::EFFECT)
    }

    /// Answer SET or GET_STATE.
    pub fn request(&mut self, cmd: u8, args: &[u8], answers: &mut Answers) -> u8 {
        match (cmd, args) {
            (command::GET_STATE, [_]) => {
                for x in FIELDS {
                    answers.push(self.state(x));
                }
                status::OK
            }
            (command::SET, &[_, x, a, b, c, d]) if FIELDS.contains(&x) => {
                if !self.wish.set(x, i32::from_le_bytes([a, b, c, d])) {
                    return status::INVALID;
                }
                if x == f::EFFECT {
                    self.opening = None;
                }
                answers.push(self.state(x));
                status::OK
            }
            (command::SET, &[_, _, _, _, _, _]) => status::UNSUPPORTED,
            _ => status::INVALID,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(field: u8, v: i32) -> [u8; 6] {
        let v = v.to_le_bytes();
        [subsystem::LIGHTS, field, v[0], v[1], v[2], v[3]]
    }

    #[test]
    fn they_follow_the_host_and_go_dark_without_it() {
        let (mut l, mut a) = (Lights::default(), Answers::default());
        assert!(!l.on(), "dark after every start");
        let run = set(f::EFFECT, effect::RUN);
        assert_eq!(l.request(command::SET, &run, &mut a), status::OK);
        assert!(l.on() && !l.tick(SILENT_US - 1, 0));
        assert!(!l.tick(SILENT_US + 5, 6));
        assert!(l.tick(SILENT_US + 6, 6) && !l.on());
        assert!(!l.tick(SILENT_US + 7, 6), "said once");
        assert_eq!(l.gone(), Answer::State(18, f::EFFECT, 0, true));
    }

    #[test]
    fn the_start_lasts_until_the_computer_says_what_it_wants() {
        const S: u64 = 1_000_000;
        let mut a = Answers::default();
        let first = Lights::switched_on(S);
        assert!(first.on() && first.picture(9, 0) == opening(0));
        // It reports the truth: nobody has asked for an effect.
        assert_eq!(first.gone(), Answer::State(18, f::EFFECT, 0, true));
        // No computer: a minute.
        let mut l = first;
        l.settle(61 * S - 1, 0);
        assert!(l.on() && !l.tick(61 * S - 1, 0));
        l.settle(61 * S, 0);
        assert!(!l.on());
        // The computer comes after 20 s and asks for an effect.
        let mut l = first;
        l.settle(20 * S, 20 * S);
        l.settle(21 * S, 21 * S);
        assert!(l.on());
        l.request(command::SET, &set(f::COLOUR, 2), &mut a);
        assert_eq!(l.picture(9, 77), opening(77), "the effect comes last");
        l.request(command::SET, &set(f::EFFECT, effect::RUN), &mut a);
        assert_eq!(l.picture(9, 77), l.wish.picture(9));
        // Or it asks for nothing.
        let mut l = first;
        l.settle(20 * S, 20 * S);
        l.settle(22 * S, 22 * S);
        assert!(!l.on());
    }

    #[test]
    fn it_reports_every_field_and_refuses_the_rest() {
        let (mut l, mut a) = (Lights::default(), Answers::default());
        let get = [subsystem::LIGHTS];
        assert_eq!(l.request(command::GET_STATE, &get, &mut a), status::OK);
        assert_eq!(a.iter().count(), 4);
        for (args, want) in [
            (&set(f::BRIGHTNESS, 101)[..], status::INVALID),
            (&set(0x20, 1)[..], status::UNSUPPORTED),
            (&get[..], status::INVALID),
        ] {
            assert_eq!(l.request(command::SET, args, &mut a), want);
        }
        assert_eq!(a.iter().count(), 4);
        assert_eq!(l.wish, Wish::default());
    }
}
