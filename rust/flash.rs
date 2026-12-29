//! SPI flash chips: what one calls itself, and what is in its memory.
//! Reading only. Nothing here can write or erase one.

/// The three bytes a chip answers to the command 0x9F.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chip {
    pub id: [u8; 3],
}

impl Chip {
    /// `None` when nothing answered: the lines stayed high or low.
    pub fn new(id: [u8; 3]) -> Option<Self> {
        let dead = id.iter().all(|b| *b == id[0]) && matches!(id[0], 0 | 0xFF);
        (!dead).then_some(Self { id })
    }

    /// The maker, from the JEDEC list.
    pub fn maker(self) -> Option<&'static str> {
        Some(match self.id[0] {
            0x01 => "Infineon (Spansion)",
            0x0B => "XTX",
            0x1C => "EON",
            0x1F => "Renesas (Adesto)",
            0x20 => "Micron or XMC",
            0x5E => "Zbit",
            0x68 => "Boya",
            0x85 => "Puya",
            0x9D => "ISSI",
            0xA1 => "Fudan",
            0xBF => "Microchip (SST)",
            0xC2 => "Macronix",
            0xC8 => "GigaDevice",
            0xEF => "Winbond",
            _ => return None,
        })
    }

    /// Its size, as nearly all makers write it into the third byte.
    pub fn bytes(self) -> Option<u32> {
        if self.id[0] == 0x1F {
            return match self.id[1] & 0x1F {
                n @ 1..=9 => Some(1 << (15 + n)),
                _ => None,
            };
        }
        match self.id[2] {
            n @ 0x10..=0x19 => Some(1 << n),
            0x1A | 0x20 => Some(1 << 26),
            0x1B | 0x21 => Some(1 << 27),
            _ => None,
        }
    }
}

/// Something known in the memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Where the first one is.
    pub at: usize,
    pub what: &'static str,
    /// How many there are.
    pub count: usize,
}

/// Beginning, its place before the start of the thing, on which multiples
/// it can stand, and its name.
const SIGNS: [(&[u8], usize, usize, &str); 19] = [
    (b"\x27\x05\x19\x56", 0, 4, "U-Boot image"),
    (b"\xD0\x0D\xFE\xED", 0, 4, "Device tree"),
    (b"hsqs", 0, 4, "SquashFS"),
    (b"sqsh", 0, 4, "SquashFS"),
    (b"\x85\x19\x01\xE0", 0, 4, "JFFS2"),
    (b"\x85\x19\x02\xE0", 0, 4, "JFFS2"),
    (b"UBI#", 0, 4, "UBI"),
    (b"\x31\x18\x10\x06", 0, 4, "UBIFS"),
    (b"\x1F\x8B\x08", 0, 1, "gzip data"),
    (b"\xFD7zXZ\0", 0, 1, "xz data"),
    (b"PK\x03\x04", 0, 1, "ZIP archive"),
    (b"\x7FELF", 0, 1, "ELF program"),
    (b"ANDROID!", 0, 4, "Android boot image"),
    (b"HDR0", 0, 4, "TRX firmware"),
    (b"_FVH", 40, 8, "UEFI volume"),
    (b"\x5A\xA5\xF0\x0F", 16, 16, "Intel flash layout"),
    (b"U-Boot 20", 0, 1, "U-Boot's version text"),
    (b"-----BEGIN ", 0, 1, "Key or certificate"),
    (b"Linux version ", 0, 1, "Linux kernel text"),
];

/// LZMA has no real signature, only a likely beginning.
fn lzma(d: &[u8]) -> bool {
    d.len() >= 13
        && d[..3] == [0x5D, 0, 0]
        && d[3..5].iter().any(|b| *b != 0)
        && (d[5..13] == [0xFF; 8] || (d[5..9] != [0; 4] && d[9..13] == [0; 4]))
}

/// What is known in there, in the order of the first places.
pub fn inspect(data: &[u8]) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let mut add = |at, what| match out.iter_mut().find(|f| f.what == what) {
        Some(f) => f.count += 1,
        None => out.push(Found { at, what, count: 1 }),
    };
    for i in 0..data.len() {
        // Most of a chip is empty.
        if matches!(data[i], 0xFF) {
            continue;
        }
        let rest = &data[i..];
        for (sign, before, step, what) in SIGNS {
            if rest[0] == sign[0] && rest.starts_with(sign) {
                if let Some(at) = i.checked_sub(before).filter(|a| a.is_multiple_of(step)) {
                    add(at, what);
                }
            }
        }
        if rest[0] == 0x5D && lzma(rest) {
            add(i, "LZMA data");
        }
    }
    out
}

/// The part that is not empty, 0 to 1.
pub fn used(data: &[u8]) -> f64 {
    let full = data.iter().filter(|b| **b != 0xFF).count();
    full as f64 / data.len().max(1) as f64
}

