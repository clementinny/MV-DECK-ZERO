//! Which pattern the running lights play for which event: one for every
//! application as it opens, one for every thing that happens, and one that
//! stays as long as something lasts. The shapes are in
//! `protocol/src/lights.rs`.
use crate::i18n::t as tr;
use crate::model::View;
use mv_deck::protocol::lights::{
    colour::{CYAN, GREEN, MAGENTA, NEON, ORANGE, RED, WHITE, YELLOW},
    shape::{FALL, GLOW, HOLD, RISE, ROUND, SWEEP, TWICE},
    Cue,
};
use std::time::Instant;

/// Nothing, what happens, or that and every application that is opened.
pub const NEVER: u8 = 0;
pub const EVENTS: u8 = 1;
pub const ALL: u8 = 2;

/// The bus was quiet for this long, s: the next frame is news.
const QUIET_S: f64 = 5.0;
/// The bar shows how full the battery is for this long after plugging in, s.
const PLUGGED_S: f64 = 6.0;

/// The mark of an application. Its colour tells the kind: yellow for power,
/// green for measuring, magenta for signals, cyan for links, all colours for
/// place and time, white for files, red for the deck
/// itself, orange for looking into other circuits.
pub fn mark(v: View) -> Cue {
    let (s, c) = match v {
        View::Home => return Cue::NONE,
        View::Supply => (RISE, YELLOW),
        View::Live => (SWEEP, YELLOW),
        View::Curve => (GLOW, YELLOW),
        View::Battery => (ROUND, YELLOW),
        View::Meter => (RISE, GREEN),
        View::CalBook => (FALL, GREEN),
        View::Sensors => (ROUND, GREEN),
        View::Surface => (GLOW, GREEN),
        View::Tilt => (SWEEP, GREEN),
        View::OnAir => (RISE, MAGENTA),
        View::Fm => (FALL, MAGENTA),
        View::Generator => (ROUND, MAGENTA),
        View::Rf => (GLOW, MAGENTA),
        View::Spectrum => (SWEEP, MAGENTA),
        View::Radio => (RISE, CYAN),
        View::Can => (FALL, CYAN),
        View::Terminal => (ROUND, CYAN),
        View::LinkTest => (GLOW, CYAN),
        View::Wifi | View::Bluetooth => (SWEEP, CYAN),
        View::Gps => (RISE, NEON),
        View::Remote => (FALL, NEON),
        View::Clock => (ROUND, NEON),
        View::Tags => (GLOW, NEON),
        View::Timeline => (SWEEP, NEON),
        View::Files => (RISE, WHITE),
        View::Sources => (FALL, WHITE),
        View::Jobs => (ROUND, WHITE),
        View::Camera => (GLOW, WHITE),
        View::Hidden => (ROUND, ORANGE),
        View::Moves => (FALL, YELLOW),
        View::Logic => (SWEEP, ORANGE),
        View::Flash => (RISE, ORANGE),
        View::Debug => (GLOW, ORANGE),
        View::Dashboard | View::Replay | View::Compare => (SWEEP, WHITE),
        View::Screen | View::Settings => (RISE, RED),
        View::Lock => (FALL, RED),
        View::Lights => (ROUND, RED),
        View::Bench | View::Update => (GLOW, RED),
        View::Diagnostics | View::Modules => (SWEEP, RED),
    };
    Cue::new(s, c)
}

/// What can happen, the most important first: of two at once only the first
/// is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    ChargerTrouble,
    ProbeTrouble,
    Fell,
    Disconnected,
    PowerOn,
    PowerOff,
    SignalOn,
    SignalOff,
    PacketSent,
    PacketHeard,
    TagRead,
    KeyHeard,
    KeySent,
    Traffic,
    PositionFound,
    PositionLost,
    Level,
    SweepDone,
    LinkTestDone,
    NetworksFound,
    BluetoothDone,
    Captured,
    HiddenFound,
    ChipFound,
    MemoryRead,
    Halted,
    Caught,
    Unlocked,
    Locked,
    JobChanged,
    Unplugged,
    Full,
    Connected,
    Shaken,
    PickedUp,
    PutDown,
    /// A message on the screen: a file was saved, a clock was set.
    Message,
}

