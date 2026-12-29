//! What eight digital lines did, and what was said on them: serial ports,
//! I²C and SPI, found without being told which line is which.
use std::fmt::Write;

pub const LINES: usize = 8;

/// One byte for each sample, line 0 lowest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capture {
    /// Samples a second.
    pub rate: u32,
    pub samples: Vec<u8>,
    pub example: bool,
}

impl Capture {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.rate.max(1))
    }

    pub fn high(&self, line: usize, at: usize) -> bool {
        self.samples.get(at).is_some_and(|s| s >> line & 1 != 0)
    }

    /// Where the line changes: the first sample of each new level.
    pub fn edges(&self, line: usize) -> Vec<usize> {
        let pairs = self.samples.windows(2).enumerate();
        pairs
            .filter(|(_, w)| (w[0] ^ w[1]) >> line & 1 != 0)
            .map(|(i, _)| i + 1)
            .collect()
    }

    /// Lines that change at least once.
    pub fn active(&self) -> Vec<usize> {
        let first = self.samples.first().copied().unwrap_or(0);
        let moved = self.samples.iter().fold(0, |m, s| m | (s ^ first));
        (0..LINES).filter(|l| moved >> l & 1 != 0).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Uart,
    I2c,
    Spi,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Uart => "UART",
            Self::I2c => "I²C",
            Self::Spi => "SPI",
        }
    }
}

/// One thing that was said, from its first sample to the one after its last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub from: usize,
    pub to: usize,
    pub line: usize,
    pub text: String,
    /// It breaks the rules, such as a missing stop bit.
    pub bad: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub kind: Kind,
    /// Serial speed, 0 for the others.
    pub baud: u32,
    /// The lines and what they are.
    pub lines: Vec<(usize, &'static str)>,
    pub marks: Vec<Mark>,
}

const BAUDS: [u32; 18] = [
    300, 600, 1_200, 2_400, 4_800, 9_600, 19_200, 38_400, 57_600, 74_880, 115_200, 230_400,
    250_000, 460_800, 500_000, 921_600, 1_000_000, 2_000_000,
];

/// The speed that fits the shortest pulses of a serial line.
fn baud(c: &Capture, line: usize) -> Option<u32> {
    let e = c.edges(line);
    let runs: Vec<usize> = e.windows(2).map(|w| w[1] - w[0]).collect();
    let short = *runs.iter().min()?;
    // Fewer samples in a bit than this are guesswork.
    if short < 4 {
        return None;
    }
    let near: Vec<usize> = runs.into_iter().filter(|r| r * 10 <= short * 14).collect();
    let bit = near.iter().sum::<usize>() as f64 / near.len() as f64;
    let seen = f64::from(c.rate) / bit;
    let off = |b: u32| (f64::from(b) / seen - 1.0).abs();
    let best = *BAUDS.iter().min_by(|a, b| off(**a).total_cmp(&off(**b)))?;
    Some(if off(best) < 0.06 {
        best
    } else {
        seen.round() as u32
    })
}

/// Eight data bits, no parity, one stop bit, the quiet line high.
pub fn uart(c: &Capture, line: usize, baud: u32) -> Vec<Mark> {
    let bit = f64::from(c.rate) / f64::from(baud.max(1));
    let mut out = Vec::new();
    let mut free = 0;
    for start in c.edges(line) {
        if start < free || c.high(line, start) {
            continue;
        }
        let at = |k: f64| start + (bit * k) as usize;
        if at(9.5) >= c.samples.len() {
            break;
        }
        // Too short for a start bit: a disturbance.
        if c.high(line, at(0.5)) {
            continue;
        }
        let byte = (0..8).fold(0u8, |b, k| {
            b | u8::from(c.high(line, at(1.5 + f64::from(k)))) << k
        });
        let bad = !c.high(line, at(9.5));
        let text = match byte {
            b' ' => "·".into(),
            0x21..=0x7E => char::from(byte).to_string(),
            _ => format!("{byte:02X}"),
        };
        out.push(Mark {
            from: start,
            to: at(10.0).min(c.samples.len()),
            line,
            text,
            bad,
        });
        free = at(9.5);
    }
    out
}

