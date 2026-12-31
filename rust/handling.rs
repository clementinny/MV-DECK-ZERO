//! What a hand does with the deck, from the motion sensor: it is picked up,
//! put down, turned on its face, shaken or dropped.
//!
//! The sensor sends 20 readings a second behind a 10 Hz filter. That is
//! enough for these, but not for a knock on the case.
use crate::motion::{dot, V3};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// It lay still, and a hand has it now.
    PickedUp,
    /// It lies still again.
    PutDown,
    FaceDown,
    /// No longer on its face.
    FaceUp,
    Shaken,
    /// It fell freely, and stopped.
    Fell,
}

/// Where it is, as far as the sensor can tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// Since the start it has not been still yet.
    #[default]
    Unknown,
    Lying,
    /// In a hand, a bag or a car.
    Moving,
}

/// Readings in the short memory: 1.2 s.
const MEMORY: usize = 24;
/// Of the last so many readings, so many must be unlike lying: 0.4 s. A
/// knock on the table is over sooner.
const LIFT: (usize, usize) = (8, 6);
/// Unlike lying: turned by this much, °, pushed by this much, g, or turning
/// this fast, °/s.
const TURNED: f64 = 4.0;
const PUSHED: f64 = 0.08;
const TURNING: f64 = 15.0;
/// Still readings, after the second that `Motion::still` looks back.
const DOWN: u32 = 20;
/// The screen points this far away from up, °, and back up to there.
const ON_FACE: (f64, f64) = (150.0, 120.0);
/// For so many readings: 0.6 s.
const FACE: u32 = 12;
/// Shaking goes to and fro at least so often in the short memory, with this
/// force beside gravity, g.
const SHAKES: usize = 5;
const SHAKE_G: f64 = 0.8;
/// Free fall: less than this is felt, g, for so many readings: 0.2 s, or
/// about 20 cm.
const FALL_G: f64 = 0.35;
const FALL: u32 = 4;
/// After shaking or a fall nothing else is made of the same movement.
const REST_US: u64 = 2_000_000;
/// Gestures that nobody has asked for yet.
const KEPT: usize = 8;

/// One usable reading.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub now_us: u64,
    /// Felt, in g.
    pub force: V3,
    /// Upwards, of length 1.
    pub up: V3,
    /// °/s.
    pub turning: f64,
    /// `Motion::still`.
    pub still: bool,
}

#[derive(Clone, Debug)]
pub struct Handling {
    /// Upwards when the deck lies on its back.
    pub upright: V3,
    place: Place,
    /// Upwards while it lay still.
    rest: V3,
    still: u32,
    moved: VecDeque<bool>,
    forces: VecDeque<V3>,
    on_face: bool,
    facing: u32,
    falling: u32,
    /// Nothing is judged before this time: its own motor shakes the deck.
    hush_us: u64,
    /// No other gesture before this time.
    busy_us: u64,
    waiting: VecDeque<Gesture>,
    /// The latest one, and when.
    pub last: Option<(u64, Gesture)>,
}

impl Default for Handling {
    fn default() -> Self {
        Self {
            upright: [0.0, 0.0, 1.0],
            place: Place::Unknown,
            rest: [0.0, 0.0, 1.0],
            still: 0,
            moved: VecDeque::with_capacity(LIFT.0),
            forces: VecDeque::with_capacity(MEMORY),
            on_face: false,
            facing: 0,
            falling: 0,
            hush_us: 0,
            busy_us: 0,
            waiting: VecDeque::new(),
            last: None,
        }
    }
}

fn degrees(a: V3, b: V3) -> f64 {
    dot(a, b).clamp(-1.0, 1.0).acos().to_degrees()
}

impl Handling {
    pub fn place(&self) -> Place {
        self.place
    }

    pub fn on_face(&self) -> bool {
        self.on_face
    }

    /// Judge nothing until then.
    pub fn hush(&mut self, until_us: u64) {
        self.hush_us = self.hush_us.max(until_us);
    }

    /// The next gesture that nobody has taken yet.
    pub fn take(&mut self) -> Option<Gesture> {
        self.waiting.pop_front()
    }

    /// Readings were lost: only what is certain stays.
    pub fn gap(&mut self) {
        self.moved.clear();
        self.forces.clear();
        (self.still, self.facing, self.falling) = (0, 0, 0);
    }

    fn say(&mut self, now_us: u64, g: Gesture) {
        self.last = Some((now_us, g));
        if self.waiting.len() == KEPT {
            self.waiting.pop_front();
        }
        self.waiting.push_back(g);
    }

