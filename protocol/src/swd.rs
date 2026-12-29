//! Serial Wire Debug, as the probe board speaks it to an Arm Cortex-M chip:
//! from single clocks to reading the chip's memory.
//!
//! The firmware puts pins behind [`Wire`], the simulated board a simulated
//! chip. **Memory is only read.** [`allowed`] lists the few registers of the
//! processor's debug unit that can be written, and nothing else can.

/// The two wires, and the chip's reset.
pub trait Wire {
    /// One clock with this level on the data line, which this side drives.
    fn put(&mut self, high: bool);
    /// One clock. The level the other side drives.
    fn get(&mut self) -> bool;
    /// Take the data line, or let go of it.
    fn drive(&mut self, on: bool);
    /// Hold the chip in reset.
    fn reset(&mut self, on: bool);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nobody answers.
    Silent,
    /// The chip does not allow it, or there is nothing at that address.
    Refused,
    /// It asked to wait for too long.
    Stuck,
    /// The answer's parity was wrong.
    Garbled,
}

// Registers of the debug port, and of the memory access port behind it.
const ABORT: u8 = 0x0;
const CTRL: u8 = 0x4;
const SELECT: u8 = 0x8;
const RDBUFF: u8 = 0xC;
const CSW: u8 = 0x0;
const TAR: u8 = 0x4;
const DRW: u8 = 0xC;
const IDR: u8 = 0xC;
/// Whole words, the address going on by itself.
const WORDS: u32 = 0x2300_0052;
/// The address goes on by itself only inside such a block.
const BLOCK: u32 = 1_024;
const CLEAR_ERRORS: u32 = 0x1E;
/// How often a chip may ask to wait.
const PATIENCE: u32 = 200;

/// Debug registers of the processor.
pub mod core {
    /// Halting, stepping, and what the processor does.
    pub const DHCSR: u32 = 0xE000_EDF0;
    /// Which register to move.
    pub const DCRSR: u32 = 0xE000_EDF4;
    /// Its value.
    pub const DCRDR: u32 = 0xE000_EDF8;
    /// Halt at the first instruction after a reset.
    pub const DEMCR: u32 = 0xE000_EDFC;
    /// Asks for a reset.
    pub const AIRCR: u32 = 0xE000_ED0C;
    pub const CPUID: u32 = 0xE000_ED00;
    /// Goes with every write to DHCSR.
    pub const KEY: u32 = 0xA05F_0000;
}

/// What may be written: registers that stop, start and reset the processor
/// or show its state. Writing to DCRSR with bit 16 would change one of the
/// processor's registers, so [`Swd::write`] refuses that.
pub fn allowed(at: u32, value: u32) -> bool {
    match at {
        core::DHCSR | core::DEMCR | core::AIRCR => true,
        core::DCRSR => value & 1 << 16 == 0,
        _ => false,
    }
}

pub struct Swd<W> {
    pub wire: W,
}

/// The first eight bits of a transfer, lowest first.
const fn request(ap: bool, read: bool, at: u8) -> u8 {
    let bits = (ap as u8) | (read as u8) << 1 | (at >> 2 & 3) << 2;
    let parity = bits.count_ones() as u8 & 1;
    1 | bits << 1 | parity << 5 | 1 << 7
}

impl<W: Wire> Swd<W> {
    pub fn new(wire: W) -> Self {
        Self { wire }
    }

    fn put_bits(&mut self, value: u32, n: u32) {
        for k in 0..n {
            self.wire.put(value >> k & 1 != 0);
        }
    }