impl Event {
    pub const ALL: [Self; 37] = [
        Self::ChargerTrouble,
        Self::ProbeTrouble,
        Self::Fell,
        Self::Disconnected,
        Self::PowerOn,
        Self::PowerOff,
        Self::SignalOn,
        Self::SignalOff,
        Self::PacketSent,
        Self::PacketHeard,
        Self::TagRead,
        Self::KeyHeard,
        Self::KeySent,
        Self::Traffic,
        Self::PositionFound,
        Self::PositionLost,
        Self::Level,
        Self::SweepDone,
        Self::LinkTestDone,
        Self::NetworksFound,
        Self::BluetoothDone,
        Self::Captured,
        Self::HiddenFound,
        Self::ChipFound,
        Self::MemoryRead,
        Self::Halted,
        Self::Caught,
        Self::Unlocked,
        Self::Locked,
        Self::JobChanged,
        Self::Unplugged,
        Self::Full,
        Self::Connected,
        Self::Shaken,
        Self::PickedUp,
        Self::PutDown,
        Self::Message,
    ];

    pub fn cue(self) -> Cue {
        let (s, c) = match self {
            Self::ChargerTrouble => (TWICE, RED),
            Self::ProbeTrouble => (TWICE, ORANGE),
            Self::Fell => (TWICE, WHITE),
            Self::Disconnected => (TWICE, YELLOW),
            Self::PowerOn => (RISE, YELLOW),
            Self::PowerOff => (FALL, YELLOW),
            Self::SignalOn => (RISE, MAGENTA),
            Self::SignalOff => (FALL, MAGENTA),
            Self::PacketSent => (FALL, CYAN),
            Self::PacketHeard => (RISE, CYAN),
            Self::TagRead => (GLOW, CYAN),
            Self::KeyHeard => (RISE, NEON),
            Self::KeySent => (FALL, NEON),
            Self::Traffic => (SWEEP, CYAN),
            Self::PositionFound => (ROUND, GREEN),
            Self::PositionLost => (TWICE, MAGENTA),
            Self::Level => (GLOW, GREEN),
            Self::SweepDone => (SWEEP, YELLOW),
            Self::LinkTestDone => (SWEEP, MAGENTA),
            Self::NetworksFound => (SWEEP, NEON),
            Self::BluetoothDone => (SWEEP, WHITE),
            Self::Captured => (SWEEP, ORANGE),
            Self::HiddenFound => (SWEEP, RED),
            Self::ChipFound => (GLOW, ORANGE),
            Self::MemoryRead => (RISE, ORANGE),
            Self::Halted => (FALL, ORANGE),
            Self::Caught => (GLOW, RED),
            Self::Unlocked => (RISE, GREEN),
            Self::Locked => (FALL, RED),
            Self::JobChanged => (ROUND, WHITE),
            Self::Unplugged => (FALL, GREEN),
            Self::Full => (SWEEP, GREEN),
            Self::Connected => (ROUND, CYAN),
            Self::Shaken => (ROUND, NEON),
            Self::PickedUp => (RISE, WHITE),
            Self::PutDown => (FALL, WHITE),
            Self::Message => (GLOW, WHITE),
        };
        Cue::new(s, c)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ChargerTrouble => tr("Charger trouble"),
            Self::ProbeTrouble => tr("Probe trouble"),
            Self::Fell => tr("Fell"),
            Self::Disconnected => tr("Module gone"),
            Self::PowerOn => tr("Supply on"),
            Self::PowerOff => tr("Supply off"),
            Self::SignalOn => tr("Signal on"),
            Self::SignalOff => tr("Signal off"),
            Self::PacketSent => tr("Radio sent"),
            Self::PacketHeard => tr("Radio heard"),
            Self::TagRead => tr("Tag read"),
            Self::KeyHeard => tr("Key heard"),
            Self::KeySent => tr("Key sent"),
            Self::Traffic => tr("CAN traffic"),
            Self::PositionFound => tr("Place found"),
            Self::PositionLost => tr("Place lost"),
            Self::Level => tr("Lies level"),
            Self::SweepDone => tr("Sweep done"),
            Self::LinkTestDone => tr("Test ended"),
            Self::NetworksFound => tr("Wi-Fi found"),
            Self::BluetoothDone => tr("Bluetooth"),
            Self::Captured => tr("Captured"),
            Self::HiddenFound => tr("Something hidden found"),
            Self::ChipFound => tr("Chip found"),
            Self::MemoryRead => tr("Memory read"),
            Self::Halted => tr("Halted"),
            Self::Caught => tr("Event caught"),
            Self::Unlocked => tr("Unlocked"),
            Self::Locked => tr("Locked"),
            Self::JobChanged => tr("Job changed"),
            Self::Unplugged => tr("Unplugged"),
            Self::Full => tr("Battery full"),
            Self::Connected => tr("Module there"),
            Self::Shaken => tr("Shaken"),
            Self::PickedUp => tr("Picked up"),
            Self::PutDown => tr("Put down"),
            Self::Message => tr("Message"),
        }
    }
}