    pub fn feed(&mut self, r: Reading) {
        let size = dot(r.force, r.force).sqrt();
        // A fall is judged always: no motor feels like it.
        if size < FALL_G {
            self.falling += 1;
            return;
        }
        let fell = std::mem::take(&mut self.falling) >= FALL;
        if fell {
            self.gap();
            self.place = Place::Moving;
            self.busy_us = r.now_us + REST_US;
            return self.say(r.now_us, Gesture::Fell);
        }
        if r.now_us < self.hush_us {
            self.gap();
            return;
        }
        if self.forces.len() == MEMORY {
            self.forces.pop_front();
        }
        self.forces.push_back(r.force);
        if r.now_us < self.busy_us {
            self.moved.clear();
            return;
        }
        if self.shaken() {
            self.gap();
            self.place = Place::Moving;
            self.busy_us = r.now_us + REST_US;
            return self.say(r.now_us, Gesture::Shaken);
        }
        self.face(&r);
        self.lift(&r, size);
    }

    /// To and fro along one line, hard.
    fn shaken(&self) -> bool {
        let n = self.forces.len() as f64;
        if self.forces.len() < MEMORY / 2 {
            return false;
        }
        let mean = [0, 1, 2].map(|k| self.forces.iter().map(|f| f[k]).sum::<f64>() / n);
        let pushes = self
            .forces
            .iter()
            .map(|f| [0, 1, 2].map(|k| f[k] - mean[k]));
        let mut before: Option<V3> = None;
        let mut turns = 0;
        for p in pushes.filter(|p| dot(*p, *p).sqrt() >= SHAKE_G) {
            // Clearly the other way, not only aside.
            let size = |v: V3| dot(v, v).sqrt();
            if before.is_some_and(|b| dot(b, p) < -0.5 * size(b) * size(p)) {
                turns += 1;
            }
            before = Some(p);
        }
        turns >= SHAKES
    }

    fn face(&mut self, r: &Reading) {
        let away = degrees(r.up, self.upright);
        let changes = if self.on_face {
            away < ON_FACE.1
        } else {
            away > ON_FACE.0
        };
        self.facing = if changes { self.facing + 1 } else { 0 };
        if self.facing >= FACE {
            self.facing = 0;
            self.on_face = !self.on_face;
            let g = if self.on_face {
                Gesture::FaceDown
            } else {
                Gesture::FaceUp
            };
            self.say(r.now_us, g);
        }
    }

