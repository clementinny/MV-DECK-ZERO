//! The probe board, MVZ-PROBE: eight lines for unknown circuits.
//!
//! It has a USB device and small messages of its own, because it moves far
//! more data than a controller link. A message is `COBS(kind u8 · payload ·
//! crc u16) 0x00`, little-endian, with the CRC of the other links.
//!
//! The rules that keep a circuit under test alive are in [`Guard`]. The
//! firmware and the simulated board both use it.
use crate::{cobs_decode, cobs_encode, crc16};

/// The messages' version, in [`Up::Hello`].
pub const VERSION: u8 = 2;
/// pid.codes test identifiers. Replace before any device leaves the bench.
pub const VID: u16 = 0x1209;
pub const PID: u16 = 0x0002;
/// Lines on the PROBE socket.
pub const LINES: usize = 8;
/// Bytes in one [`Up::Data`].
pub const DATA: usize = 240;
/// Largest message before it is encoded.
const BODY: usize = 1 + 4 + DATA + 2;
/// Holds any encoded message with its delimiter.
pub const WIRE: usize = BODY + 2 + 1;
/// Samples the board can hold.
pub const DEPTH: u32 = 192 * 1024;
/// Samples a second. All divide the module's 125 MHz without a rest.
pub const RATES: [u32; 7] = [
    10_000, 50_000, 100_000, 500_000, 1_000_000, 5_000_000, 25_000_000,
];
/// The computer says something at least this often, or the board lets go of
/// everything.
pub const SILENCE_US: u64 = 1_000_000;

/// Where the FLASH socket's signals are among the lines.
pub mod flash_line {
    pub const MISO: usize = 0;
    pub const CS: usize = 1;
    pub const CLK: usize = 2;
    pub const MOSI: usize = 3;
    pub const WP: usize = 4;
    pub const HOLD: usize = 5;
}

/// Where the debug wires of a chip go on the PROBE socket.
pub mod swd_line {
    pub const CLOCK: usize = 0;
    pub const DATA: usize = 1;
    /// Only needed to hold the chip in reset.
    pub const RESET: usize = 2;
}

/// The target supply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    Off,
    /// 1.8 V
    Low,
    /// 3.3 V
    High,
}

impl Level {
    fn from_u8(v: u8) -> Option<Self> {
        [Self::Off, Self::Low, Self::High].get(v as usize).copied()
    }

    /// The voltage it gives, mV.
    pub fn millivolts(self) -> u16 {
        match self {
            Self::Off => 0,
            Self::Low => 1_800,
            Self::High => 3_300,
        }
    }
}

/// Start a capture at an edge of one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trigger {
    pub line: u8,
    pub rising: bool,
}

/// Why the board refused or ended something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The circuit has its own voltage, so the supply stays off.
    HasVoltage,
    /// VT is too low for the lines to work.
    NoVoltage,
    /// VT is above what a flash chip takes.
    TooHigh,
    /// 3.3 V only after 1.8 V has been tried.
    LowFirst,
    /// The circuit took more than the supply gives.
    Overload,
    Busy,
    Invalid,
    /// No chip answers on the debug wires.
    NoTarget,
    /// The chip does not allow it, or nothing is at that address.
    Refused,
}

