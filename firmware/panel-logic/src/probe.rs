//! State machine programs of the probe board, MVZ-PROBE. All eight lines are
//! taken in every cycle, so the state machine's clock is the sample rate.

/// Which program: at once, or after an edge of the state machine's jump pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Now,
    Rising,
    Falling,
}

/// Waits for any word first, so that everything behind it can be ready. Four
/// samples make a word, the first in its lowest byte.
pub fn capture(start: Start) -> pio::Program<32> {
    match start {
        Start::Now => {
            pio::pio_asm!("    pull block", ".wrap_target", "    in pins, 8", ".wrap").program
        }
        Start::Rising => {
            pio::pio_asm!(
                "    pull block",
                "high:",
                "    jmp pin high",
                "low:",
                "    jmp pin go",
                "    jmp low",
                "go:",
                ".wrap_target",
                "    in pins, 8",
                ".wrap",
            )
            .program
        }
        Start::Falling => {
            pio::pio_asm!(
                "    pull block",
                "low:",
                "    jmp pin high",
                "    jmp low",
                "high:",
                "    jmp pin high",
                ".wrap_target",
                "    in pins, 8",
                ".wrap",
            )
            .program
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the program on a line's levels, one for each cycle. Returns the
    /// cycles in which it took a sample.
    fn run(start: Start, pin: &[bool]) -> Vec<usize> {
        let p = capture(start);
        // The word is there.
        assert_eq!(p.code[0], 0x80A0);
        let (mut pc, mut out) = (1u8, Vec::new());
        for (t, high) in pin.iter().enumerate() {
            let op = p.code[usize::from(pc)];
            let mut next = if pc == p.wrap.source {
                p.wrap.target
            } else {
                pc + 1
            };
            match (op >> 13, op >> 5 & 7, op & 31) {
                (0, 0, to) => next = to as u8,
                (0, 6, to) if *high => next = to as u8,
                (0, 6, _) => {}
                (2, 0, 8) => out.push(t),
                _ => panic!("{op:04x}"),
            }
            assert_eq!(op >> 8 & 31, 0, "every instruction takes one cycle");
            pc = next;
        }
        out
    }

    #[test]
    fn sampling_begins_at_the_edge_and_never_pauses() {
        assert_eq!(run(Start::Now, &[false; 5]), [0, 1, 2, 3, 4]);
        for first in [false, true] {
            for start in [Start::Rising, Start::Falling] {
                let after = start == Start::Rising;
                // A level that is there already is not an edge.
                let mut pin = vec![first; 7];
                pin.extend([!after; 6]);
                let edge = pin.len();
                pin.extend([after; 9]);
                let got = run(start, &pin);
                let late = got[0] - edge;
                assert!((1..=3).contains(&late), "{start:?} {late}");
                let all: Vec<_> = (got[0]..pin.len()).collect();
                assert_eq!(got, all, "{start:?}");
            }
        }
        assert!(run(Start::Rising, &[true; 50]).is_empty());
        assert!(run(Start::Falling, &[false; 50]).is_empty());
    }
}
