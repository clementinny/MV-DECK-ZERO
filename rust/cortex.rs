//! What a debugger does with an Arm Cortex-M chip: find out what it is, stop
//! it, step it, look at its registers and its memory. Everything goes through
//! reading memory and writing the few registers of
//! [`allowed`](mv_deck_protocol::swd::allowed).
use mv_deck_protocol::swd::{core, Wire};
use std::collections::VecDeque;

pub const REGISTERS: [&str; 17] = [
    "R0", "R1", "R2", "R3", "R4", "R5", "R6", "R7", "R8", "R9", "R10", "R11", "R12", "SP", "LR",
    "PC", "xPSR",
];
pub const SP: usize = 13;
pub const PC: usize = 15;

const ENABLE: u32 = 1;
const HALT: u32 = 1 << 1;
const STEP: u32 = 1 << 2;
/// Interrupts wait while single steps are made.
const MASK: u32 = 1 << 3;
/// Of DHCSR when it is read.
const REGISTER_READY: u32 = 1 << 16;
const HALTED: u32 = 1 << 17;
const LOCKED_UP: u32 = 1 << 19;
const RESET_AT_ENTRY: u32 = 1;

/// The processor, from CPUID.
pub fn processor(cpuid: u32) -> Option<&'static str> {
    // Arm's own designs only.
    if cpuid >> 24 != 0x41 {
        return None;
    }
    Some(match cpuid >> 4 & 0xFFF {
        0xC20 => "Cortex-M0",
        0xC60 => "Cortex-M0+",
        0xC21 => "Cortex-M1",
        0xC23 => "Cortex-M3",
        0xC24 => "Cortex-M4",
        0xC27 => "Cortex-M7",
        0xD20 => "Cortex-M23",
        0xD21 => "Cortex-M33",
        0xD22 => "Cortex-M55",
        _ => return None,
    })
}

/// Chips that can be told by a number of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chip {
    pub name: &'static str,
    /// Where its program begins, and how large it is, when it says so.
    pub flash: u32,
    pub kilobytes: Option<u32>,
}

/// Places where makers keep such a number.
const STM32_OLD: u32 = 0xE004_2000;
const STM32_NEW: u32 = 0x4001_5800;
const NRF: u32 = 0x1000_0100;

fn stm32(id: u32) -> Option<(&'static str, Option<u32>)> {
    // The name, and where the size of its flash stands.
    Some(match id & 0xFFF {
        0x410 => ("STM32F103 or a copy", Some(0x1FFF_F7E0)),
        0x412 => ("STM32F1, low density", Some(0x1FFF_F7E0)),
        0x414 => ("STM32F1, high density", Some(0x1FFF_F7E0)),
        0x418 => ("STM32F105, F107", Some(0x1FFF_F7E0)),
        0x411 => ("STM32F2", Some(0x1FFF_7A22)),
        0x413 => ("STM32F405, F407", Some(0x1FFF_7A22)),
        0x419 => ("STM32F42x, F43x", Some(0x1FFF_7A22)),
        0x423 | 0x433 => ("STM32F401", Some(0x1FFF_7A22)),
        0x431 => ("STM32F411", Some(0x1FFF_7A22)),
        0x440 | 0x442 | 0x444 | 0x445 | 0x448 => ("STM32F0", Some(0x1FFF_F7CC)),
        0x415 | 0x435 | 0x461 | 0x462 | 0x464 => ("STM32L4", Some(0x1FFF_75E0)),
        0x460 | 0x466 | 0x467 | 0x456 => ("STM32G0", Some(0x1FFF_75E0)),
        0x450 => ("STM32H7", None),
        _ => return None,
    })
}

/// What is known of the chip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub port: u32,
    pub cpuid: u32,
    pub chip: Option<Chip>,
}

