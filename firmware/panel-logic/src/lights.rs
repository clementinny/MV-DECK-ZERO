//! The running lights: what the host asks for, and when they go dark.
use crate::sound::{Answer, Answers};
use mv_deck_protocol::lights::{effect, opening, Cue, Picture, Wish, CUE_MS, SILENT_US};
use mv_deck_protocol::{command, field::lights as f, status, subsystem};

const FIELDS: [u8; 5] = [f::EFFECT, f::COLOUR, f::BRIGHTNESS, f::SPEED, f::CUE];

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

/// A pattern, and when it began, ms. `None` until it is first drawn: the
/// strip may have to get its 5 V first.
type Played = (Cue, Option<u32>);

#[derive(Clone, Copy, Debug, Default)]
pub struct Lights {
    pub wish: Wish,
    opening: Option<Opening>,
    /// One that plays once, over
    once: Option<Played>,
    /// one that stays, over the effect.
    stays: Option<Played>,
}

impl Lights {
    /// The deck was just switched on. After any other start of this program,
    /// as by the watchdog, they are dark ([`Self::default`]).
    pub fn switched_on(now_us: u64) -> Self {
        Self {
            opening: Some(Opening {
                begun: now_us,
                host: None,
            }),
            ..Self::default()
        }
    }

    pub fn on(&self) -> bool {
        self.asked() || self.opening.is_some() || self.once.is_some()
    }

    fn asked(&self) -> bool {
        self.wish.effect != effect::OFF || self.stays.is_some()
    }

    /// `since`: ms since they came on.
    pub fn picture(&self, now_ms: u32, since: u32) -> Picture {
        match self.opening {
            Some(_) => opening(since),
            None => {
                let mut p = self.wish.picture(now_ms);
                for (cue, begun) in [self.stays, self.once].into_iter().flatten() {
                    let ms = now_ms.wrapping_sub(begun.unwrap_or(now_ms));
                    p = cue.over(&p, ms, self.wish.brightness).unwrap_or(p);
                }
                p
            }
        }
    }

    /// Begins and ends patterns and ends the show of the start. Called for
    /// every picture, because nobody calls [`Self::tick`] before a computer
    /// is there.
    pub fn settle(&mut self, now_us: u64, heard_us: u64) {
        let now = (now_us / 1_000) as u32;
        for (_, begun) in [&mut self.stays, &mut self.once].into_iter().flatten() {
            begun.get_or_insert(now);
        }
        let over = |p: &Played| p.1.is_some_and(|t| now.wrapping_sub(t) >= CUE_MS);
        if self.once.as_ref().is_some_and(over) {
            self.once = None;
        }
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
        let v = match (field, self.stays) {
            (f::CUE, Some((cue, _))) => cue.code(),
            _ => self.wish.get(field).unwrap_or(0),
        };
        Answer::State(subsystem::LIGHTS, field, v, true)
    }

    /// Dark when the host has been silent for too long: the application
    /// has ended, and nobody could switch them off. True when it did.
    pub fn tick(&mut self, now_us: u64, heard_us: u64) -> bool {
        let lost = self.asked() && now_us.saturating_sub(heard_us) >= SILENT_US;
        if lost {
            self.wish.effect = effect::OFF;
            self.stays = None;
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
            (command::SET, &[_, f::CUE, a, b, c, d]) => {
                let Some(cue) = Cue::parse(i32::from_le_bytes([a, b, c, d])) else {
                    return status::INVALID;
                };
                self.opening = None;
                if cue == Cue::NONE {
                    self.stays = None;
                } else if cue.stays() {
                    // Another amount goes on where it was.
                    let begun = self.stays.filter(|s| s.0.shape == cue.shape);
                    self.stays = Some((cue, begun.and_then(|s| s.1)));
                } else {
                    self.once = Some((cue, None));
                }
                answers.push(self.state(f::CUE));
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
    fn patterns_play_over_the_effect_and_leave_it_alone() {
        use mv_deck_protocol::lights::{colour, shape, COUNT};
        let mut a = Answers::default();
        let mut l = Lights::default();
        let once = Cue::new(shape::GLOW, colour::RED).code();
        assert_eq!(l.request(command::SET, &set(f::CUE, once), &mut a), 0);
        // Even a dark strip shows it, from its first picture on.
        assert!(l.on() && l.wish == Wish::default());
        assert_eq!(l.state(f::CUE), Answer::State(18, f::CUE, 0, true));
        let ms = |t: u64| t * 1_000;
        l.settle(ms(5_000), 0);
        l.settle(ms(5_000 + 899), 0);
        assert!(l.on() && l.picture(5_200, 0)[0][0] > 0);
        l.settle(ms(5_900), 0);
        assert!(!l.on());
        // One that stays goes on until it is taken back.
        let stays = |amount| Cue::bar(colour::GREEN, amount).code();
        l.request(command::SET, &set(f::CUE, stays(50)), &mut a);
        l.settle(ms(6_000), 0);
        l.settle(ms(60_000), 0);
        assert!(l.on());
        assert_eq!(l.state(f::CUE), Answer::State(18, f::CUE, stays(50), true));
        // The other plays over it.
        l.request(command::SET, &set(f::CUE, once), &mut a);
        l.settle(ms(61_000), 0);
        let p = l.picture(61_200, 0);
        assert!(p[31][0] > 0 && p[7][0] > 0);
        l.settle(ms(62_000), 0);
        let green = |c: &[u8; 3]| c[0] == 0 && c[1] > 0;
        let lit = l.picture(62_000, 0).iter().filter(|c| green(c)).count();
        assert!((COUNT / 3..COUNT * 2 / 3).contains(&lit), "{lit}");
        l.request(command::SET, &set(f::CUE, 0), &mut a);
        assert!(!l.on());
        // Without the computer nothing stays.
        l.request(command::SET, &set(f::CUE, stays(9)), &mut a);
        assert!(l.tick(SILENT_US, 0) && !l.on());
    }

    #[test]
    fn it_reports_every_field_and_refuses_the_rest() {
        let (mut l, mut a) = (Lights::default(), Answers::default());
        let get = [subsystem::LIGHTS];
        assert_eq!(l.request(command::GET_STATE, &get, &mut a), status::OK);
        assert_eq!(a.iter().count(), 5);
        for (args, want) in [
            (&set(f::BRIGHTNESS, 101)[..], status::INVALID),
            (&set(0x20, 1)[..], status::UNSUPPORTED),
            (&set(f::CUE, 99)[..], status::INVALID),
            (&get[..], status::INVALID),
        ] {
            assert_eq!(l.request(command::SET, args, &mut a), want);
        }
        assert_eq!(a.iter().count(), 5);
        assert_eq!(l.wish, Wish::default());
    }
}