pub fn i2c(c: &Capture, scl: usize, sda: usize) -> Vec<Mark> {
    let mut out = Vec::new();
    let mark = |from, to, text: String, bad| Mark {
        from,
        to,
        line: sda,
        text,
        bad,
    };
    // Bits so far, their value, where the first began, and whether the next
    // byte is an address. `None` while the bus is free.
    let mut open: Option<(u32, u16, usize, bool)> = None;
    for at in 1..c.samples.len() {
        let was = (c.high(scl, at - 1), c.high(sda, at - 1));
        let now = (c.high(scl, at), c.high(sda, at));
        if was.0 && now.0 && was.1 != now.1 {
            // The rise of the clock before a stop looked like one more bit.
            let cut = open.is_some_and(|o| o.0 > 1);
            let text = match (now.1, open.is_some()) {
                (true, _) => "P",
                (false, true) => "Sr",
                (false, false) => "S",
            };
            if !now.1 || open.is_some() {
                out.push(mark(at, at + 1, text.into(), cut));
            }
            open = (!now.1).then_some((0, 0, at, true));
        } else if !was.0 && now.0 {
            let Some((bits, value, from, address)) = &mut open else {
                continue;
            };
            if *bits == 0 {
                *from = at;
            }
            *value = *value << 1 | u16::from(now.1);
            *bits += 1;
            if *bits == 9 {
                let (byte, nak) = (*value >> 1, *value & 1 != 0);
                let mut text = if *address {
                    let way = if byte & 1 != 0 { 'R' } else { 'W' };
                    format!("{:02X} {way}", byte >> 1)
                } else {
                    format!("{byte:02X}")
                };
                if nak {
                    text.push_str(" N");
                }
                // Nobody answers the address: that is worth a colour.
                out.push(mark(*from, at + 1, text, nak && *address));
                (*bits, *value, *address) = (0, 0, false);
            }
        }
    }
    out
}

/// Data is taken when the clock rises, as in the modes 0 and 3.
pub fn spi(c: &Capture, clk: usize, cs: usize, data: [Option<usize>; 2]) -> Vec<Mark> {
    let mut out = Vec::new();
    let mut bits = 0;
    let mut value = [0u8; 2];
    let mut from = 0;
    for at in 1..c.samples.len() {
        if c.high(cs, at) {
            if bits > 0 {
                for line in data.into_iter().flatten() {
                    out.push(Mark {
                        from,
                        to: at,
                        line,
                        text: "?".into(),
                        bad: true,
                    });
                }
            }
            bits = 0;
            continue;
        }
        if c.high(clk, at - 1) || !c.high(clk, at) {
            continue;
        }
        if bits == 0 {
            from = at;
        }
        for (v, line) in value.iter_mut().zip(data) {
            *v = *v << 1 | u8::from(line.is_some_and(|l| c.high(l, at)));
        }
        bits += 1;
        if bits == 8 {
            bits = 0;
            for (v, line) in value.into_iter().zip(data) {
                if let Some(line) = line {
                    out.push(Mark {
                        from,
                        to: at + 1,
                        line,
                        text: format!("{v:02X}"),
                        bad: false,
                    });
                }
            }
        }
    }
    out
}

fn bad(marks: &[Mark]) -> usize {
    marks.iter().filter(|m| m.bad).count()
}

/// Is it said by the rules? Up to one in ten may be damaged.
fn believable(marks: &[Mark], least: usize) -> bool {
    marks.len() >= least && bad(marks) * 10 <= marks.len()
}

fn find_i2c(c: &Capture, free: &[usize]) -> Option<Decoded> {
    let mut best: Option<Decoded> = None;
    for &scl in free {
        for &sda in free.iter().filter(|l| **l != scl) {
            let marks = i2c(c, scl, sda);
            // An address that somebody answers, and nothing cut short.
            let cut = |m: &&Mark| m.bad && matches!(m.text.as_str(), "S" | "Sr" | "P");
            let bytes = marks.iter().filter(|m| m.to - m.from > 1).count();
            let cuts = marks.iter().filter(cut).count();
            let answered = marks
                .iter()
                .any(|m| !m.bad && (m.text.ends_with(" W") || m.text.ends_with(" R")));
            let ends = marks.iter().any(|m| m.text == "P");
            // After every start comes an address.
            let short = |m: &Mark| m.to - m.from == 1;
            let idle = marks
                .windows(2)
                .filter(|w| short(&w[0]) && short(&w[1]) && w[0].text != "P");
            if bytes < 2
                || cuts * 10 > marks.len()
                || idle.count() * 10 > bytes
                || !answered
                || !ends
            {
                continue;
            }
            if best.as_ref().is_none_or(|b| b.marks.len() < marks.len()) {
                best = Some(Decoded {
                    kind: Kind::I2c,
                    baud: 0,
                    lines: vec![(scl, "SCL"), (sda, "SDA")],
                    marks,
                });
            }
        }
    }
    best
}