impl Why {
    const ALL: [Self; 9] = [
        Self::HasVoltage,
        Self::NoVoltage,
        Self::TooHigh,
        Self::LowFirst,
        Self::Overload,
        Self::Busy,
        Self::Invalid,
        Self::NoTarget,
        Self::Refused,
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Job {
    #[default]
    Idle,
    /// Waiting for the trigger or filling the memory.
    Capturing,
    /// Sending what was captured or read.
    Sending,
}

/// From the computer to the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Down {
    /// Asks for [`Up::Hello`].
    Hello,
    /// Nothing but a sign of life.
    Alive,
    Supply(Level),
    Capture {
        /// Index into [`RATES`].
        rate: u8,
        /// A multiple of 4, up to [`DEPTH`].
        samples: u32,
        trigger: Option<Trigger>,
    },
    /// Ends the job.
    Stop,
    /// Asks the chip on the FLASH socket for its three identity bytes.
    FlashId,
    /// Reads a part of it. The board has no message that writes or erases.
    FlashRead {
        from: u32,
        bytes: u32,
    },
    /// Restarts into the ROM's loader, for a new program.
    Loader,
    /// Looks for a chip on the debug wires. `reset` holds it in reset until
    /// [`Down::DebugFree`].
    DebugBegin {
        reset: bool,
    },
    /// Reads the chip's memory: a multiple of 4 bytes from a multiple of 4.
    DebugRead {
        from: u32,
        bytes: u32,
    },
    /// Writes one of the registers in [`crate::swd::allowed`].
    DebugWrite {
        at: u32,
        value: u32,
    },
    /// Ends the reset.
    DebugFree,
    /// The processor runs on without a debugger.
    DebugEnd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Measured on VT, mV.
    pub vt: u16,
    pub supply: Level,
    pub job: Job,
}

/// From the board to the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Up<'a> {
    Hello {
        version: u8,
        firmware: [u8; 3],
    },
    /// Ten times a second, except while data is sent.
    Status(Status),
    /// Part of a capture, one byte for each sample with line 0 lowest, or of
    /// the flash chip. `from` counts from the first byte asked for.
    Data {
        from: u32,
        bytes: &'a [u8],
    },
    /// All has been sent: how many bytes, and their CRC-32.
    Done {
        bytes: u32,
        crc: u32,
    },
    FlashId([u8; 3]),
    /// A chip answered on the debug wires: who its debug port and its memory
    /// access say they are.
    Target {
        port: u32,
        access: u32,
    },
    /// A debug register is written, or the reset has ended.
    Written,
    /// What was asked is not done, or a job or the supply was ended.
    No(Why),
}

fn finish(body: &mut [u8; BODY], n: usize, out: &mut [u8; WIRE]) -> usize {
    let crc = crc16(&body[..n]).to_le_bytes();
    body[n..n + 2].copy_from_slice(&crc);
    // Cannot fail: WIRE holds the longest body.
    let end = cobs_encode(&body[..n + 2], out).unwrap_or(0);
    out[end] = 0;
    end + 1
}

struct Put<'a> {
    body: &'a mut [u8; BODY],
    n: usize,
}

impl Put<'_> {
    fn add(&mut self, bytes: &[u8]) -> &mut Self {
        let room = BODY - 2 - self.n;
        let bytes = &bytes[..bytes.len().min(room)];
        self.body[self.n..self.n + bytes.len()].copy_from_slice(bytes);
        self.n += bytes.len();
        self
    }
}

fn u32_at(p: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(p.get(at..at + 4)?.try_into().ok()?))
}

impl Down {
    /// Encode with the delimiter. Returns the length in `out`.
    pub fn encode(self, out: &mut [u8; WIRE]) -> usize {
        let mut body = [0; BODY];
        let mut p = Put {
            body: &mut body,
            n: 0,
        };
        match self {
            Self::Hello => p.add(&[1]),
            Self::Alive => p.add(&[2]),
            Self::Supply(l) => p.add(&[3, l as u8]),
            Self::Capture {
                rate,
                samples,
                trigger,
            } => {
                let t = trigger.map_or([0xFF, 0], |t| [t.line, u8::from(t.rising)]);
                p.add(&[4, rate]).add(&samples.to_le_bytes()).add(&t)
            }
            Self::Stop => p.add(&[5]),
            Self::FlashId => p.add(&[6]),
            Self::FlashRead { from, bytes } => p
                .add(&[7])
                .add(&from.to_le_bytes())
                .add(&bytes.to_le_bytes()),
            Self::Loader => p.add(&[8]).add(&crate::update::LOADER_KEY),
            Self::DebugBegin { reset } => p.add(&[9, u8::from(reset)]),
            Self::DebugRead { from, bytes } => p
                .add(&[10])
                .add(&from.to_le_bytes())
                .add(&bytes.to_le_bytes()),
            Self::DebugWrite { at, value } => p
                .add(&[11])
                .add(&at.to_le_bytes())
                .add(&value.to_le_bytes()),
            Self::DebugFree => p.add(&[12]),
            Self::DebugEnd => p.add(&[13]),
        };
        let n = p.n;
        finish(&mut body, n, out)
    }

