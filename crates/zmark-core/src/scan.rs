//! Finding the next byte of a small set, eight bytes at a time.
//!
//! The parser's hottest loops look for the next line ending and the
//! renderer's for the next byte HTML must escape. Testing a byte at a
//! time costs a load, a compare and a branch per byte per candidate;
//! reading eight bytes as one word and testing every lane at once
//! skips the runs that hold none, which is most of a document. Safe
//! code only: the words are built with `u64::from_le_bytes`.

/// One in every byte lane.
const LO: u64 = 0x0101_0101_0101_0101;
/// The high bit of every byte lane.
const HI: u64 = 0x8080_8080_8080_8080;

/// Nonzero when some byte of `word` is `byte`. Exact as a yes or no:
/// the subtraction's borrow can mark a wrong lane only above a lane
/// that really matched.
#[inline]
fn lanes_equal(word: u64, byte: u8) -> u64 {
    let x = word ^ (LO * u64::from(byte));
    x.wrapping_sub(LO) & !x & HI
}

/// The position of the first byte at or after `from` that is one of
/// `set`, or `bytes.len()` when none is.
#[inline]
pub(crate) fn find_any<const N: usize>(bytes: &[u8], from: usize, set: [u8; N]) -> usize {
    let mut at = from;
    loop {
        // Whole words without a match go by eight bytes at a time.
        while let Some(chunk) = bytes.get(at..at + 8) {
            let word = u64::from_le_bytes(chunk.try_into().expect("eight bytes"));
            if set
                .iter()
                .fold(0, |hits, &byte| hits | lanes_equal(word, byte))
                != 0
            {
                break;
            }
            at += 8;
        }
        // The word holding a match, or the tail, a byte at a time.
        let stop = (at + 8).min(bytes.len());
        while at < stop {
            if set.contains(&bytes[at]) {
                return at;
            }
            at += 1;
        }
        if at >= bytes.len() {
            return bytes.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::find_any;

    /// The plain byte-at-a-time answer.
    fn naive(bytes: &[u8], from: usize, set: &[u8]) -> usize {
        (from..bytes.len())
            .find(|&at| set.contains(&bytes[at]))
            .unwrap_or(bytes.len())
    }

    #[test]
    fn agrees_with_a_byte_at_a_time_search() {
        // Every placement of up to two matches in buffers around the
        // word size, with bytes near the searched ones (a lane one
        // above or below a match is where a borrow could mislead).
        let filler = [b'a', b'\x0b', b'\x0e', 0x80, 0xff, b'\x01'];
        for len in 0..20 {
            for fill in filler {
                for first in 0..=len {
                    for second in first..=len {
                        let mut bytes = vec![fill; len];
                        if first < len {
                            bytes[first] = b'\r';
                        }
                        if second < len {
                            bytes[second] = 0;
                        }
                        for from in 0..=len {
                            assert_eq!(
                                find_any(&bytes, from, [b'\n', b'\r', 0]),
                                naive(&bytes, from, &[b'\n', b'\r', 0]),
                                "{bytes:?} from {from}"
                            );
                            assert_eq!(find_any(&bytes, from, *b"\n"), naive(&bytes, from, b"\n"),);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_byte_value_is_found_in_every_lane() {
        for byte in 0..=255u8 {
            for lane in 0..16 {
                let mut bytes = vec![byte.wrapping_add(1); 16];
                bytes[lane] = byte;
                assert_eq!(find_any(&bytes, 0, [byte]), lane);
            }
        }
    }
}