/// Two readings of the same chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compared {
    Same,
    /// The first place where they differ, and how many bytes do.
    Differ {
        at: usize,
        count: usize,
    },
}

pub fn compare(a: &[u8], b: &[u8]) -> Compared {
    let long = a.len().max(b.len());
    let differ = |i: &usize| a.get(*i) != b.get(*i);
    match (0..long).find(differ) {
        None => Compared::Same,
        Some(at) => Compared::Differ {
            at,
            count: (at..long).filter(differ).count(),
        },
    }
}

/// Every byte the same: nothing was read, or the chip is empty.
pub fn blank(data: &[u8]) -> bool {
    data.first()
        .is_none_or(|f| matches!(f, 0 | 0xFF) && data.iter().all(|b| b == f))
}

/// An invented chip of 1 MB, as a small router might have.
pub fn example() -> (Chip, Vec<u8>) {
    let mut d = vec![0xFF; 1 << 20];
    let mut x = 0x2463_0F1Du32;
    let mut noise = |d: &mut [u8]| {
        for b in d {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            *b = (x >> 11) as u8;
        }
    };
    let mut put = |at: usize, long: usize, head: &[u8]| {
        noise(&mut d[at..at + long]);
        d[at..at + head.len()].copy_from_slice(head);
    };
    put(0, 0x1_8000, b"\x10\0\0\xEA");
    put(0x1_2000, 64, b"U-Boot 2026.01 (invented by MV-DECK ZERO)\0");
    put(0x2_0000, 0x4_0000, b"\x27\x05\x19\x56");
    put(
        0x2_0040,
        64,
        b"\x5D\0\0\x80\0\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    );
    put(0x6_0000, 0x7_0000, b"hsqs");
    put(0xF_0000, 0x200, b"hostname=example\0ssid=invented\0\0");
    let id = [0xEF, 0x40, 0x14];
    (Chip { id }, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_say_who_made_them_and_how_large_they_are() {
        let size = |id| Chip::new(id).and_then(Chip::bytes);
        assert_eq!(size([0xEF, 0x40, 0x18]), Some(16 << 20));
        assert_eq!(size([0xC8, 0x40, 0x16]), Some(4 << 20));
        assert_eq!(size([0x20, 0xBA, 0x20]), Some(64 << 20));
        assert_eq!(size([0x1F, 0x85, 0x01]), Some(1 << 20));
        assert_eq!(size([0xEF, 0x40, 0x77]), None);
        assert_eq!(Chip::new([0xFF; 3]), None);
        assert_eq!(Chip::new([0; 3]), None);
        let w = Chip::new([0xEF, 0x40, 0x18]).unwrap();
        assert_eq!(w.maker(), Some("Winbond"));
        assert_eq!(Chip { id: [0x77, 1, 1] }.maker(), None);
    }

    #[test]
    fn known_things_are_found_in_the_example() {
        let (chip, d) = example();
        assert_eq!(chip.bytes(), Some(d.len() as u32));
        let found = inspect(&d);
        let at = |w| found.iter().find(|f| f.what == w).map(|f| f.at);
        assert_eq!(at("U-Boot's version text"), Some(0x1_2000));
        assert_eq!(at("U-Boot image"), Some(0x2_0000));
        assert_eq!(at("LZMA data"), Some(0x2_0040));
        assert_eq!(at("SquashFS"), Some(0x6_0000));
        assert!((0.7..0.9).contains(&used(&d)), "{}", used(&d));
        assert!(!blank(&d));
    }

    #[test]
    fn a_thing_that_is_there_often_is_one_line() {
        let mut d = vec![0xFF; 4_096];
        for at in [64, 1_024, 2_048] {
            d[at..at + 4].copy_from_slice(b"\x85\x19\x02\xE0");
        }
        d[3_001..3_005].copy_from_slice(b"\x85\x19\x02\xE0"); // not on a multiple
        let what = "JFFS2";
        assert_eq!(
            inspect(&d),
            [Found {
                at: 64,
                what,
                count: 3
            }]
        );
        for d in [&b""[..], b"\x5D", b"\x27\x05", b"_FVH"] {
            assert!(inspect(d).is_empty());
        }
    }

    #[test]
    fn readings_are_compared_byte_by_byte() {
        assert_eq!(compare(b"abc", b"abc"), Compared::Same);
        assert_eq!(
            compare(b"abcd", b"aXcY"),
            Compared::Differ { at: 1, count: 2 }
        );
        assert_eq!(
            compare(b"ab", b"abcd"),
            Compared::Differ { at: 2, count: 2 }
        );
        assert!(blank(&[0xFF; 9]) && blank(&[]) && !blank(&[7; 9]));
    }
}
