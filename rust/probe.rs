//! The computer's side of the probe board, and a simulated board behind it.
//! Neither opens a port: bytes go in and come out.
use crate::cortex::SimChip;
use crate::flash;
use crate::logic::{self, Capture};
use crate::protocol::update::crc32;
pub use mv_deck_protocol::probe::*;
use mv_deck_protocol::swd::{Swd, Wire};

/// A memory is read in parts, so that a damaged one can be repeated.
const PART: u32 = 64 * 1024;
const TRIES: u8 = 3;
/// Between two signs of life, ms.
const ALIVE_MS: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Hello([u8; 3]),
    /// The board speaks another version.
    Foreign(u8),
    Captured(Capture),
    FlashId([u8; 3]),
    /// All that was asked for has been read from the flash chip.
    Read(Vec<u8>),
    /// A chip answered on the debug wires, with the number of its port.
    Target(u32),
    /// Its register is written, or its reset has ended.
    Written,
    /// All that was asked for has been read from its memory.
    Memory(Vec<u8>),
    No(Why),
    /// Data was lost on the way, again and again.
    Broken,
}

#[derive(Debug, Default)]
enum Task {
    #[default]
    None,
    Capture {
        rate: u8,
        want: u32,
        data: Vec<u8>,
        hole: bool,
    },
    Read {
        /// Of the chip on the debug wires, from here, and not of the flash chip.
        debug: Option<u32>,
        all: u32,
        whole: Vec<u8>,
        part: Vec<u8>,
        hole: bool,
        tries: u8,
    },
}

#[derive(Default)]
pub struct Client {
    split: Splitter,
    out: Vec<u8>,
    pub status: Option<Status>,
    task: Task,
    alive: Option<u64>,
    /// Marks what it receives as invented.
    pub example: bool,
}

impl Client {
    fn send(&mut self, d: Down) {
        let mut wire = [0; WIRE];
        let n = d.encode(&mut wire);
        self.out.extend_from_slice(&wire[..n]);
    }

    /// Bytes to write to the board. Call often.
    pub fn outgoing(&mut self, now_ms: u64) -> Vec<u8> {
        if self.alive.is_none() {
            self.send(Down::Hello);
        }
        if self
            .alive
            .is_none_or(|t| now_ms.saturating_sub(t) >= ALIVE_MS)
        {
            self.alive = Some(now_ms);
            self.send(Down::Alive);
        }
        std::mem::take(&mut self.out)
    }

    pub fn supply(&mut self, level: Level) {
        self.send(Down::Supply(level));
    }

    pub fn stop(&mut self) {
        self.task = Task::None;
        self.send(Down::Stop);
    }

    pub fn capture(&mut self, rate: u8, samples: u32, trigger: Option<Trigger>) {
        self.task = Task::Capture {
            rate,
            want: samples,
            data: Vec::new(),
            hole: false,
        };
        self.send(Down::Capture {
            rate,
            samples,
            trigger,
        });
    }

    pub fn identify(&mut self) {
        self.send(Down::FlashId);
    }

    /// Read the chip from its first byte.
    pub fn read(&mut self, bytes: u32) {
        self.fetch(None, bytes);
    }

    pub fn attach(&mut self, reset: bool) {
        self.send(Down::DebugBegin { reset });
    }

    pub fn let_go(&mut self) {
        self.task = Task::None;
        self.send(Down::DebugEnd);
    }

    pub fn end_reset(&mut self) {
        self.send(Down::DebugFree);
    }

    pub fn write_register(&mut self, at: u32, value: u32) {
        self.send(Down::DebugWrite { at, value });
    }

    /// Read the memory of the chip on the debug wires.
    pub fn read_memory(&mut self, from: u32, bytes: u32) {
        self.fetch(Some(from), bytes);
    }

    fn fetch(&mut self, debug: Option<u32>, bytes: u32) {
        self.task = Task::Read {
            debug,
            all: bytes,
            whole: Vec::new(),
            part: Vec::new(),
            hole: false,
            tries: 0,
        };
        self.next_part();
    }

