//! Looking for hidden devices in a rented room: lenses that send light back,
//! transmitters that were not heard elsewhere, and Bluetooth trackers.
//!
//! None of this can prove that a room is clean. A recorder that sends
//! nothing is not heard, and a lens is found only from the right direction.
use crate::hal::{Origin, SpectrumSource, Sweep};

// ---------------------------------------------------------------- lenses

/// How much brighter a point must become with the lamp, of 255.
const GLINT: i16 = 45;
/// All around a glint's middle, at this distance in points of a picture 1024
/// wide, less than half of it may be left. A moving edge fails that.
const RING: usize = 14;
/// A glint is looked for again this near, in parts of the picture's width.
const NEAR: f32 = 0.035;
/// The most points kept from one pair of pictures.
const MOST: usize = 24;
/// So many changes with the lamp make a find.
const SURE: u16 = 8;

/// Something small that shines back at the lamp beside the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glint {
    /// The place, 0 to 1 of the picture's width and height.
    pub at: [f32; 2],
    /// 0 to 255.
    pub strength: u8,
    /// Changes together with the lamp.
    pub seen: u16,
    /// Of so many changes since it was first seen.
    pub of: u16,
    /// It was brighter in the newest picture of its last change.
    lit: bool,
    silent: u8,
}

impl Glint {
    /// It followed the lamp often enough, and nearly always.
    pub fn sure(&self) -> bool {
        self.seen >= SURE && u32::from(self.seen) * 10 >= u32::from(self.of) * 7
    }
}

/// Compares pictures that are taken in turn with the lamp on and off.
///
/// What only reflects the room is the same in both. A lens sends the lamp's
/// light back to where it came from, so a small point comes and goes with it.
#[derive(Default)]
pub struct Lenses {
    before: Vec<u8>,
    size: [usize; 2],
    all: Vec<Glint>,
    pairs: u32,
}

impl Lenses {
    /// The next picture's red channel: the lamp is red.
    pub fn feed(&mut self, red: &[u8], size: [usize; 2]) {
        let [w, h] = size;
        if red.len() != w * h || w < 4 * RING || h < 4 * RING {
            return;
        }
        if self.size != size {
            *self = Self {
                size,
                ..Self::default()
            };
        }
        let old = std::mem::replace(&mut self.before, red.to_vec());
        if old.len() != red.len() {
            return;
        }
        self.pairs = self.pairs.saturating_add(1);
        let points = points(&old, red, size);
        self.join(&points);
    }

    fn join(&mut self, points: &[([f32; 2], i16)]) {
        let shape = self.size[1] as f32 / self.size[0] as f32;
        let mut used = vec![false; points.len()];
        for g in &mut self.all {
            g.of = g.of.saturating_add(1);
            let next = points
                .iter()
                .enumerate()
                // On and off must take turns.
                .filter(|(i, (_, d))| !used[*i] && (*d > 0) != g.lit)
                .map(|(i, (at, d))| {
                    let far = (at[0] - g.at[0]).hypot((at[1] - g.at[1]) * shape);
                    (i, far, *at, *d)
                })
                .filter(|x| x.1 <= NEAR)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match next {
                Some((i, _, at, d)) => {
                    used[i] = true;
                    g.at = at;
                    g.lit = d > 0;
                    g.strength = d.unsigned_abs().min(255) as u8;
                    g.seen = g.seen.saturating_add(1);
                    g.silent = 0;
                }
                None => g.silent = g.silent.saturating_add(1),
            }
        }
        self.all.retain(|g| g.silent < 4);
        for (i, (at, d)) in points.iter().enumerate() {
            if !used[i] && self.all.len() < 4 * MOST {
                self.all.push(Glint {
                    at: *at,
                    strength: d.unsigned_abs().min(255) as u8,
                    seen: 1,
                    of: 1,
                    lit: *d > 0,
                    silent: 0,
                });
            }
        }
    }

    /// What follows the lamp, the strongest first.
    pub fn found(&self) -> Vec<Glint> {
        let mut all: Vec<_> = self.all.iter().copied().filter(Glint::sure).collect();
        all.sort_by_key(|g| std::cmp::Reverse(g.strength));
        all
    }

    /// Pictures compared so far.
    pub fn pairs(&self) -> u32 {
        self.pairs
    }
}