    pub fn decode(m: &[u8]) -> Option<Self> {
        let (&kind, p) = m.split_first()?;
        Some(match (kind, p.len()) {
            (1, 0) => Self::Hello,
            (2, 0) => Self::Alive,
            (3, 1) => Self::Supply(Level::from_u8(p[0])?),
            (4, 7) => Self::Capture {
                rate: p[0],
                samples: u32_at(p, 1)?,
                trigger: (p[5] != 0xFF).then_some(Trigger {
                    line: p[5],
                    rising: p[6] != 0,
                }),
            },
            (5, 0) => Self::Stop,
            (6, 0) => Self::FlashId,
            (7, 8) => Self::FlashRead {
                from: u32_at(p, 0)?,
                bytes: u32_at(p, 4)?,
            },
            (8, 4) if p == crate::update::LOADER_KEY => Self::Loader,
            (9, 1) => Self::DebugBegin { reset: p[0] != 0 },
            (10, 8) => Self::DebugRead {
                from: u32_at(p, 0)?,
                bytes: u32_at(p, 4)?,
            },
            (11, 8) => Self::DebugWrite {
                at: u32_at(p, 0)?,
                value: u32_at(p, 4)?,
            },
            (12, 0) => Self::DebugFree,
            (13, 0) => Self::DebugEnd,
            _ => return None,
        })
    }
}

impl<'a> Up<'a> {
    pub fn encode(&self, out: &mut [u8; WIRE]) -> usize {
        let mut body = [0; BODY];
        let mut p = Put {
            body: &mut body,
            n: 0,
        };
        match *self {
            Self::Hello { version, firmware } => p.add(&[1, version]).add(&firmware),
            Self::Status(s) => p
                .add(&[2])
                .add(&s.vt.to_le_bytes())
                .add(&[s.supply as u8, s.job as u8]),
            Self::Data { from, bytes } => p.add(&[3]).add(&from.to_le_bytes()).add(bytes),
            Self::Done { bytes, crc } => p
                .add(&[4])
                .add(&bytes.to_le_bytes())
                .add(&crc.to_le_bytes()),
            Self::FlashId(id) => p.add(&[5]).add(&id),
            Self::No(why) => p.add(&[6, why as u8]),
            Self::Target { port, access } => p
                .add(&[7])
                .add(&port.to_le_bytes())
                .add(&access.to_le_bytes()),
            Self::Written => p.add(&[8]),
        };
        let n = p.n;
        finish(&mut body, n, out)
    }

    pub fn decode(m: &'a [u8]) -> Option<Self> {
        let (&kind, p) = m.split_first()?;
        Some(match (kind, p.len()) {
            // Later versions may add to the end.
            (1, 4..) => Self::Hello {
                version: p[0],
                firmware: [p[1], p[2], p[3]],
            },
            (2, 4) => Self::Status(Status {
                vt: u16::from_le_bytes([p[0], p[1]]),
                supply: Level::from_u8(p[2])?,
                job: *[Job::Idle, Job::Capturing, Job::Sending].get(p[3] as usize)?,
            }),
            (3, 5..) => Self::Data {
                from: u32_at(p, 0)?,
                bytes: &p[4..],
            },
            (4, 8) => Self::Done {
                bytes: u32_at(p, 0)?,
                crc: u32_at(p, 4)?,
            },
            (5, 3) => Self::FlashId([p[0], p[1], p[2]]),
            (6, 1) => Self::No(*Why::ALL.get(p[0] as usize)?),
            (7, 8) => Self::Target {
                port: u32_at(p, 0)?,
                access: u32_at(p, 4)?,
            },
            (8, 0) => Self::Written,
            _ => return None,
        })
    }
}