impl Target {
    pub fn name(&self) -> &'static str {
        match self.chip {
            Some(c) => c.name,
            None => processor(self.cpuid).unwrap_or("Arm processor"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Running,
    Halted,
    /// It failed inside its own fault handler.
    LockedUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Want {
    Cpuid,
    /// The maker's number at this place.
    Number(u32),
    /// Kilobytes of flash, in the upper half of the word or the lower.
    Size(bool),
    State,
    /// A register, once DHCSR says it is ready.
    Ready(usize),
    Register(usize),
    Memory(u32),
}

/// Asked of the board, one after the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Read {
        from: u32,
        bytes: u32,
    },
    Write {
        at: u32,
        value: u32,
    },
    /// Lets the chip out of the reset it was held in.
    Free,
}

/// A chip on the debug wires. It is told what to ask and gets the answers.
#[derive(Clone, Debug, Default)]
pub struct Session {
    todo: VecDeque<(Step, Option<Want>)>,
    now: Option<(Step, Option<Want>)>,
    pub target: Target,
    pub state: State,
    pub registers: Option<[u32; 17]>,
    filling: [u32; 17],
    tries: u8,
    /// The last memory looked at.
    pub memory: Option<(u32, Vec<u8>)>,
    /// The last thing that was refused, by its address.
    pub refused: Option<u32>,
}

impl Session {
    /// The board has found a chip. `held`: in reset, to stop it at its first
    /// instruction.
    pub fn new(port: u32, held: bool) -> Self {
        let mut s = Self {
            target: Target {
                port,
                ..Target::default()
            },
            ..Self::default()
        };
        if held {
            s.write(core::DHCSR, core::KEY | ENABLE);
            s.write(core::DEMCR, RESET_AT_ENTRY);
            s.add(Step::Free, None);
            s.write(core::DEMCR, 0);
        }
        s.read(core::CPUID, 4, Want::Cpuid);
        for at in [STM32_OLD, STM32_NEW, NRF] {
            s.read(at, 4, Want::Number(at));
        }
        s.look();
        s
    }

    fn add(&mut self, s: Step, w: Option<Want>) {
        self.todo.push_back((s, w));
    }

    fn read(&mut self, from: u32, bytes: u32, w: Want) {
        self.add(Step::Read { from, bytes }, Some(w));
    }

    fn write(&mut self, at: u32, value: u32) {
        self.add(Step::Write { at, value }, None);
    }

    /// What to ask the board now, if it is free.
    pub fn step(&mut self) -> Option<Step> {
        if self.now.is_some() {
            return None;
        }
        self.now = self.todo.pop_front();
        self.now.map(|n| n.0)
    }

    pub fn busy(&self) -> bool {
        self.now.is_some() || !self.todo.is_empty()
    }

    /// Ask whether it runs.
    pub fn look(&mut self) {
        self.read(core::DHCSR, 4, Want::State);
    }

    pub fn halt(&mut self) {
        self.write(core::DHCSR, core::KEY | ENABLE | HALT);
        self.look();
    }

    pub fn go(&mut self) {
        // The mask may change only while the processor stands.
        self.write(core::DHCSR, core::KEY | ENABLE | HALT);
        self.write(core::DHCSR, core::KEY | ENABLE);
        self.look();
    }

    /// One instruction, without interrupts.
    pub fn one(&mut self) {
        self.write(core::DHCSR, core::KEY | ENABLE | HALT | MASK);
        self.write(core::DHCSR, core::KEY | ENABLE | STEP | MASK);
        self.look();
    }

    /// Restart the chip and stop it before its first instruction.
    pub fn restart(&mut self) {
        self.write(core::DHCSR, core::KEY | ENABLE | HALT);
        self.write(core::DEMCR, RESET_AT_ENTRY);
        self.write(core::AIRCR, 0x05FA_0004);
        self.write(core::DEMCR, 0);
        self.look();
    }

    pub fn show(&mut self, from: u32, bytes: u32) {
        self.read(from & !3, bytes, Want::Memory(from & !3));
    }

    fn register(&mut self, k: usize) {
        // In front: what was asked before waits for it.
        let at = core::DHCSR;
        self.todo
            .push_front((Step::Read { from: at, bytes: 4 }, Some(Want::Ready(k))));
        let select = Step::Write {
            at: core::DCRSR,
            value: k as u32,
        };
        self.todo.push_front((select, None));
    }

    /// The board has written, or let the chip out of its reset.
    pub fn written(&mut self) {
        self.now = None;
    }

    /// The board refused the step. Asking for a maker's number where there is
    /// none is no failure.
    pub fn failed(&mut self) {
        let Some((step, want)) = self.now.take() else {
            return;
        };
        if matches!(want, Some(Want::Number(_) | Want::Size(_))) {
            return;
        }
        self.refused = Some(match step {
            Step::Read { from, .. } => from,
            Step::Write { at, .. } => at,
            Step::Free => 0,
        });
        if want.is_none() {
            // What follows depended on it.
            self.todo.clear();
        }
    }