/// What lasts, the most important first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lasting {
    /// The probes of the multimeter touch.
    Contact,
    /// The FM transmitter sends, or a radio is armed.
    OnAir,
    /// A copy, an update, a sweep or the reading of a chip, in %.
    Work(i32),
    /// The charger was plugged in; how full the battery is, in %.
    Charging(i32),
}

impl Lasting {
    pub const EXAMPLES: [Self; 4] = [
        Self::Contact,
        Self::OnAir,
        Self::Work(60),
        Self::Charging(75),
    ];

    pub fn cue(self) -> Cue {
        match self {
            Self::Contact => Cue::new(HOLD, GREEN),
            Self::OnAir => Cue::new(HOLD, RED),
            // In steps of 5: every step is a request.
            Self::Work(p) => Cue::bar(CYAN, p.clamp(0, 100) / 5 * 5),
            Self::Charging(p) => Cue::bar(GREEN, p.clamp(0, 100) / 5 * 5),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Contact => tr("Contact"),
            Self::OnAir => tr("On air"),
            Self::Work(_) => tr("Working"),
            Self::Charging(_) => tr("Charging"),
        }
    }
}

/// The deck at one moment, as far as the lights care.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moment {
    pub view: View,
    pub links: usize,
    pub charger: Option<bool>,
    pub trouble: bool,
    pub full: bool,
    pub supply: bool,
    pub signal: bool,
    /// Counters: packets sent and heard, CAN frames, keys heard.
    pub sent: u64,
    pub heard: u64,
    pub frames: u64,
    pub keys: u64,
    pub key_sent: Option<Instant>,
    /// When the latest tag was read, 0 for never.
    pub tag_us: u64,
    /// `None` while the receiver is not in use.
    pub position: Option<bool>,
    pub level: bool,
    pub sweeping: bool,
    pub testing: bool,
    pub networks: bool,
    pub searching: bool,
    /// The probe board: captures and memories so far, whether a chip is
    /// known and a processor stands, and whether the person has to look.
    pub captures: u64,
    /// Points, transmitters and tags found on Hidden devices so far.
    pub hidden: u64,
    pub memories: u64,
    pub chip: bool,
    pub halted: bool,
    pub probe_trouble: bool,
    pub caught: usize,
    pub locked: bool,
    pub job: Option<String>,
    pub messages: u64,
    /// Gestures so far: picked up, put down, shaken, fell.
    pub hand: [u64; 4],
    // What lasts.
    pub contact: bool,
    pub on_air: bool,
    /// In %.
    pub work: Option<i32>,
    pub battery: i32,
}