fn find_spi(c: &Capture, free: &[usize]) -> Option<Decoded> {
    let mut best: Option<Decoded> = None;
    for &cs in free {
        // The select line rests high.
        if !c.high(cs, 0) && !c.high(cs, c.samples.len().saturating_sub(1)) {
            continue;
        }
        for &clk in free.iter().filter(|l| **l != cs) {
            let ticks: Vec<usize> = c.edges(clk);
            let inside = ticks.iter().filter(|e| !c.high(cs, **e)).count();
            if inside < 16 || inside * 20 < ticks.len() * 19 {
                continue;
            }
            let others: Vec<usize> = free
                .iter()
                .copied()
                .filter(|l| *l != cs && *l != clk)
                // Data stands still while the clock is high.
                .filter(|l| {
                    let e = c.edges(*l);
                    let busy: Vec<_> = e.iter().filter(|e| !c.high(cs, **e)).collect();
                    let wrong = busy
                        .iter()
                        .filter(|e| c.high(clk, ***e - 1) && c.high(clk, ***e));
                    !busy.is_empty() && wrong.count() * 10 <= busy.len()
                })
                .take(2)
                .collect();
            // The computer speaks first: its line changes first.
            let mut data = others.clone();
            data.sort_by_key(|l| {
                let e = c.edges(*l);
                e.into_iter()
                    .find(|e| !c.high(cs, *e))
                    .unwrap_or(usize::MAX)
            });
            let pair = [data.first().copied(), data.get(1).copied()];
            let marks = spi(c, clk, cs, pair);
            if !believable(&marks, 1) || pair[0].is_none() {
                continue;
            }
            if best.as_ref().is_none_or(|b| b.marks.len() < marks.len()) {
                let mut lines = vec![(cs, "CS"), (clk, "CLK")];
                lines.extend(pair[0].map(|l| (l, "MOSI")));
                lines.extend(pair[1].map(|l| (l, "MISO")));
                best = Some(Decoded {
                    kind: Kind::Spi,
                    baud: 0,
                    lines,
                    marks,
                });
            }
        }
    }
    best
}

fn find_uart(c: &Capture, line: usize) -> Option<Decoded> {
    let baud = baud(c, line)?;
    let marks = uart(c, line, baud);
    believable(&marks, 2).then(|| Decoded {
        kind: Kind::Uart,
        baud,
        lines: vec![(line, "UART")],
        marks,
    })
}

/// Everything that is understood on the lines, or only one kind of it. When
/// that kind is not among it, every line is tried for it alone.
pub fn understand(c: &Capture, only: Option<Kind>) -> Vec<Decoded> {
    let mut all = search(c, None);
    if let Some(kind) = only {
        all.retain(|d| d.kind == kind);
        if all.is_empty() {
            return search(c, only);
        }
    }
    all
}

fn search(c: &Capture, only: Option<Kind>) -> Vec<Decoded> {
    let mut free = c.active();
    let mut out = Vec::new();
    let wanted = |k| only.is_none_or(|o| o == k);
    let mut take = |d: Option<Decoded>, free: &mut Vec<usize>| {
        if let Some(d) = d {
            free.retain(|l| d.lines.iter().all(|x| x.0 != *l));
            out.push(d);
        }
    };
    if wanted(Kind::I2c) {
        take(find_i2c(c, &free), &mut free);
    }
    if wanted(Kind::Spi) {
        take(find_spi(c, &free), &mut free);
    }
    if wanted(Kind::Uart) {
        for line in free.clone() {
            take(find_uart(c, line), &mut free);
        }
    }
    out
}

/// A value change dump, which PulseView and GTKWave open.
pub fn vcd(c: &Capture) -> String {
    let mut out = String::from("$comment MV-DECK ZERO");
    if c.example {
        out.push_str(", SIMULATED");
    }
    out.push_str(" $end\n$timescale 1 ns $end\n$scope module probe $end\n");
    let name = |l: usize| char::from(b'!' + l as u8);
    for l in 0..LINES {
        let _ = writeln!(out, "$var wire 1 {} D{l} $end", name(l));
    }
    out.push_str("$upscope $end\n$enddefinitions $end\n");
    let time = |i: usize| i as u128 * 1_000_000_000 / u128::from(c.rate.max(1));
    let mut before: Option<u8> = None;
    for (i, s) in c.samples.iter().enumerate() {
        let changed = before.map_or(0xFF, |b| b ^ s);
        if changed != 0 {
            let _ = writeln!(out, "#{}", time(i));
            for l in (0..LINES).filter(|l| changed >> l & 1 != 0) {
                let _ = writeln!(out, "{}{}", s >> l & 1, name(l));
            }
        }
        before = Some(*s);
    }
    let _ = writeln!(out, "#{}", time(c.samples.len()));
    out
}