/// Small points that became brighter (above 0) or darker, strongest first.
fn points(old: &[u8], new: &[u8], [w, h]: [usize; 2]) -> Vec<([f32; 2], i16)> {
    let ring = (RING * w / 1024).max(6);
    let d = |k: usize| i16::from(new[k]) - i16::from(old[k]);
    let mut all = Vec::new();
    for y in ring..h - ring {
        for x in ring..w - ring {
            let k = y * w + x;
            let v = d(k);
            let a = v.abs();
            if a < GLINT {
                continue;
            }
            // The highest of its neighbours; of equals, the first.
            let side = |v2: i16| v2.signum() * v.signum() * v2.abs();
            let first = [k - w - 1, k - w, k - w + 1, k - 1];
            let later = [k + 1, k + w - 1, k + w, k + w + 1];
            if first.iter().any(|j| side(d(*j)) >= a) || later.iter().any(|j| side(d(*j)) > a) {
                continue;
            }
            all.push((k, v));
        }
    }
    all.sort_by_key(|(_, v)| std::cmp::Reverse(v.abs()));
    // A flat top gives several points: the strongest stands for all of them.
    let mut kept: Vec<(usize, i16)> = Vec::new();
    let mut found = Vec::new();
    for (k, v) in all {
        let near = |j: usize| (k % w).abs_diff(j % w) <= ring && (k / w).abs_diff(j / w) <= ring;
        if kept.iter().any(|(j, _)| near(*j)) {
            continue;
        }
        kept.push((k, v));
        // The middle of the bright patch: its first point may be at its edge.
        let (mut n, mut mx, mut my) = (0, 0, 0);
        let half = ring as isize * 2 / 3;
        for dy in -half..=half {
            for dx in -half..=half {
                let j = k.wrapping_add_signed(dy * w as isize + dx);
                if d(j).signum() == v.signum() && d(j).abs() * 2 >= v.abs() {
                    n += 1;
                    mx += dx;
                    my += dy;
                }
            }
        }
        let (x, y) = ((k % w) as isize + mx / n, (k / w) as isize + my / n);
        let (r, s) = (ring as isize, (ring * 3 / 4) as isize);
        let dark = |dx: isize, dy: isize| {
            let (x, y) = (x + dx, y + dy);
            let inside = x >= 0 && y >= 0 && x < w as isize && y < h as isize;
            inside && d(y as usize * w + x as usize).abs() * 2 < v.abs()
        };
        let around = [
            (0, -r),
            (0, r),
            (-r, 0),
            (r, 0),
            (-s, -s),
            (-s, s),
            (s, -s),
            (s, s),
        ];
        if around.iter().all(|(dx, dy)| dark(*dx, *dy)) {
            let at = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            found.push((at, v));
        }
        // A scene that moves as a whole has nothing to find.
        if found.len() == MOST || kept.len() == 40 * MOST {
            break;
        }
    }
    found
}

// ----------------------------------------------------------- transmitters

/// Which part of the radio bands to go through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    All,
    /// Where simple radio microphones and remote controls send.
    Microphones,
    /// Where phones send, and with them bugs and GPS trackers with a SIM.
    Phones,
    /// What the clocks of running electronics let out, a few centimetres from
    /// a loop on the receiver's cable.
    Object,
}

impl Range {
    /// Those for a whole room.
    pub const ALL: [Self; 3] = [Self::All, Self::Microphones, Self::Phones];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The FM broadcast band.
    Broadcast,
    /// Short-range devices, licensed radios and simple bugs.
    Short,
    /// Phones send here, base stations do not.
    Phone,
    /// A line from inside an object.
    Clock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    pub from_khz: u32,
    pub to_khz: u32,
    pub kind: Kind,
}

const fn band(from_khz: u32, to_khz: u32, kind: Kind) -> Band {
    Band {
        from_khz,
        to_khz,
        kind,
    }
}

/// Up to what the RTL-SDR's tuner reaches. Phones also send above it, for
/// example around 1.9 and 2.5 GHz: nothing here hears that.
pub const BANDS: [Band; 9] = [
    band(87_500, 108_000, Kind::Broadcast),
    band(137_000, 174_000, Kind::Short),
    band(310_000, 320_000, Kind::Short),
    band(390_000, 470_000, Kind::Short),
    band(698_000, 748_000, Kind::Phone),
    band(824_000, 862_000, Kind::Phone),
    band(863_000, 870_000, Kind::Short),
    band(880_000, 928_000, Kind::Phone),
    band(1_710_000, 1_764_000, Kind::Phone),
];

/// For [`Range::Object`]: from the lowest that every RTL-SDR reaches, up to
/// where broadcasts begin.
const NEAR_BAND: Band = band(24_000, 80_000, Kind::Clock);

/// What a channel holds, in kHz.
pub const CHANNEL_KHZ: u32 = 20;
/// Used of one tuning: the edges of a sweep are weak.
const USED_KHZ: u32 = 1_600;
/// Around the middle, where the receiver has a line of its own.
const MIDDLE_HZ: f32 = 16_000.0;
/// A second pass moves by this, so that the first one's middles are heard.
const SHIFT_KHZ: u32 = 400;
/// Thrown away after tuning.
const STALE: u8 = 2;
/// Looked at after that.
const LOOKS: u8 = 6;
/// So much stronger than at the other place is a find, dB.
pub const MORE_DB: f32 = 12.0;
/// The same beside an object, where many sweeps are averaged.
pub const MORE_NEAR_DB: f32 = 5.0;
/// Channels apart that still belong to one transmitter.
const GAP: usize = 6;