#[derive(Debug, Default)]
pub struct Cues {
    before: Option<Moment>,
    /// The last CAN frame, and when the charger was plugged in, s.
    frame_at: Option<f64>,
    plugged_at: Option<f64>,
}

impl Cues {
    /// What happened since the last moment.
    fn event(&mut self, was: &Moment, is: &Moment, now: f64) -> Option<Event> {
        use Event as E;
        // Its counters begin again with a new link.
        let same = was.links == is.links;
        let more = |a: u64, b: u64| same && b > a;
        let traffic = more(was.frames, is.frames);
        let quiet = self.frame_at.is_none_or(|t| now - t >= QUIET_S);
        if traffic {
            self.frame_at = Some(now);
        }
        let on = |a: bool, b: bool| !a && b;
        let known = |p: Option<bool>| p == Some(true);
        let all = [
            (E::ChargerTrouble, on(was.trouble, is.trouble)),
            (E::ProbeTrouble, on(was.probe_trouble, is.probe_trouble)),
            (E::Fell, is.hand[3] > was.hand[3]),
            (E::Disconnected, is.links < was.links),
            (E::PowerOn, on(was.supply, is.supply)),
            (E::PowerOff, on(is.supply, was.supply)),
            (E::SignalOn, on(was.signal, is.signal)),
            (E::SignalOff, on(is.signal, was.signal)),
            (E::PacketSent, more(was.sent, is.sent)),
            (E::PacketHeard, more(was.heard, is.heard)),
            (E::TagRead, more(was.tag_us, is.tag_us)),
            (E::KeyHeard, more(was.keys, is.keys)),
            (E::KeySent, is.key_sent > was.key_sent),
            (E::Traffic, traffic && quiet),
            (
                E::PositionFound,
                on(known(was.position), known(is.position)),
            ),
            (
                E::PositionLost,
                known(was.position) && is.position == Some(false),
            ),
            (E::Level, on(was.level, is.level)),
            (E::SweepDone, on(is.sweeping, was.sweeping)),
            (E::LinkTestDone, on(is.testing, was.testing)),
            (E::NetworksFound, on(was.networks, is.networks)),
            (E::BluetoothDone, on(is.searching, was.searching)),
            (E::Captured, is.captures > was.captures),
            (E::HiddenFound, is.hidden > was.hidden),
            (E::ChipFound, on(was.chip, is.chip)),
            (E::MemoryRead, is.memories > was.memories),
            (E::Halted, on(was.halted, is.halted)),
            (E::Caught, is.caught > was.caught),
            (E::Unlocked, on(is.locked, was.locked)),
            (E::Locked, on(was.locked, is.locked)),
            (E::JobChanged, was.job != is.job),
            (
                E::Unplugged,
                was.charger == Some(true) && is.charger == Some(false),
            ),
            (E::Full, on(was.full, is.full)),
            (E::Connected, is.links > was.links),
            (E::Shaken, is.hand[2] > was.hand[2]),
            (E::PickedUp, is.hand[0] > was.hand[0]),
            (E::PutDown, is.hand[1] > was.hand[1]),
            (E::Message, is.messages > was.messages),
        ];
        all.iter().find(|x| x.1).map(|x| x.0)
    }