    fn get_bits(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |v, k| v | u32::from(self.wire.get()) << k)
    }

    fn once(&mut self, ap: bool, read: bool, at: u8, value: u32) -> Result<u32, Option<Fault>> {
        self.put_bits(request(ap, read, at).into(), 8);
        self.wire.drive(false);
        self.wire.get();
        let ack = self.get_bits(3);
        if ack != 1 {
            self.wire.get();
            self.wire.drive(true);
            return Err(match ack {
                2 => None,
                4 => Some(Fault::Refused),
                _ => Some(Fault::Silent),
            });
        }
        if read {
            let got = self.get_bits(32);
            let parity = self.wire.get();
            self.wire.get();
            self.wire.drive(true);
            self.put_bits(0, 2);
            if parity != (got.count_ones() & 1 != 0) {
                return Err(Some(Fault::Garbled));
            }
            return Ok(got);
        }
        self.wire.get();
        self.wire.drive(true);
        self.put_bits(value, 32);
        self.put_bits(value.count_ones() & 1, 1);
        // The write is finished by clocks after it.
        self.put_bits(0, 8);
        Ok(0)
    }

    fn transfer(&mut self, ap: bool, read: bool, at: u8, value: u32) -> Result<u32, Fault> {
        for _ in 0..PATIENCE {
            match self.once(ap, read, at, value) {
                Ok(v) => return Ok(v),
                Err(None) => {}
                Err(Some(f)) => {
                    if f == Fault::Refused {
                        // Or every later transfer would be refused too.
                        let _ = self.once(false, false, ABORT, CLEAR_ERRORS);
                    }
                    return Err(f);
                }
            }
        }
        // Give up the transfer that hangs.
        let _ = self.once(false, false, ABORT, CLEAR_ERRORS | 1);
        Err(Fault::Stuck)
    }

    /// Wake the chip's debug port. Returns who the port and its memory
    /// access say they are. `reset`: hold the chip in reset meanwhile, for
    /// programs that switch these pins off; it stays held.
    pub fn begin(&mut self, reset: bool) -> Result<[u32; 2], Fault> {
        self.wire.reset(reset);
        self.wire.drive(true);
        // Quiet, the word that changes from JTAG to these two wires, quiet.
        self.put_bits(!0, 32);
        self.put_bits(!0, 24);
        self.put_bits(0xE79E, 16);
        self.put_bits(!0, 32);
        self.put_bits(!0, 24);
        self.put_bits(0, 8);
        let port = self.transfer(false, true, 0, 0)?;
        if port & 1 == 0 || port == !0 {
            return Err(Fault::Silent);
        }
        self.transfer(false, false, ABORT, CLEAR_ERRORS)?;
        self.transfer(false, false, SELECT, 0)?;
        // Power for the debug unit.
        self.transfer(false, false, CTRL, 0x5000_0000)?;
        let mut awake = false;
        for _ in 0..PATIENCE {
            awake = self.transfer(false, true, CTRL, 0)? & 0xA000_0000 == 0xA000_0000;
            if awake {
                break;
            }
        }
        if !awake {
            return Err(Fault::Stuck);
        }
        self.transfer(false, false, SELECT, 0xF0)?;
        self.transfer(true, true, IDR, 0)?;
        let access = self.transfer(false, true, RDBUFF, 0)?;
        self.transfer(false, false, SELECT, 0)?;
        self.transfer(true, false, CSW, WORDS)?;
        Ok([port, access])
    }

    /// Read whole words from an address that is a multiple of 4.
    pub fn read(&mut self, from: u32, out: &mut [u32]) -> Result<(), Fault> {
        let mut at = from;
        let mut rest = out;
        while !rest.is_empty() {
            let room = ((BLOCK - at % BLOCK) / 4) as usize;
            let n = room.min(rest.len());
            let (now, later) = rest.split_at_mut(n);
            self.transfer(true, false, TAR, at)?;
            // Each read gives the word of the one before.
            self.transfer(true, true, DRW, 0)?;
            for w in &mut now[..n - 1] {
                *w = self.transfer(true, true, DRW, 0)?;
            }
            now[n - 1] = self.transfer(false, true, RDBUFF, 0)?;
            at = at.wrapping_add(n as u32 * 4);
            rest = later;
        }
        // An error of the last word shows only now.
        if self.transfer(false, true, CTRL, 0)? & 1 << 5 != 0 {
            self.transfer(false, false, ABORT, CLEAR_ERRORS)?;
            return Err(Fault::Refused);
        }
        Ok(())
    }

    /// Write one of the debug registers. See [`allowed`].
    pub fn write(&mut self, at: u32, value: u32) -> Result<(), Fault> {
        if !allowed(at, value) {
            return Err(Fault::Refused);
        }
        self.transfer(true, false, TAR, at)?;
        self.transfer(true, false, DRW, value)?;
        self.transfer(false, true, RDBUFF, 0).map(|_| ())
    }

    /// Let the processor run without a debugger, and let go of the chip.
    pub fn end(&mut self) {
        let _ = self.write(core::DEMCR, 0);
        let _ = self.write(core::DHCSR, core::KEY);
        self.wire.reset(false);
        self.wire.drive(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_the_published_ones() {
        // Arm's debug interface description: reading DPIDR, and others that
        // every debugger sends.
        assert_eq!(request(false, true, 0x0), 0xA5);
        assert_eq!(request(false, false, 0x0), 0x81);
        assert_eq!(request(false, false, 0x4), 0xA9);
        assert_eq!(request(false, false, 0x8), 0xB1);
        assert_eq!(request(false, true, 0xC), 0xBD);
        assert_eq!(request(true, false, 0x4), 0x8B);
        assert_eq!(request(true, true, 0xC), 0x9F);
    }

    #[test]
    fn nothing_but_the_debug_unit_can_be_written() {
        assert!(allowed(core::DHCSR, core::KEY | 3));
        assert!(allowed(core::DCRSR, 15));
        assert!(!allowed(core::DCRSR, 15 | 1 << 16), "a register's value");
        for at in [
            0,
            0x0800_0000,
            0x2000_0000,
            0x4002_2004,
            core::DCRDR,
            core::CPUID,
        ] {
            assert!(!allowed(at, 0), "{at:x}");
        }
    }

    /// Nothing connected: the data line stays where its pull leaves it.
    struct Nobody(bool);

    impl Wire for Nobody {
        fn put(&mut self, _: bool) {}
        fn get(&mut self) -> bool {
            self.0
        }
        fn drive(&mut self, _: bool) {}
        fn reset(&mut self, _: bool) {}
    }

    #[test]
    fn an_open_or_shorted_line_is_nobody() {
        for level in [false, true] {
            let mut s = Swd::new(Nobody(level));
            assert_eq!(s.begin(false), Err(Fault::Silent));
        }
    }
}