/// Finds the messages in a stream of bytes. What is damaged is left out and
/// counted.
pub struct Splitter {
    raw: [u8; WIRE],
    n: usize,
    /// The message is longer than any can be: skip to its end.
    long: bool,
    pub damaged: u32,
}

impl Default for Splitter {
    fn default() -> Self {
        Self {
            raw: [0; WIRE],
            n: 0,
            long: false,
            damaged: 0,
        }
    }
}

impl Splitter {
    /// `each` gets the kind and payload, for [`Down::decode`] or
    /// [`Up::decode`].
    pub fn push(&mut self, bytes: &[u8], mut each: impl FnMut(&[u8])) {
        for &b in bytes {
            if b != 0 {
                match self.raw.get_mut(self.n) {
                    Some(place) => *place = b,
                    None => self.long = true,
                }
                self.n = (self.n + 1).min(WIRE);
                continue;
            }
            let (n, long) = (self.n, self.long);
            (self.n, self.long) = (0, false);
            if n == 0 {
                continue;
            }
            let mut body = [0; WIRE];
            let good = (!long)
                .then(|| cobs_decode(&self.raw[..n], &mut body).ok())
                .flatten()
                .filter(|n| *n >= 3)
                .filter(|n| crc16(&body[..n - 2]).to_le_bytes() == body[n - 2..*n]);
            match good {
                Some(n) => each(&body[..n - 2]),
                None => self.damaged = self.damaged.wrapping_add(1),
            }
        }
    }
}

/// Above this the circuit counts as having a voltage of its own, mV.
pub const OWN_VOLTAGE: u16 = 300;
/// The translators work from here, mV.
pub const LEAST: u16 = 1_650;
/// SPI flash chips take 3.6 V. The rest is for the measuring error, mV.
pub const FLASH_MOST: u16 = 3_700;
/// The supply needs this long to charge the circuit's capacitors.
const SETTLE_US: u64 = 100_000;

/// Decides what the board may do to the circuit under test.
#[derive(Clone, Copy, Debug, Default)]
pub struct Guard {
    level: Level,
    since: u64,
    heard: u64,
}

impl Guard {
    /// What the supply has to be now.
    pub fn level(&self) -> Level {
        self.level
    }

    /// The computer said something.
    pub fn heard(&mut self, now: u64) {
        self.heard = now;
    }

    /// It has fallen silent: end the job and let go of every line.
    pub fn alone(&self, now: u64) -> bool {
        now.saturating_sub(self.heard) > SILENCE_US
    }

    pub fn supply(&mut self, want: Level, vt: u16, now: u64) -> Result<(), Why> {
        match (self.level, want) {
            (_, Level::Off) => {}
            (Level::Off, _) if vt > OWN_VOLTAGE => return Err(Why::HasVoltage),
            (Level::Off, Level::High) => return Err(Why::LowFirst),
            _ => {}
        }
        if self.level != want {
            (self.level, self.since) = (want, now);
        }
        Ok(())
    }

    /// Call often. Switches the supply off when the circuit takes too much
    /// or the computer is gone, and says so once.
    pub fn tick(&mut self, vt: u16, now: u64) -> Option<Why> {
        if self.level == Level::Off {
            return None;
        }
        let settled = now.saturating_sub(self.since) > SETTLE_US;
        let short = u32::from(vt) * 10 < u32::from(self.level.millivolts()) * 9;
        if self.alone(now) || (settled && short) {
            let alone = self.alone(now);
            self.level = Level::Off;
            return (!alone).then_some(Why::Overload);
        }
        None
    }

    /// May the lines be listened to?
    pub fn listen(vt: u16) -> Result<(), Why> {
        if vt < LEAST {
            return Err(Why::NoVoltage);
        }
        Ok(())
    }

    /// May the flash chip's lines be driven?
    pub fn drive(vt: u16) -> Result<(), Why> {
        Self::listen(vt)?;
        if vt > FLASH_MOST {
            return Err(Why::TooHigh);
        }
        Ok(())
    }
}