    pub fn got(&mut self, data: Vec<u8>) {
        let Some((_, Some(want))) = self.now.take() else {
            return;
        };
        let word = |k: usize| {
            data.get(k * 4..k * 4 + 4)
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let v = word(0);
        match want {
            Want::Cpuid => self.target.cpuid = v,
            Want::Number(at) if self.target.chip.is_none() => self.number(at, v),
            Want::Number(_) => {}
            Want::Size(upper) => {
                let kb = if upper { v >> 16 } else { v & 0xFFFF };
                if let Some(c) = &mut self.target.chip {
                    c.kilobytes = (1..=4_096).contains(&kb).then_some(kb);
                }
            }
            Want::State => {
                self.state = match v {
                    v if v & LOCKED_UP != 0 => State::LockedUp,
                    v if v & HALTED != 0 => State::Halted,
                    _ => State::Running,
                };
                self.registers = None;
                if self.state == State::Halted {
                    self.tries = 0;
                    self.register(0);
                }
            }
            Want::Ready(k) if v & REGISTER_READY != 0 => {
                let read = Step::Read {
                    from: core::DCRDR,
                    bytes: 4,
                };
                self.todo.push_front((read, Some(Want::Register(k))));
            }
            // A processor on a slow clock needs a moment.
            Want::Ready(k) if self.tries < 50 => {
                self.tries += 1;
                self.register(k);
            }
            Want::Ready(_) => self.refused = Some(core::DCRDR),
            Want::Register(k) => {
                self.filling[k] = v;
                if k + 1 < REGISTERS.len() {
                    self.register(k + 1);
                } else {
                    self.registers = Some(self.filling);
                }
            }
            Want::Memory(at) => self.memory = Some((at, data)),
        }
    }

    fn number(&mut self, at: u32, v: u32) {
        let mut size = None;
        let chip = if at == NRF {
            let name = match v {
                0x51822 | 0x51422 => "nRF51",
                0x52805 | 0x52810 | 0x52811 | 0x52820 | 0x52832 | 0x52833 | 0x52840 => "nRF52",
                _ => return,
            };
            Chip {
                name,
                flash: 0,
                kilobytes: None,
            }
        } else {
            let Some((name, at)) = stm32(v) else { return };
            size = at;
            Chip {
                name,
                flash: 0x0800_0000,
                kilobytes: None,
            }
        };
        self.target.chip = Some(chip);
        if let Some(at) = size {
            let from = at & !3;
            let read = Step::Read { from, bytes: 4 };
            self.todo.push_front((read, Some(Want::Size(at & 2 != 0))));
        }
    }
}

/// An invented chip that answers clock by clock: a Cortex-M3 with 64 KB of
/// flash and 20 KB of memory, running a program that only counts.
pub struct SimChip {
    pub flash: Vec<u8>,
    ram: Vec<u8>,
    registers: [u32; 17],
    halted: bool,
    enabled: bool,
    vector_catch: bool,
    held: bool,
    selected: u32,
    // The debug port.
    awake: bool,
    ones: u32,
    last: u32,
    phase: Phase,
    driven: bool,
    select: u32,
    ctrl: u32,
    tar: u32,
    buffer: u32,
    /// Reading its flash is refused, as with a protected chip.
    pub protected: bool,
    /// Answers "wait" this often before each transfer.
    pub slow: u32,
    waits: u32,
}

enum Phase {
    /// After something it did not understand, until the line is quiet.
    Lost,
    Idle,
    Request(u32, u32),
    /// What it sends, lowest bit first, and then what it expects.
    Answer(u64, u32, Option<(bool, u8)>),
    Data(u64, u32, bool, u8),
}

const RAM: u32 = 0x2000_0000;
const FLASH: u32 = 0x0800_0000;

impl Default for SimChip {
    fn default() -> Self {
        let mut flash = crate::flash::example().1[..64 * 1024].to_vec();
        // The first two words: the stack, and where the program begins.
        flash[..8].copy_from_slice(&[0x00, 0x50, 0x00, 0x20, 0x01, 0x01, 0x00, 0x08]);
        let text = b"MV-DECK ZERO invented firmware 1.0\0";
        flash[0x120..0x120 + text.len()].copy_from_slice(text);
        let mut c = Self {
            flash,
            ram: (0..20 * 1024).map(|i: u32| (i / 4) as u8).collect(),
            registers: [0; 17],
            halted: false,
            enabled: false,
            vector_catch: false,
            held: false,
            selected: 0,
            awake: false,
            ones: 0,
            last: 0,
            phase: Phase::Lost,
            driven: false,
            select: 0,
            ctrl: 0,
            tar: 0,
            buffer: 0,
            protected: false,
            slow: 0,
            waits: 0,
        };
        c.restart();
        c.registers[PC] += 0x40;
        c
    }
}

impl SimChip {
    fn restart(&mut self) {
        self.registers = [0; 17];
        self.registers[SP] = 0x2000_5000;
        self.registers[14] = 0xFFFF_FFFF;
        self.registers[PC] = 0x0800_0100;
        self.registers[16] = 0x0100_0000;
        self.halted = self.enabled && self.vector_catch;
    }