/// The strongest that each channel ever was at one place.
#[derive(Clone, Debug, Default)]
struct Place {
    db: Vec<f32>,
    passes: u32,
}

/// A transmitter that was not there at the other place, or much weaker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Find {
    pub from_khz: u32,
    pub to_khz: u32,
    /// Where it is strongest.
    pub peak_khz: u32,
    /// Above the other place, dB.
    pub more_db: f32,
    /// Heard in so many passes.
    pub heard: u32,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    /// Outside or in another building: what is normal here.
    Before,
    /// In the room.
    Room,
}

/// Goes through the bands again and again and keeps what was strongest.
pub struct Survey {
    range: Range,
    /// Channels of 20 kHz: the first one's frequency and the kind, by band.
    bands: Vec<(Band, usize)>,
    channels: usize,
    before: Place,
    room: Place,
    /// Passes in the room in which the channel was over the other place.
    heard: Vec<u32>,
    at: Where,
    tunings: Vec<u32>,
    step: usize,
    /// Sweeps since the last tuning; `None` before it.
    sweeps: Option<u8>,
    /// Beside an object: the power of the sweeps so far.
    sum: Vec<f32>,
    running: bool,
}

impl Survey {
    pub fn new(range: Range) -> Self {
        let mut bands = Vec::new();
        let mut channels = 0;
        for b in BANDS.into_iter().chain([NEAR_BAND]) {
            let wanted = match range {
                Range::Object => b.kind == Kind::Clock,
                _ if b.kind == Kind::Clock => false,
                Range::All => true,
                Range::Microphones => b.kind != Kind::Phone,
                Range::Phones => b.kind == Kind::Phone,
            };
            if wanted {
                bands.push((b, channels));
                channels += ((b.to_khz - b.from_khz) / CHANNEL_KHZ) as usize;
            }
        }
        Self {
            range,
            bands,
            channels,
            before: Place::default(),
            room: Place::default(),
            heard: vec![0; channels],
            at: Where::Before,
            tunings: Vec::new(),
            step: 0,
            sweeps: None,
            sum: Vec::new(),
            running: false,
        }
    }

    pub fn range(&self) -> Range {
        self.range
    }

    pub fn running(&self) -> Option<Where> {
        self.running.then_some(self.at)
    }

    /// Whole passes at this place.
    pub fn passes(&self, at: Where) -> u32 {
        match at {
            Where::Before => self.before.passes,
            Where::Room => self.room.passes,
        }
    }

    /// Part of the current pass that is done, 0 to 1.
    pub fn progress(&self) -> f32 {
        self.step as f32 / self.tunings.len().max(1) as f32
    }

    /// Begin at a place, or begin it anew. The room needs a whole pass at the
    /// other place first.
    pub fn start(&mut self, at: Where) -> bool {
        if at == Where::Room && self.before.passes == 0 {
            return false;
        }
        let empty = Place {
            db: vec![f32::NEG_INFINITY; self.channels],
            passes: 0,
        };
        if at == Where::Before {
            self.before = empty.clone();
        }
        self.room = empty;
        self.heard = vec![0; self.channels];
        self.at = at;
        self.running = true;
        self.plan();
        true
    }

    pub fn stop(&mut self) {
        self.running = false;
        self.sweeps = None;
    }

    fn plan(&mut self) {
        let odd = self.passes(self.at) % 2 == 1;
        let shift = if odd { SHIFT_KHZ } else { 0 };
        self.tunings.clear();
        for (b, _) in &self.bands {
            let mut f = b.from_khz + USED_KHZ / 2 - shift;
            loop {
                self.tunings.push(f);
                if f + USED_KHZ / 2 >= b.to_khz {
                    break;
                }
                f += USED_KHZ;
            }
        }
        self.step = 0;
        self.sweeps = None;
    }

    fn channel(&self, khz: f32) -> Option<usize> {
        let (b, first) = self
            .bands
            .iter()
            .find(|(b, _)| khz >= b.from_khz as f32 && khz < b.to_khz as f32)?;
        Some(first + ((khz - b.from_khz as f32) / CHANNEL_KHZ as f32) as usize)
    }