/// What was understood, one line for each mark.
pub fn csv(c: &Capture, all: &[Decoded]) -> String {
    let mut out = String::from("time_us,protocol,signal,line,text,damaged\n");
    for d in all {
        for m in &d.marks {
            let signal = d.lines.iter().find(|l| l.0 == m.line).map_or("", |l| l.1);
            let us = m.from as f64 * 1e6 / f64::from(c.rate.max(1));
            let text = m.text.replace('"', "\"\"");
            let _ = writeln!(
                out,
                "{us:.2},{},{signal},D{},\"{text}\",{}",
                d.kind.name(),
                m.line,
                u8::from(m.bad)
            );
        }
    }
    out
}

/// An invented capture: a flash chip's identity on SPI, a motion sensor on
/// I²C and a computer starting on a serial line.
pub fn example() -> Capture {
    const RATE: u32 = 1_000_000;
    let mut s = vec![0b1111_0010u8; 4_096];
    let mut set = |line: usize, from: usize, to: usize, high: bool| {
        for v in &mut s[from..to] {
            *v = *v & !(1 << line) | u8::from(high) << line;
        }
    };
    // SPI: CS on 1, CLK on 2, MOSI on 3, MISO on 0. 100 kHz.
    set(3, 0, 4_096, false);
    set(1, 300, 300 + 32 * 10 + 20, false);
    for (k, (out, back)) in [(0x9F, 0x00), (0, 0xEF), (0, 0x40), (0, 0x18)]
        .into_iter()
        .enumerate()
    {
        for b in 0..8 {
            let at = 310 + (k * 8 + b) * 10;
            set(3, at, at + 10, out >> (7 - b) & 1 != 0);
            set(0, at, at + 10, back >> (7 - b) & 1 != 0);
            set(2, at + 5, at + 10, true);
        }
    }
    // I²C: SCL on 4, SDA on 5. Asks the sensor at 0x68 who it is.
    let mut at = 900;
    let mut bit = |v: bool, at: &mut usize| {
        set(4, *at, *at + 5, false);
        set(5, *at + 1, *at + 11, v);
        set(4, *at + 5, *at + 10, true);
        *at += 10;
    };
    let mut starts = Vec::new();
    for part in [&[0xD0u8, 0x75][..], &[0xD1, 0x70][..]] {
        starts.push(at);
        at += 10;
        for (k, byte) in part.iter().enumerate() {
            for b in (0..8).rev() {
                bit(byte >> b & 1 != 0, &mut at);
            }
            // The last byte read is not acknowledged.
            bit(part[0] == 0xD1 && k == 1, &mut at);
        }
        bit(true, &mut at);
    }
    // The first start, the repeated one and the stop.
    set(5, starts[0], starts[0] + 11, false);
    set(4, starts[0], starts[0] + 10, true);
    set(5, starts[1], starts[1] + 5, true);
    set(5, starts[1] + 5, starts[1] + 11, false);
    set(4, starts[1], starts[1] + 10, true);
    set(5, at - 9, at + 3, false);
    set(4, at - 10, at - 5, false);
    set(4, at - 5, 4_096, true);
    set(5, at + 3, 4_096, true);
    // A serial line at 115 200 baud.
    let mut t = 2_300.0f64;
    let bit = f64::from(RATE) / 115_200.0;
    for byte in b"U-Boot 2026.01\r\n" {
        let frame = u16::from(*byte) << 1 | 1 << 9;
        for k in 0..10 {
            let next = t + bit;
            set(6, t as usize, next as usize, frame >> k & 1 != 0);
            t = next;
        }
        t += 12.0;
    }
    Capture {
        rate: RATE,
        samples: s,
        example: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(d: &Decoded, line: usize) -> Vec<&str> {
        let on = d.marks.iter().filter(|m| m.line == line);
        on.map(|m| m.text.as_str()).collect()
    }

    #[test]
    fn the_example_is_understood_without_help() {
        let c = example();
        let all = understand(&c, None);
        let kinds: Vec<_> = all.iter().map(|d| d.kind).collect();
        assert_eq!(kinds, [Kind::I2c, Kind::Spi, Kind::Uart]);
        assert_eq!(all[0].lines, [(4, "SCL"), (5, "SDA")]);
        assert_eq!(
            said(&all[0], 5),
            ["S", "68 W", "75", "Sr", "68 R", "70 N", "P"]
        );
        assert_eq!(
            all[1].lines,
            [(1, "CS"), (2, "CLK"), (3, "MOSI"), (0, "MISO")]
        );
        assert_eq!(said(&all[1], 3), ["9F", "00", "00", "00"]);
        assert_eq!(said(&all[1], 0), ["00", "EF", "40", "18"]);
        assert_eq!((all[2].baud, all[2].lines[0].0), (115_200, 6));
        assert_eq!(said(&all[2], 6).concat(), "U-Boot·2026.010D0A");
        assert!(all.iter().all(|d| bad(&d.marks) == 0), "{all:?}");
        assert_eq!(understand(&c, Some(Kind::Spi)).len(), 1);
    }

    fn serial(rate: u32, baud: f64, bytes: &[u8]) -> Capture {
        let bit = f64::from(rate) / baud;
        let mut samples = vec![1u8; (bit * 20.0) as usize];
        let mut t = samples.len() as f64;
        for b in bytes {
            let frame = u16::from(*b) << 1 | 1 << 9;
            for k in 0..10 {
                t += bit;
                samples.resize(t as usize, (frame >> k & 1) as u8);
            }
        }
        samples.resize(samples.len() + (bit * 20.0) as usize, 1);
        Capture {
            rate,
            samples,
            example: false,
        }
    }

    #[test]
    fn serial_speeds_are_found_even_when_the_clock_is_off() {
        for baud in [9_600u32, 57_600, 115_200] {
            for off in [0.98, 1.0, 1.02] {
                let c = serial(5_000_000, f64::from(baud) * off, b"The quick brown fox");
                let all = understand(&c, None);
                assert_eq!((all.len(), all[0].baud), (1, baud), "{off}");
                assert_eq!(said(&all[0], 0).concat(), "The·quick·brown·fox");
            }
        }
        // Three samples in a bit are too few to say anything.
        assert!(understand(&serial(100_000, 31_250.0, b"UUUU"), None).is_empty());
    }

    #[test]
    fn quiet_noisy_and_tiny_captures_say_nothing() {
        for samples in [vec![], vec![0], vec![0xFF; 50], vec![0, 0xFF]] {
            let c = Capture {
                rate: 1_000_000,
                samples,
                example: false,
            };
            assert!(understand(&c, None).is_empty());
            let _ = (vcd(&c), csv(&c, &[]));
        }
        let mut x = 1u32;
        let samples = (0..20_000).map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        });
        let c = Capture {
            rate: 1_000_000,
            samples: samples.collect(),
            example: false,
        };
        assert!(understand(&c, None).is_empty());
    }

    #[test]
    fn a_silent_address_and_a_missing_stop_bit_are_marked() {
        let mut c = example();
        // Nobody pulls SDA low for the first acknowledge.
        let first = i2c(&c, 4, 5)[1].to - 1;
        for s in &mut c.samples[first - 4..first + 5] {
            *s |= 1 << 5;
        }
        let m = &i2c(&c, 4, 5)[1];
        assert_eq!((m.text.as_str(), m.bad), ("68 W N", true));
        let mut c = serial(1_000_000, 10_000.0, b"A");
        let n = c.samples.len();
        c.samples[n - 2_050..n - 2_000].fill(0);
        assert!(uart(&c, 0, 10_000)[0].bad);
    }

    #[test]
    fn files_hold_every_change() {
        let c = example();
        let v = vcd(&c);
        assert!(v.starts_with("$comment MV-DECK ZERO, SIMULATED $end"));
        let changes = v.lines().filter(|l| l.starts_with(['0', '1'])).count();
        let edges: usize = (0..LINES).map(|l| c.edges(l).len()).sum();
        assert_eq!(changes, edges + LINES);
        assert!(v.ends_with("#4096000\n"));
        let t = csv(&c, &understand(&c, None));
        assert!(t.contains(",I²C,SDA,D5,\"68 W\",0\n"), "{t}");
    }
}