    pub fn running(&self) -> bool {
        !self.halted
    }

    fn load(&self, at: u32) -> Option<u32> {
        let from = |m: &[u8], base: u32| {
            let i = at.checked_sub(base)? as usize;
            let b = m.get(i..i + 4)?;
            Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        match at {
            core::CPUID => Some(0x411F_C231),
            core::DHCSR => Some(
                u32::from(self.enabled)
                    | u32::from(self.halted) << 1
                    | REGISTER_READY
                    | u32::from(self.halted) << 17,
            ),
            core::DCRDR => Some(self.selected),
            core::DEMCR => Some(self.vector_catch.into()),
            STM32_OLD => Some(0x2003_6410),
            0x1FFF_F7E0 => Some(0xFFFF_0040),
            _ if at >= RAM => from(&self.ram, RAM),
            _ if self.protected => None,
            _ if at >= FLASH => from(&self.flash, FLASH),
            _ => from(&self.flash, 0),
        }
    }

    fn store(&mut self, at: u32, v: u32) -> Option<()> {
        match at {
            core::DHCSR if v & 0xFFFF_0000 == core::KEY => {
                self.enabled = v & ENABLE != 0;
                let stand = self.halted;
                self.halted = self.enabled && v & (HALT | STEP) != 0;
                if stand && v & STEP != 0 && v & HALT == 0 {
                    self.registers[0] = self.registers[0].wrapping_add(1);
                    self.registers[PC] += 2;
                }
            }
            core::DCRSR => self.selected = *self.registers.get(v as usize)?,
            core::DEMCR => self.vector_catch = v & 1 != 0,
            core::AIRCR if v == 0x05FA_0004 => self.restart(),
            _ => return None,
        }
        Some(())
    }

    fn port(&mut self, ap: bool, at: u8, write: Option<u32>) -> bool {
        const STICKY: u32 = 1 << 5;
        if ap && self.ctrl & STICKY != 0 {
            return false;
        }
        match (ap, at, write) {
            (false, 0, None) => self.buffer = 0x1BA0_1477,
            (false, 0, Some(v)) if v & 4 != 0 => self.ctrl &= !STICKY,
            (false, 4, None) => self.buffer = self.ctrl,
            (false, 4, Some(v)) => self.ctrl = v | (v & 0x5000_0000) << 1,
            (false, 8, Some(v)) => self.select = v,
            (true, 0xC, None) if self.select & 0xF0 == 0xF0 => self.buffer = 0x1477_0011,
            (true, 4, Some(v)) => self.tar = v,
            (true, 0xC, w) => {
                let done = match w {
                    None => self.load(self.tar).map(|v| self.buffer = v),
                    Some(v) => self.store(self.tar, v),
                };
                if done.is_none() {
                    self.ctrl |= STICKY;
                }
                // Inside a block of 1 KB only.
                self.tar = self.tar & !0x3FF | (self.tar + 4) & 0x3FF;
            }
            _ => {}
        }
        true
    }

    fn asked(&mut self, bits: u32) {
        let (ap, read) = (bits >> 1 & 1 != 0, bits >> 2 & 1 != 0);
        let at = (bits >> 3 & 3) as u8 * 4;
        let good = (bits >> 1 & 0xF).count_ones() & 1 == bits >> 5 & 1 && bits >> 6 == 0b10;
        if !good || !self.awake {
            self.phase = Phase::Lost;
            return;
        }
        // The first clock belongs to nobody.
        if self.waits < self.slow {
            self.waits += 1;
            self.phase = Phase::Answer(2 << 1, 4, None);
            return;
        }
        self.waits = 0;
        // An access gives the value of the one before.
        let before = self.buffer;
        let fault = ap && self.ctrl & 1 << 5 != 0;
        if fault {
            self.phase = Phase::Answer(4 << 1, 4, None);
        } else if read {
            self.port(ap, at, None);
            let v = if ap || at == 0xC { before } else { self.buffer };
            if !ap {
                self.buffer = before;
            }
            let parity = u64::from(v.count_ones() & 1);
            self.phase = Phase::Answer(1 << 1 | u64::from(v) << 4 | parity << 36, 37, None);
        } else {
            self.phase = Phase::Answer(1 << 1, 4, Some((ap, at)));
        }
    }
}

impl Wire for SimChip {
    fn put(&mut self, high: bool) {
        assert!(self.driven, "a clock without anybody on the data line");
        self.last = self.last >> 1 | u32::from(high) << 31;
        self.ones = if high { self.ones + 1 } else { 0 };
        if self.last >> 16 == 0xE79E {
            self.awake = true;
        }
        if self.ones >= 50 {
            self.phase = Phase::Lost;
            return;
        }
        match &mut self.phase {
            Phase::Lost => {
                // Quiet, and then the first low clock.
                if !high && self.last >> 30 == 0b01 {
                    self.phase = Phase::Idle;
                }
            }
            Phase::Idle if high => self.phase = Phase::Request(1, 1),
            Phase::Idle => {}
            Phase::Request(bits, n) => {
                *bits |= u32::from(high) << *n;
                *n += 1;
                if *n == 8 {
                    let bits = *bits;
                    self.asked(bits);
                }
            }
            Phase::Data(v, n, ap, at) => {
                *v |= u64::from(high) << *n;
                *n += 1;
                if *n == 33 {
                    let (v, ap, at) = (*v, *ap, *at);
                    assert_eq!((v as u32).count_ones() & 1, (v >> 32) as u32, "parity");
                    self.port(ap, at, Some(v as u32));
                    self.phase = Phase::Idle;
                }
            }
            Phase::Answer(..) => panic!("both sides drive the data line"),
        }
    }