    /// Do what is due: tune, or take the sweeps that arrived.
    pub fn poll(&mut self, source: &mut dyn SpectrumSource, dt_us: u64) -> Result<(), String> {
        if !self.running {
            return Ok(());
        }
        if let Some(e) = source.error() {
            self.stop();
            return Err(e);
        }
        let Some(done) = self.sweeps else {
            let khz = self.tunings[self.step];
            if let Err(e) = source.tune(u64::from(khz) * 1_000) {
                self.stop();
                return Err(e);
            }
            self.sweeps = Some(0);
            return Ok(());
        };
        let Some(s) = source.sweep(dt_us) else {
            return Ok(());
        };
        let near = self.range == Range::Object;
        if done < STALE {
            self.sum.clear();
        } else if near {
            // A clock is steady: averaging lifts it out of the noise.
            self.sum.resize(s.db.len(), 0.0);
            for (a, db) in self.sum.iter_mut().zip(&s.db) {
                *a += 10f32.powf(db / 10.0);
            }
        } else {
            self.take(&s);
        }
        if done + 1 < STALE + LOOKS {
            self.sweeps = Some(done + 1);
            return Ok(());
        }
        if near {
            let mean = |a: &f32| 10.0 * (a / f32::from(LOOKS)).max(1e-14).log10();
            let db = self.sum.iter().map(mean).collect();
            self.take(&Sweep { db, ..s });
        }
        self.sweeps = None;
        self.step += 1;
        if self.step == self.tunings.len() {
            match self.at {
                Where::Before => self.before.passes += 1,
                Where::Room => self.room.passes += 1,
            }
            self.plan();
        }
        Ok(())
    }

    fn take(&mut self, s: &Sweep) {
        let n = s.db.len();
        let width = s.span_hz as f32 / n.max(1) as f32;
        let middle = s.center_hz as f32 / 1e3;
        let pass = self.room.passes + 1;
        for (i, db) in s.db.iter().enumerate() {
            let off = (i as f32 - n as f32 / 2.0) * width;
            if off.abs() < MIDDLE_HZ || off.abs() > USED_KHZ as f32 * 500.0 {
                continue;
            }
            let Some(c) = self.channel(middle + off / 1e3) else {
                continue;
            };
            let place = match self.at {
                Where::Before => &mut self.before,
                Where::Room => &mut self.room,
            };
            place.db[c] = place.db[c].max(*db);
            // The upper half of the counter remembers the last pass.
            if self.at == Where::Room
                && *db - self.usual(c) >= self.more()
                && self.heard[c] >> 16 != pass & 0xFFFF
            {
                self.heard[c] = (pass & 0xFFFF) << 16 | ((self.heard[c] & 0xFFFF) + 1);
            }
        }
    }

    fn more(&self) -> f32 {
        if self.range == Range::Object {
            MORE_NEAR_DB
        } else {
            MORE_DB
        }
    }

    /// The strongest that this channel or one beside it was at the other
    /// place: receivers and transmitters drift a little.
    fn usual(&self, c: usize) -> f32 {
        let to = (c + 2).min(self.before.db.len());
        self.before.db[c.saturating_sub(1)..to]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// What is new in the room, the strongest first.
    pub fn found(&self) -> Vec<Find> {
        let mut out: Vec<Find> = Vec::new();
        if self.room.db.is_empty() {
            return out;
        }
        for (b, first) in &self.bands {
            let n = ((b.to_khz - b.from_khz) / CHANNEL_KHZ) as usize;
            let mut last: Option<usize> = None;
            for c in *first..first + n {
                let more = self.room.db[c] - self.usual(c);
                if !more.is_finite() || more < self.more() {
                    continue;
                }
                let from = b.from_khz + (c - first) as u32 * CHANNEL_KHZ;
                let heard = self.heard[c] & 0xFFFF;
                // A clock is there in every pass, a passing disturbance not.
                if b.kind == Kind::Clock && (heard < 2 || heard * 3 < self.room.passes * 2) {
                    continue;
                }
                match out
                    .last_mut()
                    .filter(|_| last.is_some_and(|l| c - l <= GAP))
                {
                    Some(f) => {
                        f.to_khz = from + CHANNEL_KHZ;
                        f.heard = f.heard.max(heard);
                        if more > f.more_db {
                            f.more_db = more;
                            f.peak_khz = from + CHANNEL_KHZ / 2;
                        }
                    }
                    None => out.push(Find {
                        from_khz: from,
                        to_khz: from + CHANNEL_KHZ,
                        peak_khz: from + CHANNEL_KHZ / 2,
                        more_db: more,
                        heard,
                        kind: b.kind,
                    }),
                }
                last = Some(c);
            }
        }
        out.sort_by(|a, b| b.more_db.total_cmp(&a.more_db));
        out
    }
}

/// Clocks that converters for sound run on, in Hz: 256 times 48, 44.1 and
/// 16 kHz with their halves and quarters.
const SOUND_CLOCKS: [u32; 7] = [
    12_288_000, 11_289_600, 6_144_000, 5_644_800, 4_096_000, 3_072_000, 2_822_400,
];

/// The sound clock on whose multiples the lines lie, if they do. A recorder
/// has one, and so have phones, computers and radios.
pub fn sound_clock(finds: &[Find]) -> Option<u32> {
    // A channel is this wide to both sides, with a crystal's error.
    const NEAR_HZ: u32 = 14_000;
    let lines: Vec<u32> = finds
        .iter()
        .filter(|f| f.kind == Kind::Clock)
        .map(|f| f.peak_khz * 1_000)
        .collect();
    SOUND_CLOCKS.into_iter().find(|clock| {
        let off = |hz: &&u32| (**hz % clock).min(clock - **hz % clock) <= NEAR_HZ;
        let hits = lines.iter().filter(off).count();
        // As many as this would fall there by chance.
        let chance = lines.len() as f32 * 2.0 * NEAR_HZ as f32 / *clock as f32;
        hits >= 3 && hits as f32 >= 8.0 * chance
    })
}

/// The receiver's own line is kept away from what is followed.
const ASIDE_HZ: u64 = 300_000;
/// Heard this long at most for one value: bugs with a SIM send in bursts.
const HOLD: usize = 12;

/// The strength of one transmitter while the person walks.
#[derive(Clone, Debug)]
pub struct Follow {
    pub khz: u32,
    /// Half of what is listened to, in Hz.
    half_hz: f32,
    tuned: bool,
    stale: u8,
    recent: Vec<f32>,
    /// dB, one for each eighth of a second or so, the newest last.
    pub past: Vec<f32>,
    pub best: f32,
}

impl Follow {
    pub fn new(f: &Find) -> Self {
        let half = (f.to_khz - f.from_khz) as f32 * 500.0;
        Self {
            khz: f.peak_khz,
            half_hz: half.clamp(20_000.0, 200_000.0),
            tuned: false,
            stale: 0,
            recent: Vec::new(),
            past: Vec::new(),
            best: f32::NEG_INFINITY,
        }
    }