    fn next_part(&mut self) {
        if let Task::Read {
            debug, all, whole, ..
        } = &self.task
        {
            let from = whole.len() as u32;
            let bytes = PART.min(all - from);
            self.send(match debug {
                None => Down::FlashRead { from, bytes },
                Some(base) => Down::DebugRead {
                    from: base.wrapping_add(from),
                    bytes,
                },
            });
        }
    }

    pub fn busy(&self) -> bool {
        !matches!(self.task, Task::None)
    }

    /// Bytes received and wanted, once the first have come.
    pub fn progress(&self) -> Option<(u32, u32)> {
        match &self.task {
            Task::None => None,
            Task::Capture { data, want, .. } => {
                (!data.is_empty()).then_some((data.len() as u32, *want))
            }
            Task::Read {
                all, whole, part, ..
            } => Some(((whole.len() + part.len()) as u32, *all)),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Event> {
        let mut out = Vec::new();
        let mut split = std::mem::take(&mut self.split);
        split.push(bytes, |m| {
            if let Some(up) = Up::decode(m) {
                out.extend(self.heard(up));
            }
        });
        self.split = split;
        out
    }

    fn heard(&mut self, up: Up<'_>) -> Option<Event> {
        match up {
            Up::Hello { version, firmware } if version == VERSION => Some(Event::Hello(firmware)),
            Up::Hello { version, .. } => Some(Event::Foreign(version)),
            Up::Status(s) => {
                self.status = Some(s);
                None
            }
            Up::FlashId(id) => Some(Event::FlashId(id)),
            Up::Target { port, .. } => Some(Event::Target(port)),
            Up::Written => Some(Event::Written),
            Up::No(why) => {
                self.task = Task::None;
                Some(Event::No(why))
            }
            Up::Data { from, bytes } => {
                let (want, to, hole) = match &mut self.task {
                    Task::None => return None,
                    Task::Capture {
                        data, want, hole, ..
                    } => (*want as usize, data, hole),
                    Task::Read { part, hole, .. } => (PART as usize, part, hole),
                };
                if from as usize == to.len() && to.len() + bytes.len() <= want {
                    to.extend_from_slice(bytes);
                } else {
                    *hole = true;
                }
                None
            }
            Up::Done { bytes, crc } => self.done(bytes, crc),
        }
    }

    fn done(&mut self, bytes: u32, crc: u32) -> Option<Event> {
        let whole = |d: &[u8], hole: bool| !hole && d.len() as u32 == bytes && crc32(0, d) == crc;
        match std::mem::take(&mut self.task) {
            Task::None => None,
            Task::Capture {
                rate, data, hole, ..
            } => Some(if whole(&data, hole) {
                Event::Captured(Capture {
                    rate: RATES[usize::from(rate)],
                    samples: data,
                    example: self.example,
                })
            } else {
                Event::Broken
            }),
            Task::Read {
                debug,
                all,
                whole: mut have,
                part,
                hole,
                tries,
            } => {
                let good = whole(&part, hole) && !part.is_empty();
                if good {
                    have.extend_from_slice(&part);
                } else if tries + 1 == TRIES {
                    return Some(Event::Broken);
                }
                if have.len() as u32 >= all {
                    return Some(match debug {
                        None => Event::Read(have),
                        Some(_) => Event::Memory(have),
                    });
                }
                self.task = Task::Read {
                    debug,
                    all,
                    whole: have,
                    part: Vec::new(),
                    hole: false,
                    tries: if good { 0 } else { tries + 1 },
                };
                self.next_part();
                None
            }
        }
    }
}

/// A board that is not there. With the lines on a working circuit it sees
/// [`logic::example`]; with the clip on a loose chip, [`flash::example`].
pub struct Sim {
    split: Splitter,
    guard: Guard,
    /// The clip is on a chip without a supply, else a circuit with 3.3 V.
    clip: bool,
    chip: Vec<u8>,
    id: [u8; 3],
    /// The processor of the invented circuit.
    target: Swd<SimChip>,
    debugging: bool,
    job: Option<(Vec<u8>, usize)>,
    told: u64,
    out: Vec<u8>,
}

/// Bytes sent for each millisecond, about what USB carries.
const SIM_SPEED: u64 = 800;

impl Default for Sim {
    fn default() -> Self {
        let (chip, data) = flash::example();
        Self {
            split: Splitter::default(),
            guard: Guard::default(),
            clip: false,
            chip: data,
            id: chip.id,
            target: Swd::new(SimChip::default()),
            debugging: false,
            job: None,
            told: 0,
            out: Vec::new(),
        }
    }
}

impl Sim {
    /// Move from the circuit to the chip, or back.
    pub fn clip(&mut self, on: bool) {
        if self.clip != on {
            self.clip = on;
            self.guard = Guard::default();
            self.job = None;
            self.release();
        }
    }

    fn vt(&self) -> u16 {
        if self.clip {
            self.guard.level().millivolts()
        } else {
            3_300
        }
    }

    fn say(&mut self, up: Up<'_>) {
        let mut wire = [0; WIRE];
        let n = up.encode(&mut wire);
        self.out.extend_from_slice(&wire[..n]);
    }

    fn release(&mut self) {
        if self.debugging {
            self.target.end();
            self.debugging = false;
        }
    }

    /// The invented chip is one for 3.3 V: at 1.8 V it stays silent.
    fn answers(&self) -> bool {
        self.clip && self.vt() > 2_700
    }

    fn obey(&mut self, d: Down, now_us: u64) -> Result<(), Why> {
        self.guard.heard(now_us);
        let vt = self.vt();
        let busy = self.job.is_some();
        match d {
            Down::Hello => {
                let firmware = [0, 0, 0];
                self.say(Up::Hello {
                    version: VERSION,
                    firmware,
                });
            }
            Down::Alive | Down::Loader => {}
            Down::Stop => self.job = None,
            Down::DebugEnd => self.release(),
            Down::Supply(l) => self.guard.supply(l, vt, now_us)?,
            _ if busy => return Err(Why::Busy),
            Down::Capture {
                rate,
                samples,
                trigger,
            } => {
                capture(rate, samples, trigger)?;
                Guard::listen(vt)?;
                self.job = Some((invented(rate, samples), 0));
            }
            Down::DebugBegin { reset } => {
                Guard::listen(vt)?;
                // Nothing is wired to the clip but the flash chip.
                if self.clip {
                    return Err(Why::NoTarget);
                }
                let [port, access] = self.target.begin(reset)?;
                self.debugging = true;
                self.say(Up::Target { port, access });
            }
            Down::DebugFree if self.debugging => {
                self.target.wire.reset(false);
                self.say(Up::Written);
            }
            Down::DebugWrite { at, value } if self.debugging => {
                self.target.write(at, value)?;
                self.say(Up::Written);
            }
            Down::DebugRead { from, bytes } if self.debugging => {
                debug_read(from, bytes)?;
                let mut words = vec![0; bytes as usize / 4];
                self.target.read(from, &mut words)?;
                let data = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                self.job = Some((data, 0));
            }
            Down::DebugFree | Down::DebugWrite { .. } | Down::DebugRead { .. } => {
                return Err(Why::NoTarget);
            }
            Down::FlashId => {
                Guard::drive(vt)?;
                let id = if self.answers() { self.id } else { [0xFF; 3] };
                self.say(Up::FlashId(id));
            }
            Down::FlashRead { from, bytes } => {
                Guard::drive(vt)?;
                let on = self.answers();
                let byte = |i: usize| self.chip[i % self.chip.len()];
                let data =
                    (0..bytes as usize).map(|i| if on { byte(from as usize + i) } else { 0xFF });
                self.job = Some((data.collect(), 0));
            }
        }
        Ok(())
    }

    /// What the computer sent, and `ms` since the last call. Returns what
    /// the board sends.
    pub fn step(&mut self, bytes: &[u8], now_us: u64, ms: u64) -> Vec<u8> {
        let mut asked = Vec::new();
        self.split.push(bytes, |m| asked.extend(Down::decode(m)));
        for d in asked {
            if let Err(why) = self.obey(d, now_us) {
                self.say(Up::No(why));
            }
        }
        if let Some(why) = self.guard.tick(self.vt(), now_us) {
            self.job = None;
            self.say(Up::No(why));
        }
        if self.guard.alone(now_us) {
            self.job = None;
            self.release();
        }
        if let Some((data, mut at)) = self.job.take() {
            let to = data.len().min(at + (SIM_SPEED * ms.max(1)) as usize);
            while at < to {
                let end = data.len().min(at + DATA);
                self.say(Up::Data {
                    from: at as u32,
                    bytes: &data[at..end],
                });
                at = end;
            }
            if at == data.len() {
                self.say(Up::Done {
                    bytes: at as u32,
                    crc: crc32(0, &data),
                });
            } else {
                self.job = Some((data, at));
            }
        } else if now_us.saturating_sub(self.told) >= 100_000 {
            self.told = now_us;
            self.say(Up::Status(Status {
                vt: self.vt(),
                supply: self.guard.level(),
                job: Job::Idle,
            }));
        }
        std::mem::take(&mut self.out)
    }
}

/// The example at another rate, again and again until the memory is full.
fn invented(rate: u8, samples: u32) -> Vec<u8> {
    let c = logic::example();
    let (have, want) = (u64::from(c.rate), u64::from(RATES[usize::from(rate)]));
    (0..u64::from(samples))
        .map(|i| c.samples[(i * have / want) as usize % c.samples.len()])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both sides for a while. `spoil` may change what the board sends.
    fn run(
        c: &mut Client,
        s: &mut Sim,
        ms: &mut u64,
        spoil: &mut dyn FnMut(&mut Vec<u8>),
    ) -> Vec<Event> {
        let mut out = Vec::new();
        for _ in 0..400 {
            *ms += 10;
            let down = c.outgoing(*ms);
            let mut up = s.step(&down, *ms * 1_000, 10);
            spoil(&mut up);
            // In pieces, as a port gives them.
            for part in up.chunks(61) {
                out.extend(c.push(part));
            }
        }
        out
    }

    #[test]
    fn a_capture_arrives_whole_and_is_understood() {
        let (mut c, mut s, mut ms) = (Client::default(), Sim::default(), 0);
        c.example = true;
        c.capture(4, 8_192, None);
        let events = run(&mut c, &mut s, &mut ms, &mut |_| {});
        assert_eq!(events[0], Event::Hello([0, 0, 0]));
        let Event::Captured(got) = &events[1] else {
            panic!("{events:?}");
        };
        assert_eq!(
            (got.rate, got.samples.len(), got.example),
            (1_000_000, 8_192, true)
        );
        assert_eq!(logic::understand(got, None).len(), 3);
        assert!(!c.busy());
        assert_eq!(c.status.unwrap().vt, 3_300);
    }

    #[test]
    fn a_loose_chip_is_fed_carefully_and_read_whole() {
        let (mut c, mut s, mut ms) = (Client::default(), Sim::default(), 0);
        s.clip(true);
        let mut ask = |f: &dyn Fn(&mut Client)| {
            f(&mut c);
            run(&mut c, &mut s, &mut ms, &mut |_| {})
        };
        assert!(ask(&|c| c.identify()).contains(&Event::No(Why::NoVoltage)));
        assert_eq!(ask(&|c| c.supply(Level::High)), [Event::No(Why::LowFirst)]);
        assert!(ask(&|c| c.supply(Level::Low)).is_empty());
        assert_eq!(ask(&|c| c.identify()), [Event::FlashId([0xFF; 3])]);
        assert!(ask(&|c| c.supply(Level::High)).is_empty());
        assert_eq!(ask(&|c| c.identify()), [Event::FlashId([0xEF, 0x40, 0x14])]);
        let read = ask(&|c| c.read(1 << 20));
        assert_eq!(read, [Event::Read(flash::example().1)]);
    }

    #[test]
    fn damaged_parts_are_read_again_and_a_bad_cable_is_told() {
        let fed = || {
            let mut s = Sim::default();
            s.clip(true);
            let mut c = Client::default();
            c.supply(Level::Low);
            let mut ms = 0;
            run(&mut c, &mut s, &mut ms, &mut |_| {});
            c.supply(Level::High);
            run(&mut c, &mut s, &mut ms, &mut |_| {});
            (c, s, ms)
        };
        let (mut c, mut s, mut ms) = fed();
        c.read(200_000);
        let mut n = 0;
        let events = run(&mut c, &mut s, &mut ms, &mut |up| {
            n += 1;
            if n % 9 == 0 && up.len() > 500 {
                up[300] ^= 1;
            }
        });
        assert_eq!(
            events,
            [Event::Read(flash::example().1[..200_000].to_vec())]
        );
        let (mut c, mut s, mut ms) = fed();
        c.read(200_000);
        let events = run(&mut c, &mut s, &mut ms, &mut |up| {
            if up.len() > 500 {
                up[300] ^= 1;
            }
        });
        assert_eq!(events, [Event::Broken]);
        assert!(!c.busy());
    }

    #[test]
    fn a_processor_is_read_and_runs_on_when_nobody_is_there() {
        let (mut c, mut s, mut ms) = (Client::default(), Sim::default(), 0);
        let mut ask = |s: &mut Sim, f: &dyn Fn(&mut Client)| {
            f(&mut c);
            let mut e = run(&mut c, s, &mut ms, &mut |_| {});
            e.retain(|e| !matches!(e, Event::Hello(_)));
            e
        };
        let none = [Event::No(Why::NoTarget)];
        assert_eq!(ask(&mut s, &|c| c.read_memory(0, 4)), none, "not attached");
        assert_eq!(
            ask(&mut s, &|c| c.attach(false)),
            [Event::Target(0x1BA0_1477)]
        );
        let read = ask(&mut s, &|c| c.read_memory(0x0800_0000, 64 * 1024));
        assert_eq!(read, [Event::Memory(s.target.wire.flash.clone())]);
        let no = [Event::No(Why::Refused)];
        assert_eq!(ask(&mut s, &|c| c.write_register(0x0800_0000, 0)), no);
        let halt = |c: &mut Client| c.write_register(0xE000_EDF0, 0xA05F_0003);
        assert_eq!(ask(&mut s, &halt), [Event::Written]);
        assert!(!s.target.wire.running());
        s.step(&[], u64::MAX / 2, 10);
        assert!(
            s.target.wire.running(),
            "a debugger that is gone lets it run"
        );
    }

    #[test]
    fn a_silent_computer_leaves_the_chip_without_supply() {
        let (mut c, mut s, mut ms) = (Client::default(), Sim::default(), 0);
        s.clip(true);
        c.supply(Level::Low);
        run(&mut c, &mut s, &mut ms, &mut |_| {});
        assert_eq!(s.vt(), 1_800);
        s.step(&[], (ms + 1_400) * 1_000, 10);
        assert_eq!(s.vt(), 0);
    }

    #[test]
    fn the_board_that_speaks_another_version_is_named() {
        let mut wire = [0; WIRE];
        let up = Up::Hello {
            version: 9,
            firmware: [1, 0, 0],
        };
        let n = up.encode(&mut wire);
        assert_eq!(Client::default().push(&wire[..n]), [Event::Foreign(9)]);
    }
}