    /// What to play once now, and what to keep on the strip. `now` in s.
    pub fn step(&mut self, is: Moment, now: f64, mode: u8) -> (Option<Cue>, Cue) {
        let was = self.before.replace(is.clone());
        if is.charger != Some(true) {
            self.plugged_at = None;
        } else if was.as_ref().is_some_and(|w| w.charger == Some(false)) {
            self.plugged_at = Some(now);
        }
        // The first moment is no change.
        let event = was.as_ref().and_then(|w| self.event(w, &is, now));
        if mode == NEVER {
            return (None, Cue::NONE);
        }
        let opened = was.is_some_and(|w| w.view != is.view) && mode == ALL && !is.locked;
        let once = event
            .map(Event::cue)
            .or_else(|| opened.then(|| mark(is.view)))
            .filter(|c| *c != Cue::NONE);
        let lasting = if is.contact {
            Some(Lasting::Contact)
        } else if is.on_air {
            Some(Lasting::OnAir)
        } else if let Some(p) = is.work {
            Some(Lasting::Work(p))
        } else {
            self.plugged_at
                .filter(|t| now - t < PLUGGED_S)
                .map(|_| Lasting::Charging(is.battery))
        };
        (once, lasting.map_or(Cue::NONE, Lasting::cue))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TILES;
    use mv_deck::protocol::lights::shape;

    #[test]
    fn every_application_and_every_event_has_a_pattern_of_its_own() {
        let mut marks: Vec<i32> = TILES.iter().map(|v| mark(*v).code()).collect();
        assert!(!marks.contains(&0));
        marks.sort_unstable();
        marks.dedup();
        assert_eq!(marks.len(), TILES.len());
        let mut events: Vec<i32> = Event::ALL.iter().map(|e| e.cue().code()).collect();
        events.sort_unstable();
        events.dedup();
        assert_eq!(events.len(), Event::ALL.len());
        for e in Event::ALL {
            assert!(!e.cue().stays() && !e.name().is_empty());
        }
        for l in Lasting::EXAMPLES {
            assert!(l.cue().stays() && Cue::parse(l.cue().code()) == Some(l.cue()));
        }
        // Two glows are kept for what needs the person.
        assert!(TILES.iter().all(|v| mark(*v).shape != shape::TWICE));
    }

    /// A change of the deck, and what it has to show.
    type Case = (fn(&mut Moment), Event);

    /// The events that follow when the deck goes from one moment to another.
    fn after(change: impl FnOnce(&mut Moment)) -> Option<Cue> {
        let mut c = Cues::default();
        let mut m = Moment::default();
        assert_eq!(c.step(m.clone(), 0.0, EVENTS), (None, Cue::NONE));
        change(&mut m);
        let once = c.step(m.clone(), 1.0, EVENTS).0;
        assert_eq!(c.step(m, 1.1, EVENTS).0, None, "said once");
        once
    }

    #[test]
    fn what_happens_is_played_once() {
        use Event as E;
        let cases: [Case; 27] = [
            (|m| m.trouble = true, E::ChargerTrouble),
            (|m| m.supply = true, E::PowerOn),
            (|m| m.signal = true, E::SignalOn),
            (|m| m.sent = 1, E::PacketSent),
            (|m| m.heard = 3, E::PacketHeard),
            (|m| m.tag_us = 9, E::TagRead),
            (|m| m.keys = 1, E::KeyHeard),
            (|m| m.key_sent = Some(Instant::now()), E::KeySent),
            (|m| m.frames = 40, E::Traffic),
            (|m| m.position = Some(true), E::PositionFound),
            (|m| m.level = true, E::Level),
            (|m| m.networks = true, E::NetworksFound),
            (|m| m.captures = 1, E::Captured),
            (|m| m.hidden = 1, E::HiddenFound),
            (|m| m.hand[0] = 1, E::PickedUp),
            (|m| m.hand[1] = 1, E::PutDown),
            (|m| m.hand[2] = 1, E::Shaken),
            (|m| m.hand[3] = 1, E::Fell),
            (|m| m.chip = true, E::ChipFound),
            (|m| m.memories = 1, E::MemoryRead),
            (|m| m.halted = true, E::Halted),
            (|m| m.probe_trouble = true, E::ProbeTrouble),
            (|m| m.caught = 1, E::Caught),
            (|m| m.locked = true, E::Locked),
            (|m| m.job = Some("Radio".into()), E::JobChanged),
            (|m| m.links = 1, E::Connected),
            (|m| m.messages = 1, E::Message),
        ];
        for (change, event) in cases {
            assert_eq!(after(change), Some(event.cue()), "{event:?}");
        }
        // Two at once: the more important one.
        let both = |m: &mut Moment| (m.messages, m.supply) = (1, true);
        assert_eq!(after(both), Some(E::PowerOn.cue()));
        // The receiver was started, that is all.
        assert_eq!(after(|m| m.position = Some(false)), None);
        assert_eq!(after(|m| m.sweeping = true), None);
        // The counters of a new link are not news of their own.
        let new = |m: &mut Moment| (m.links, m.heard) = (1, 500);
        assert_eq!(after(new), Some(E::Connected.cue()));
    }

    #[test]
    fn what_goes_off_has_its_own_pattern() {
        use Event as E;
        let mut c = Cues::default();
        let on = Moment {
            links: 2,
            supply: true,
            signal: true,
            position: Some(true),
            locked: true,
            sweeping: true,
            testing: true,
            searching: true,
            ..Moment::default()
        };
        c.step(on.clone(), 0.0, EVENTS);
        let cases: [Case; 8] = [
            (|m| m.links = 1, E::Disconnected),
            (|m| m.supply = false, E::PowerOff),
            (|m| m.signal = false, E::SignalOff),
            (|m| m.position = Some(false), E::PositionLost),
            (|m| m.locked = false, E::Unlocked),
            (|m| m.sweeping = false, E::SweepDone),
            (|m| m.testing = false, E::LinkTestDone),
            (|m| m.searching = false, E::BluetoothDone),
        ];
        let mut m = on;
        for (change, event) in cases {
            change(&mut m);
            let once = c.step(m.clone(), 1.0, EVENTS).0;
            assert_eq!(once, Some(event.cue()), "{event:?}");
        }
    }

    #[test]
    fn a_busy_bus_is_news_only_after_quiet() {
        let mut c = Cues::default();
        let mut m = Moment::default();
        c.step(m.clone(), 0.0, EVENTS);
        let mut news = Vec::new();
        for k in 1..100 {
            let t = f64::from(k) * 0.1;
            // Quiet from 3 s to 9 s.
            if !(30..90).contains(&k) {
                m.frames += 7;
            }
            if c.step(m.clone(), t, EVENTS).0.is_some() {
                news.push(k);
            }
        }
        assert_eq!(news, [1, 90]);
    }

    #[test]
    fn what_lasts_stays_and_the_mode_is_kept() {
        let mut c = Cues::default();
        let mut m = Moment {
            charger: Some(false),
            battery: 63,
            ..Moment::default()
        };
        c.step(m.clone(), 0.0, ALL);
        m.charger = Some(true);
        let bar = Lasting::Charging(60).cue();
        assert_eq!(c.step(m.clone(), 1.0, ALL), (None, bar));
        assert_eq!(c.step(m.clone(), 6.9, ALL), (None, bar));
        assert_eq!(c.step(m.clone(), 7.0, ALL), (None, Cue::NONE));
        m.work = Some(42);
        assert_eq!(c.step(m.clone(), 8.0, ALL).1, Lasting::Work(40).cue());
        m.on_air = true;
        m.contact = true;
        assert_eq!(c.step(m.clone(), 9.0, ALL).1, Lasting::Contact.cue());
        // Applications show their mark only when that is wanted.
        m.view = View::Gps;
        assert_eq!(c.step(m.clone(), 10.0, ALL).0, Some(mark(View::Gps)));
        m.view = View::Tags;
        assert_eq!(c.step(m.clone(), 11.0, EVENTS).0, None);
        m.view = View::Home;
        assert_eq!(c.step(m.clone(), 12.0, ALL).0, None);
        m.messages = 5;
        assert_eq!(c.step(m.clone(), 13.0, NEVER), (None, Cue::NONE));
        assert_eq!(c.step(m, 14.0, EVENTS).0, None, "not made up for later");
    }
}