    pub fn poll(&mut self, source: &mut dyn SpectrumSource, dt_us: u64) -> Result<(), String> {
        if let Some(e) = source.error() {
            return Err(e);
        }
        let hz = u64::from(self.khz) * 1_000;
        if !self.tuned {
            source.tune(hz - ASIDE_HZ)?;
            self.tuned = true;
            return Ok(());
        }
        let Some(s) = source.sweep(dt_us) else {
            return Ok(());
        };
        if self.stale < STALE {
            self.stale += 1;
            return Ok(());
        }
        let n = s.db.len();
        let width = s.span_hz as f32 / n.max(1) as f32;
        let level =
            s.db.iter()
                .enumerate()
                .filter(|(i, _)| {
                    let off = (*i as f32 - n as f32 / 2.0) * width - ASIDE_HZ as f32;
                    off.abs() <= self.half_hz
                })
                .map(|(_, v)| *v)
                .fold(f32::NEG_INFINITY, f32::max);
        if !level.is_finite() {
            return Ok(());
        }
        self.recent.push(level);
        if self.recent.len() >= HOLD {
            let top = self.recent.drain(..).fold(f32::NEG_INFINITY, f32::max);
            self.best = self.best.max(top);
            if self.past.len() >= 160 {
                self.past.remove(0);
            }
            self.past.push(top);
        }
        Ok(())
    }

    pub fn now(&self) -> Option<f32> {
        self.past.last().copied()
    }

    /// Stronger or weaker than a few seconds ago, dB.
    pub fn trend(&self) -> Option<f32> {
        let n = self.past.len();
        let mean = |x: &[f32]| x.iter().sum::<f32>() / x.len() as f32;
        (n >= 12).then(|| mean(&self.past[n - 4..]) - mean(&self.past[n - 12..n - 4]))
    }
}

// ------------------------------------------------------ Bluetooth trackers

/// Trackers name their kind in what they send, because phones warn of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracker {
    /// AirTag or another tag in Apple's network, away from its owner.
    Apple,
    /// Any maker's tag in Google's network.
    Google,
    Samsung,
    Tile,
    Chipolo,
    Other,
}

impl Tracker {
    pub fn name(self) -> &'static str {
        match self {
            Self::Apple => "AirTag / Apple Find My",
            Self::Google => "Google Find Hub",
            Self::Samsung => "Samsung SmartTag",
            Self::Tile => "Tile",
            Self::Chipolo => "Chipolo",
            Self::Other => "Bluetooth tracker",
        }
    }
}

/// `maker` holds the data after a company's number, `service` the data after
/// a service's 16-bit number. The same marks as in the AirGuard project.
pub fn tracker(maker: &[(u16, Vec<u8>)], service: &[(u16, Vec<u8>)]) -> Option<Tracker> {
    // A full message of 25 bytes: the tag is away from its owner. The two
    // bits say that it is a tag, not a computer or headphones.
    let apple = |d: &[u8]| matches!(d, [0x12, 0x19, status, ..] if status & 0x18 == 0x10);
    if maker.iter().any(|(id, d)| *id == 0x004C && apple(d)) {
        return Some(Tracker::Apple);
    }
    service.iter().find_map(|(id, d)| match id {
        // Eddystone beacons share the number; these two kinds are tags.
        0xFEAA if matches!(d.first(), Some(0x40 | 0x41)) => Some(Tracker::Google),
        0xFD5A => Some(Tracker::Samsung),
        0xFEED | 0xFEEC => Some(Tracker::Tile),
        0xFE33 => Some(Tracker::Chipolo),
        // What Apple and Google agreed on for the tags of all makers.
        0xFCB2 => Some(Tracker::Other),
        _ => None,
    })
}