    fn get(&mut self) -> bool {
        assert!(!self.driven, "listens while it drives");
        match &mut self.phase {
            Phase::Answer(v, n, _) if *n > 0 => {
                let bit = *v & 1 != 0;
                *v >>= 1;
                *n -= 1;
                bit
            }
            Phase::Answer(_, _, then) => {
                // The clock in which the line changes hands.
                self.phase = match then {
                    Some((ap, at)) => Phase::Data(0, 0, *ap, *at),
                    None => Phase::Idle,
                };
                true
            }
            // Its pull-up.
            _ => true,
        }
    }

    fn drive(&mut self, on: bool) {
        self.driven = on;
    }

    fn reset(&mut self, on: bool) {
        if self.held && !on {
            self.restart();
        }
        self.held = on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mv_deck_protocol::swd::{Fault, Swd};

    fn words(b: &[u8]) -> Vec<u32> {
        let w = |c: &[u8]| u32::from_le_bytes(c.try_into().unwrap());
        b.chunks(4).map(w).collect()
    }

    #[test]
    fn the_whole_flash_is_read_clock_by_clock() {
        for slow in [0, 3] {
            let mut s = Swd::new(SimChip::default());
            s.wire.slow = slow;
            assert_eq!(s.begin(false), Ok([0x1BA0_1477, 0x1477_0011]));
            let mut got = vec![0; 16 * 1024];
            s.read(FLASH, &mut got).unwrap();
            assert_eq!(got, words(&s.wire.flash));
            // Across the places where the address does not go on by itself.
            let mut got = [0; 300];
            s.read(FLASH + 1_000, &mut got).unwrap();
            assert_eq!(got[..], words(&s.wire.flash)[250..550]);
        }
    }

    #[test]
    fn what_is_refused_does_not_spoil_what_follows() {
        let mut s = Swd::new(SimChip::default());
        s.begin(false).unwrap();
        let mut one = [0; 1];
        assert_eq!(s.read(0x4000_0000 - 4, &mut one), Err(Fault::Refused));
        assert_eq!(s.read(core::CPUID, &mut one), Ok(()));
        assert_eq!(one, [0x411F_C231]);
        s.wire.protected = true;
        assert_eq!(s.read(FLASH, &mut [0; 40]), Err(Fault::Refused));
        s.read(RAM, &mut one).unwrap();
        // Memory is never written, not even when it could be.
        assert_eq!(s.write(RAM, 1), Err(Fault::Refused));
        s.wire.slow = 1_000;
        assert_eq!(s.read(RAM, &mut one), Err(Fault::Stuck));
    }

    /// A session against a chip, until nothing is left to ask.
    fn work(s: &mut Session, swd: &mut Swd<SimChip>) {
        while let Some(step) = s.step() {
            match step {
                Step::Free => {
                    swd.wire.reset(false);
                    s.written();
                }
                Step::Write { at, value } => match swd.write(at, value) {
                    Ok(()) => s.written(),
                    Err(_) => s.failed(),
                },
                Step::Read { from, bytes } => {
                    let mut out = vec![0; bytes as usize / 4];
                    match swd.read(from, &mut out) {
                        Ok(()) => s.got(out.iter().flat_map(|w| w.to_le_bytes()).collect()),
                        Err(_) => s.failed(),
                    }
                }
            }
        }
    }

    #[test]
    fn a_chip_is_named_stopped_stepped_and_let_go() {
        let mut swd = Swd::new(SimChip::default());
        let [port, _] = swd.begin(false).unwrap();
        let mut s = Session::new(port, false);
        work(&mut s, &mut swd);
        assert_eq!(processor(s.target.cpuid), Some("Cortex-M3"));
        let chip = s.target.chip.unwrap();
        assert_eq!((chip.flash, chip.kilobytes), (FLASH, Some(64)));
        assert_eq!((s.state, s.registers), (State::Running, None));
        assert_eq!(s.refused, None, "missing numbers are no failure");
        s.halt();
        work(&mut s, &mut swd);
        assert_eq!(s.state, State::Halted);
        let before = s.registers.unwrap();
        assert_eq!((before[SP], before[PC]), (0x2000_5000, 0x0800_0140));
        s.one();
        work(&mut s, &mut swd);
        assert_eq!(s.registers.unwrap()[PC], before[PC] + 2);
        s.show(before[SP] - 0x100, 64);
        work(&mut s, &mut swd);
        assert_eq!(s.memory.as_ref().unwrap().1.len(), 64);
        s.restart();
        work(&mut s, &mut swd);
        assert_eq!(s.registers.unwrap()[PC], 0x0800_0100);
        s.go();
        work(&mut s, &mut swd);
        assert_eq!((s.state, s.registers), (State::Running, None));
        s.halt();
        work(&mut s, &mut swd);
        swd.end();
        assert!(swd.wire.running() && !swd.wire.enabled);
    }

    #[test]
    fn a_chip_held_in_reset_stops_at_its_first_instruction() {
        let mut swd = Swd::new(SimChip::default());
        let [port, _] = swd.begin(true).unwrap();
        let mut s = Session::new(port, true);
        work(&mut s, &mut swd);
        assert_eq!(s.state, State::Halted);
        assert_eq!(s.registers.unwrap()[PC], 0x0800_0100);
    }

    #[test]
    fn a_protected_chip_says_so_and_a_failed_write_ends_the_plan() {
        let mut swd = Swd::new(SimChip::default());
        swd.wire.protected = true;
        let [port, _] = swd.begin(false).unwrap();
        let mut s = Session::new(port, false);
        s.show(FLASH, 64);
        work(&mut s, &mut swd);
        assert_eq!((s.refused, s.memory.is_none()), (Some(FLASH), true));
        s.halt();
        s.step();
        s.failed();
        assert!(!s.busy());
    }

    #[test]
    fn chips_and_processors_are_known_by_their_numbers() {
        assert_eq!(processor(0x410F_C241), Some("Cortex-M4"));
        assert_eq!(processor(0x410C_C601), Some("Cortex-M0+"));
        assert_eq!(processor(0x7200_0000), None);
        assert_eq!(stm32(0x1000_6413).unwrap().0, "STM32F405, F407");
        assert_eq!(stm32(0), None);
    }
}