/// Is this a capture the board can do?
pub fn capture(rate: u8, samples: u32, trigger: Option<Trigger>) -> Result<(), Why> {
    let good = usize::from(rate) < RATES.len()
        && (4..=DEPTH).contains(&samples)
        && samples.is_multiple_of(4)
        && trigger.is_none_or(|t| usize::from(t.line) < LINES);
    good.then_some(()).ok_or(Why::Invalid)
}

/// Is this a part of a chip's memory that can be read at once?
pub fn debug_read(from: u32, bytes: u32) -> Result<(), Why> {
    let good = bytes > 0
        && from.is_multiple_of(4)
        && bytes.is_multiple_of(4)
        && from.checked_add(bytes - 1).is_some();
    good.then_some(()).ok_or(Why::Invalid)
}

impl From<crate::swd::Fault> for Why {
    fn from(f: crate::swd::Fault) -> Self {
        match f {
            crate::swd::Fault::Refused => Self::Refused,
            _ => Self::NoTarget,
        }
    }
}

/// The command that reads a flash chip from `from`, and its length: 0x03
/// with three address bytes, or 0x13 with four beyond 16 MB.
pub fn read_command(from: u32) -> ([u8; 5], usize) {
    let a = from.to_be_bytes();
    if from < 1 << 24 {
        ([0x03, a[1], a[2], a[3], 0], 4)
    } else {
        ([0x13, a[0], a[1], a[2], a[3]], 5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(wire: &[u8]) -> Vec<Vec<u8>> {
        let mut s = Splitter::default();
        let mut out = Vec::new();
        s.push(wire, |m| out.push(m.to_vec()));
        assert_eq!(s.damaged, 0);
        out
    }

    #[test]
    fn every_message_arrives_as_it_was_sent() {
        let mut out = [0; WIRE];
        for d in [
            Down::Hello,
            Down::Alive,
            Down::Supply(Level::High),
            Down::Capture {
                rate: 6,
                samples: DEPTH,
                trigger: Some(Trigger {
                    line: 7,
                    rising: true,
                }),
            },
            Down::Capture {
                rate: 0,
                samples: 4,
                trigger: None,
            },
            Down::Stop,
            Down::FlashId,
            Down::FlashRead {
                from: 0x0100_0000,
                bytes: 4096,
            },
            Down::Loader,
            Down::DebugBegin { reset: true },
            Down::DebugRead {
                from: 0x0800_0000,
                bytes: 1024,
            },
            Down::DebugWrite {
                at: 0xE000_EDF0,
                value: 0xA05F_0003,
            },
            Down::DebugFree,
            Down::DebugEnd,
        ] {
            let n = d.encode(&mut out);
            assert_eq!(Down::decode(&through(&out[..n])[0]), Some(d));
        }
        let full = [0u8; DATA];
        for u in [
            Up::Hello {
                version: VERSION,
                firmware: [0, 1, 2],
            },
            Up::Status(Status {
                vt: 3_301,
                supply: Level::Low,
                job: Job::Sending,
            }),
            Up::Data {
                from: 77,
                bytes: &full,
            },
            Up::Data {
                from: 0,
                bytes: &[0xFF; DATA],
            },
            Up::Done {
                bytes: 9,
                crc: 0xCBF4_3926,
            },
            Up::FlashId([0xEF, 0x40, 0x18]),
            Up::Target {
                port: 0x1BA0_1477,
                access: 0x1477_0011,
            },
            Up::Written,
        ] {
            let n = u.encode(&mut out);
            assert_eq!(Up::decode(&through(&out[..n])[0]), Some(u));
        }
        for w in Why::ALL {
            let n = Up::No(w).encode(&mut out);
            assert_eq!(Up::decode(&through(&out[..n])[0]), Some(Up::No(w)));
        }
    }

    #[test]
    fn damage_is_counted_and_the_next_message_survives() {
        let mut out = [0; WIRE];
        let n = Down::FlashId.encode(&mut out);
        let good = &out[..n];
        for at in 0..n - 1 {
            let mut wire = good.to_vec();
            wire[at] ^= 0x20;
            wire.extend_from_slice(good);
            let mut s = Splitter::default();
            let mut seen = Vec::new();
            s.push(&wire, |m| seen.push(Down::decode(m)));
            assert_eq!(seen.last(), Some(&Some(Down::FlashId)), "byte {at}");
            assert!(s.damaged > 0, "byte {at}");
        }
        let mut wire = vec![7; 5_000];
        wire.push(0);
        wire.extend_from_slice(good);
        let mut s = Splitter::default();
        let mut seen = 0;
        s.push(&wire, |_| seen += 1);
        assert_eq!((seen, s.damaged), (1, 1), "endless rubbish");
    }

    #[test]
    fn the_supply_stays_off_on_a_circuit_with_its_own_voltage() {
        let mut g = Guard::default();
        assert_eq!(g.supply(Level::Low, 301, 0), Err(Why::HasVoltage));
        assert_eq!(g.supply(Level::High, 0, 0), Err(Why::LowFirst));
        assert_eq!(g.level(), Level::Off);
        assert_eq!(g.supply(Level::Low, 20, 0), Ok(()));
        // Now the voltage on VT is its own.
        assert_eq!(g.supply(Level::High, 1_800, 200_000), Ok(()));
        assert_eq!(g.supply(Level::Off, 3_300, 300_000), Ok(()));
        assert_eq!(g.supply(Level::Low, 3_000, 300_001), Err(Why::HasVoltage));
    }

    #[test]
    fn too_much_current_or_silence_takes_the_supply_away() {
        let mut g = Guard::default();
        g.heard(0);
        g.supply(Level::Low, 0, 0).unwrap();
        assert_eq!(g.tick(200, 50_000), None, "still charging");
        assert_eq!(g.tick(1_790, 150_000), None);
        assert_eq!(g.tick(1_500, 200_000), Some(Why::Overload));
        assert_eq!((g.level(), g.tick(0, 210_000)), (Level::Off, None), "once");
        g.supply(Level::Low, 0, 300_000).unwrap();
        assert_eq!(g.tick(1_800, 1_000_000), None);
        assert_eq!(g.tick(1_800, 1_000_001 + SILENCE_US), None);
        assert_eq!(g.level(), Level::Off, "nobody is there to tell");
    }

    #[test]
    fn lines_work_only_within_their_voltages() {
        assert_eq!(Guard::listen(1_649), Err(Why::NoVoltage));
        assert_eq!(Guard::listen(5_000), Ok(()));
        assert_eq!(Guard::drive(5_000), Err(Why::TooHigh));
        assert_eq!(Guard::drive(3_300), Ok(()));
        assert_eq!(Guard::drive(0), Err(Why::NoVoltage));
    }

    #[test]
    fn impossible_captures_are_refused() {
        let t = |line| {
            Some(Trigger {
                line,
                rising: false,
            })
        };
        assert_eq!(capture(6, DEPTH, t(7)), Ok(()));
        for (r, n, t) in [
            (7, 4, None),
            (0, 0, None),
            (0, 6, None),
            (0, DEPTH + 4, None),
            (0, 4, t(8)),
        ] {
            assert_eq!(capture(r, n, t), Err(Why::Invalid));
        }
        for r in RATES {
            assert!(125_000_000u32.is_multiple_of(r) && 125_000_000 / r <= 65_535);
        }
    }

    #[test]
    fn memory_is_read_in_whole_words() {
        assert_eq!(debug_read(0x0800_0000, 65_536), Ok(()));
        assert_eq!(debug_read(0xFFFF_FFFC, 4), Ok(()));
        for (from, n) in [(2, 4), (0, 0), (0, 6), (0xFFFF_FFFC, 8)] {
            assert_eq!(debug_read(from, n), Err(Why::Invalid));
        }
    }

    #[test]
    fn large_chips_get_four_address_bytes() {
        assert_eq!(read_command(0x12_3456), ([3, 0x12, 0x34, 0x56, 0], 4));
        assert_eq!(read_command(0x0100_0000), ([0x13, 1, 0, 0, 0], 5));
    }
}