// ------------------------------------------------------------ an invention

/// An invented flat for the simulator: broadcasts everywhere, and in the room
/// a radio microphone and a phone module that sends now and then.
pub struct SimFlat {
    pub inside: bool,
    /// It has a loop, and what is inside is an object with a recorder.
    pub close: bool,
    center_hz: u64,
    t_us: u64,
    rng: u64,
}

impl Default for SimFlat {
    fn default() -> Self {
        Self {
            inside: false,
            close: false,
            center_hz: 100_000_000,
            t_us: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

/// The invented microphone's frequency.
pub const SIM_MICROPHONE_KHZ: u32 = 433_610;
/// The middle of what the invented phone module uses.
pub const SIM_PHONE_KHZ: u32 = 897_400;

impl SimFlat {
    fn random(&mut self) -> f32 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }
}

impl SimFlat {
    /// Lines of 2 kHz. The deck's own clock at 25 MHz is always there, the
    /// recorder's at 12.288 MHz only beside the object.
    fn beside_an_object(&mut self) -> Sweep {
        const SPAN: u32 = 2_048_000;
        const BINS: usize = 1024;
        let mut db: Vec<f32> = (0..BINS).map(|_| -78.0 + 3.0 * self.random()).collect();
        let low = self.center_hz as f64 - f64::from(SPAN) / 2.0;
        let mut line = |hz: f64, peak: f32| {
            let bin = ((hz - low) / f64::from(SPAN) * BINS as f64).round();
            if (0.0..BINS as f64).contains(&bin) {
                db[bin as usize] = peak;
            }
        };
        for k in 1..4 {
            line(25_000_000.0 * f64::from(k), -52.0);
        }
        if self.inside {
            for k in 2..7 {
                line(12_288_000.0 * f64::from(k), -60.0 - k as f32);
            }
        }
        db[BINS / 2] = -30.0;
        Sweep {
            center_hz: self.center_hz,
            span_hz: SPAN,
            db,
        }
    }
}

impl SpectrumSource for SimFlat {
    fn origin(&self) -> Origin {
        Origin::Simulated
    }

    fn describe(&self) -> String {
        "Invented flat (no receiver)".into()
    }

    fn tune(&mut self, center_hz: u64) -> Result<(), String> {
        self.center_hz = center_hz;
        Ok(())
    }

    fn center_hz(&self) -> u64 {
        self.center_hz
    }

    fn listen_closely(&mut self, on: bool) -> Result<(), String> {
        self.close = on;
        Ok(())
    }

    fn sweep(&mut self, dt_us: u64) -> Option<Sweep> {
        const SPAN: u32 = 2_048_000;
        const BINS: usize = 512;
        self.t_us += dt_us;
        if self.close {
            return Some(self.beside_an_object());
        }
        let mut db: Vec<f32> = (0..BINS).map(|_| -70.0 + 4.0 * self.random()).collect();
        let t = self.t_us as f32 / 1e6;
        let middle = self.center_hz as f32 / 1e3;
        let mut add = |khz: u32, half_khz: f32, peak: f32| {
            for (i, v) in db.iter_mut().enumerate() {
                let f = middle + (i as f32 - BINS as f32 / 2.0) * (SPAN as f32 / 1e3) / BINS as f32;
                if (f - khz as f32).abs() <= half_khz {
                    *v = v.max(peak);
                }
            }
        };
        for khz in [89_300, 93_500, 98_100, 101_900, 105_300] {
            add(khz, 80.0, -38.0);
        }
        add(1_712_000, 90.0, -55.0);
        if self.inside {
            // Nearer and farther, as if somebody walked about.
            add(SIM_MICROPHONE_KHZ, 12.0, -36.0 + 9.0 * (t / 5.0).sin());
            if self.t_us % 2_000_000 < 900_000 {
                add(SIM_PHONE_KHZ, 100.0, -44.0);
            }
        }
        // The receiver's own line.
        db[BINS / 2] = -30.0;
        Some(Sweep {
            center_hz: self.center_hz,
            span_hz: SPAN,
            db,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 512;
    const H: usize = 384;

    /// A dim room. `lamp` lights a lens at `lens`; the other light beats on
    /// its own, and a bright bar moves.
    fn picture(n: usize, lens: Option<[usize; 3]>, blinker: usize) -> Vec<u8> {
        let mut p: Vec<u8> = (0..W * H).map(|k| 20 + (k * 31 % 7) as u8).collect();
        let mut dot = |x: usize, y: usize, size: usize, v: u8| {
            for dy in 0..size {
                for dx in 0..size {
                    p[(y + dy) * W + x + dx] = v;
                }
            }
        };
        if let Some([x, y, size]) = lens.filter(|_| n.is_multiple_of(2)) {
            // The hand is never quite still.
            dot(x + n % 5, y + n % 3, size, 220);
        }
        if (n / blinker).is_multiple_of(2) {
            dot(400, 60, 3, 250);
        }
        dot(60, 60, 3, 255);
        for y in 200..320 {
            for x in 0..30 {
                p[y * W + 100 + n * 3 % 200 + x] = 230;
            }
        }
        p
    }

    fn look(lens: Option<[usize; 3]>, blinker: usize, pictures: usize) -> Vec<Glint> {
        let mut l = Lenses::default();
        for n in 0..pictures {
            l.feed(&picture(n, lens, blinker), [W, H]);
        }
        l.found()
    }

    #[test]
    fn a_lens_is_found_and_nothing_else() {
        // From a single point to a patch that dazzles the camera.
        for size in [1, 2, 3, 5, 7] {
            let found = look(Some([300, 150, size]), 5, 24);
            assert_eq!(found.len(), 1, "{size}: {found:?}");
            let [x, y] = found[0].at;
            assert!((x * W as f32 - 305.0).abs() < 7.0, "{size}: {x}");
            assert!((y * H as f32 - 154.0).abs() < 7.0, "{size}: {y}");
        }
    }

    #[test]
    fn a_large_thing_that_shines_is_not_a_lens() {
        // A window pane or a mirror returns the lamp as a wide patch.
        assert_eq!(look(Some([300, 150, 40]), 5, 24), []);
    }

    /// Looking takes less time than the camera needs for a picture.
    #[test]
    fn a_noisy_picture_does_not_hold_the_program_up() {
        let noise = |mut r: u32| -> Vec<u8> {
            (0..1024 * 768)
                .map(|_| {
                    r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (r >> 24) as u8
                })
                .collect()
        };
        let mut l = Lenses::default();
        l.feed(&noise(1), [1024, 768]);
        let t = std::time::Instant::now();
        l.feed(&noise(2), [1024, 768]);
        assert!(t.elapsed().as_millis() < 1_500, "{:?}", t.elapsed());
    }

    #[test]
    fn a_blinking_light_a_lamp_and_a_moving_edge_are_not_lenses() {
        for blinker in [2, 3, 5, 9] {
            assert_eq!(look(None, blinker, 40), [], "{blinker}");
        }
    }

    #[test]
    fn odd_pictures_are_refused_and_another_size_begins_anew() {
        let mut l = Lenses::default();
        l.feed(&[1, 2, 3], [W, H]);
        l.feed(&[0; 16], [4, 4]);
        assert_eq!(l.pairs(), 0);
        l.feed(&vec![0; W * H], [W, H]);
        l.feed(&vec![0; W * H], [W, H]);
        assert_eq!(l.pairs(), 1);
        l.feed(&vec![0; H * W], [H, W]);
        assert_eq!(l.pairs(), 0);
    }

    fn run(s: &mut Survey, flat: &mut SimFlat, at: Where, passes: u32) {
        flat.inside = at == Where::Room;
        assert!(s.start(at));
        while s.passes(at) < passes {
            s.poll(flat, 7_000).unwrap();
        }
        s.stop();
    }

    #[test]
    fn only_what_is_new_in_the_room_is_found() {
        let mut s = Survey::new(Range::All);
        let mut flat = SimFlat::default();
        assert!(!s.start(Where::Room), "nothing to compare with yet");
        run(&mut s, &mut flat, Where::Before, 2);
        run(&mut s, &mut flat, Where::Room, 6);
        let found = s.found();
        assert_eq!(found.len(), 2, "{found:?}");
        let near = |a: u32, b: u32| a.abs_diff(b) <= 120;
        let mic = found.iter().find(|f| f.kind == Kind::Short).unwrap();
        assert!(near(mic.peak_khz, SIM_MICROPHONE_KHZ), "{mic:?}");
        assert_eq!(mic.heard, 6);
        let phone = found.iter().find(|f| f.kind == Kind::Phone).unwrap();
        assert!(near(phone.peak_khz, SIM_PHONE_KHZ), "{phone:?}");
        assert!(phone.to_khz - phone.from_khz <= 240, "{phone:?}");
    }

    #[test]
    fn the_same_place_twice_has_nothing_new() {
        let mut s = Survey::new(Range::All);
        let mut flat = SimFlat::default();
        run(&mut s, &mut flat, Where::Before, 2);
        assert!(s.start(Where::Room));
        while s.passes(Where::Room) < 4 {
            s.poll(&mut flat, 7_000).unwrap();
        }
        assert_eq!(s.found(), []);
    }

    #[test]
    fn every_channel_is_heard_after_two_passes() {
        for range in Range::ALL {
            let mut s = Survey::new(range);
            let mut flat = SimFlat::default();
            run(&mut s, &mut flat, Where::Before, 2);
            let deaf = s.before.db.iter().filter(|d| !d.is_finite()).count();
            assert_eq!(deaf, 0, "{range:?}");
        }
    }

    #[test]
    fn a_recorder_in_an_object_is_told_by_its_sound_clock() {
        let mut s = Survey::new(Range::Object);
        let mut flat = SimFlat::default();
        flat.listen_closely(true).unwrap();
        run(&mut s, &mut flat, Where::Before, 2);
        run(&mut s, &mut flat, Where::Room, 1);
        assert_eq!(s.found(), [], "one pass is no proof");
        run(&mut s, &mut flat, Where::Room, 3);
        let found = s.found();
        assert_eq!(found.len(), 5, "{found:?}");
        assert_eq!(sound_clock(&found), Some(12_288_000));
        // The loop in the air again: only the deck's own clock.
        flat.inside = false;
        assert!(s.start(Where::Room));
        while s.passes(Where::Room) < 4 {
            s.poll(&mut flat, 16_000).unwrap();
        }
        assert_eq!(s.found(), []);
    }

    #[test]
    fn lines_of_other_electronics_have_no_sound_clock() {
        let find = |khz: u32| Find {
            from_khz: khz - 10,
            to_khz: khz + 10,
            peak_khz: khz,
            more_db: 20.0,
            heard: 3,
            kind: Kind::Clock,
        };
        let of = |all: &[u32]| sound_clock(&all.iter().map(|k| find(*k)).collect::<Vec<_>>());
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[24_570, 36_870]), None, "two may be chance");
        assert_eq!(of(&[24_010, 48_010, 72_010]), None, "a 24 MHz crystal");
        assert_eq!(of(&[25_010, 50_010, 75_010]), None);
        assert_eq!(of(&[33_870, 45_150, 56_450]), Some(11_289_600));
        // So many lines that some fall anywhere.
        let many: Vec<u32> = (0..900).map(|k| 24_010 + k * 60).collect();
        assert_eq!(of(&many), None);
    }

    #[test]
    fn a_source_that_refuses_ends_the_survey() {
        let mut s = Survey::new(Range::Phones);
        assert!(s.start(Where::Before));
        let mut other = crate::hal::SyntheticSpectrum::new(1);
        assert!(s.poll(&mut other, 1_000).is_err());
        assert_eq!(s.running(), None);
    }

    #[test]
    fn following_shows_nearer_and_farther() {
        let mut flat = SimFlat {
            inside: true,
            ..SimFlat::default()
        };
        let find = Find {
            from_khz: 433_600,
            to_khz: 433_620,
            peak_khz: SIM_MICROPHONE_KHZ,
            more_db: 30.0,
            heard: 1,
            kind: Kind::Short,
        };
        let mut f = Follow::new(&find);
        let (mut up, mut down) = (false, false);
        for _ in 0..4_000 {
            f.poll(&mut flat, 8_000).unwrap();
            up |= f.trend().is_some_and(|t| t > 1.0);
            down |= f.trend().is_some_and(|t| t < -1.0);
        }
        assert!(up && down);
        assert!((f.best - -27.0).abs() < 1.0, "{}", f.best);
        assert_eq!(f.past.len(), 160);
    }

    #[test]
    fn trackers_are_told_from_other_devices() {
        let maker = |d: &[u8]| tracker(&[(0x004C, d.to_vec())], &[]);
        assert_eq!(maker(&[0x12, 0x19, 0x10, 1, 2]), Some(Tracker::Apple));
        // Beside its owner, a computer, headphones, another message.
        assert_eq!(maker(&[0x12, 0x02, 0x10, 1]), None);
        assert_eq!(maker(&[0x12, 0x19, 0x00, 1]), None);
        assert_eq!(maker(&[0x12, 0x19, 0x18, 1]), None);
        assert_eq!(maker(&[0x07, 0x19, 0x10]), None);
        assert_eq!(maker(&[]), None);
        assert_eq!(tracker(&[(0x0075, vec![0x12, 0x19, 0x10])], &[]), None);
        let service = |id, d: &[u8]| tracker(&[], &[(id, d.to_vec())]);
        assert_eq!(service(0xFEAA, &[0x40, 9]), Some(Tracker::Google));
        assert_eq!(service(0xFEAA, &[0x10, 9]), None);
        assert_eq!(service(0xFD5A, &[]), Some(Tracker::Samsung));
        assert_eq!(service(0xFEED, &[2, 0]), Some(Tracker::Tile));
        assert_eq!(service(0xFE33, &[]), Some(Tracker::Chipolo));
        assert_eq!(service(0xFCB2, &[2]), Some(Tracker::Other));
        assert_eq!(service(0x180F, &[50]), None);
    }
}