    fn lift(&mut self, r: &Reading, size: f64) {
        self.still = if r.still { self.still + 1 } else { 0 };
        if self.place != Place::Lying {
            if self.still >= DOWN {
                let known = self.place == Place::Moving;
                self.place = Place::Lying;
                self.rest = r.up;
                self.moved.clear();
                if known {
                    self.say(r.now_us, Gesture::PutDown);
                }
            }
            return;
        }
        let unlike =
            degrees(r.up, self.rest) > TURNED || (size - 1.0).abs() > PUSHED || r.turning > TURNING;
        if self.moved.len() == LIFT.0 {
            self.moved.pop_front();
        }
        self.moved.push_back(unlike);
        if self.moved.iter().filter(|m| **m).count() >= LIFT.1 {
            self.place = Place::Moving;
            self.moved.clear();
            // Turned over and picked up in one: the face says more.
            self.say(r.now_us, Gesture::PickedUp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Motion;
    use crate::protocol::{Calibration, Quality, WireMotion};
    use std::f64::consts::TAU;

    /// A deck that is fed like the real one, 20 readings a second.
    struct Deck {
        m: Motion,
        t: u64,
        seed: u32,
    }

    impl Deck {
        fn new() -> Self {
            Self {
                m: Motion::default(),
                t: 1_000_000,
                seed: 7,
            }
        }

        fn noise(&mut self, most: f64) -> f64 {
            self.seed = self
                .seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            (f64::from(self.seed >> 16) / 32_768.0 - 1.0) * most
        }

        /// `force` in g and `turn` in °/s, as functions of the seconds.
        fn run(
            &mut self,
            s: f64,
            force: impl Fn(f64) -> V3,
            turn: impl Fn(f64) -> V3,
        ) -> Vec<Gesture> {
            for k in 0..(s * 20.0) as u64 {
                self.t += 50_000;
                let at = k as f64 / 20.0;
                let a = force(at).map(|v| ((v + self.noise(0.004)) * 1e3) as i16);
                let w = turn(at).map(|v| ((v + 1.5 + self.noise(0.1)) * 50.0) as i16);
                let m = WireMotion {
                    acceleration: a,
                    rotation: w,
                    quality: Quality::Valid,
                    calibration: Calibration::Uncalibrated,
                };
                self.m.ingest(self.t, self.t, m);
            }
            std::iter::from_fn(|| self.m.handling.take()).collect()
        }

        fn lie(&mut self, s: f64) -> Vec<Gesture> {
            self.run(s, |_| [0.0, 0.0, 1.0], |_| [0.0; 3])
        }

        /// A hand trembles and tilts it.
        fn hold(&mut self, s: f64) -> Vec<Gesture> {
            let tilt = |t: f64| (t * 40.0).min(35.0);
            self.run(
                s,
                move |t| {
                    let a = tilt(t).to_radians();
                    let wobble = 0.05 * (t * 9.0).sin();
                    [0.0, a.sin() + wobble, a.cos() + 0.03 * (t * 13.0).cos()]
                },
                move |t| {
                    [
                        if t * 40.0 < 35.0 {
                            40.0
                        } else {
                            6.0 * (t * 9.0).cos()
                        },
                        0.0,
                        0.0,
                    ]
                },
            )
        }
    }

    #[test]
    fn it_is_picked_up_and_put_down() {
        let mut d = Deck::new();
        assert_eq!(d.lie(4.0), [], "the start is no gesture");
        assert_eq!(d.m.handling.place(), Place::Lying);
        assert_eq!(d.hold(4.0), [Gesture::PickedUp]);
        assert_eq!(d.m.handling.place(), Place::Moving);
        assert_eq!(d.lie(5.0), [Gesture::PutDown]);
        assert_eq!(d.lie(60.0), []);
    }

    #[test]
    fn a_knock_on_the_table_is_nothing() {
        let mut d = Deck::new();
        d.lie(4.0);
        for _ in 0..5 {
            let knock = |t: f64| [0.0, 0.0, if t < 0.2 { 1.3 } else { 1.0 }];
            assert_eq!(d.run(3.0, knock, |_| [0.0; 3]), []);
        }
    }

    #[test]
    fn on_its_face_and_back() {
        let mut d = Deck::new();
        d.lie(4.0);
        let over = |t: f64| (t * 180.0).min(180.0).to_radians();
        let g = d.run(
            4.0,
            |t| [0.0, over(t).sin(), over(t).cos()],
            |t| [if t < 1.0 { 180.0 } else { 0.0 }, 0.0, 0.0],
        );
        assert_eq!(g[..2], [Gesture::PickedUp, Gesture::FaceDown], "{g:?}");
        assert!(d.m.handling.on_face());
        let g = d.run(
            4.0,
            |t| [0.0, -over(t).sin(), -over(t).cos()],
            |t| [if t < 1.0 { 180.0 } else { 0.0 }, 0.0, 0.0],
        );
        assert!(g.contains(&Gesture::FaceUp), "{g:?}");
    }

    #[test]
    fn shaking_is_told_from_walking() {
        let mut d = Deck::new();
        d.lie(4.0);
        d.hold(3.0);
        // Two steps a second, a third of a g.
        let walk = |t: f64| {
            [
                0.1 * (t * TAU).sin(),
                0.0,
                1.0 + 0.35 * (t * 2.0 * TAU).sin(),
            ]
        };
        assert_eq!(d.run(10.0, walk, |_| [5.0, 0.0, 0.0]), []);
        for hz in [2.5, 3.0, 4.0] {
            let shake = |t: f64| [1.8 * (t * hz * TAU).sin(), 0.0, 1.0];
            let g = d.run(1.6, shake, |_| [0.0; 3]);
            assert_eq!(g, [Gesture::Shaken], "{hz}");
            d.hold(3.0);
        }
    }

    #[test]
    fn a_fall_is_noticed_when_it_ends() {
        let mut d = Deck::new();
        d.lie(4.0);
        d.hold(3.0);
        // From a table: 0.4 s, a hard stop, then it lies.
        let fall = |t: f64| match t {
            t if t < 0.4 => [0.02, 0.05, 0.05],
            t if t < 0.5 => [1.0, 0.5, 3.9],
            _ => [0.0, 0.0, 1.0],
        };
        assert_eq!(d.run(1.0, fall, |_| [20.0, 0.0, 0.0]), [Gesture::Fell]);
        assert_eq!(d.lie(6.0), [Gesture::PutDown]);
        // A quick movement of the hand is none.
        let dip = |t: f64| [0.0, 0.0, if t < 0.12 { 0.2 } else { 1.0 }];
        d.hold(3.0);
        assert!(!d.run(1.0, dip, |_| [0.0; 3]).contains(&Gesture::Fell));
    }

    #[test]
    fn its_own_motor_is_not_a_hand() {
        let mut d = Deck::new();
        d.lie(4.0);
        let buzz = |t: f64| [0.3 * (t * 60.0).sin(), 0.0, 1.0 + 0.3 * (t * 50.0).cos()];
        d.m.handling.hush(d.t + 1_200_000);
        let turn = |t: f64| [20.0 * (t * 55.0).sin(), 0.0, 0.0];
        assert_eq!(d.run(1.0, buzz, turn), []);
        assert_eq!(d.lie(6.0), []);
    }
}
