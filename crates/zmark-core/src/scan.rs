//! Finding the next byte of a small set, eight bytes at a time.
//!
//! The parser's hottest loops look for the next line ending and the
//! renderer's for the next byte HTML must escape. Testing a byte at a
//! time costs a load, a compare and a branch per byte per candidate;
//! reading eight bytes as one word and testing every lane at once
//! skips the runs that hold none, which is most of a document. Safe
//! code only: the words are built with `u64::from_le_bytes`.
//!
//! With the `simd` feature, on a target the `zmark-simd` crate has
//! vector code for, a slice of sixteen bytes or more is searched there
//! instead, sixteen bytes at a time (decision 0087). Both searches give
//! the same answer, which the tests below and that crate's check.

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

/// Nonzero when some byte of `word` is below `limit`, which is at
/// most 128. Exact as a yes or no, like [`lanes_equal`].
#[inline]
fn lanes_below(word: u64, limit: u8) -> u64 {
    word.wrapping_sub(LO * u64::from(limit)) & !word & HI
}

/// The position of the first line ending or NUL at or after `from`:
/// the first `\n`, `\r` or zero byte, or `bytes.len()` when none is.
///
/// All three sit below every byte of ordinary text, so one test a word
/// (is any lane below `0x0E`?) passes the runs that hold none; a tab or
/// another control byte only sends its word to the byte loop.
#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && bytes.len() >= 16 {
        return zmark_simd::find_line_end(bytes, from);
    }
    find_line_end_in_words(bytes, from)
}

/// [`find_line_end`] eight bytes at a time.
#[inline]
fn find_line_end_in_words(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    loop {
        while let Some(chunk) = bytes.get(at..at + 8) {
            let word = u64::from_le_bytes(chunk.try_into().expect("eight bytes"));
            if lanes_below(word, 0x0E) != 0 {
                break;
            }
            at += 8;
        }
        let stop = (at + 8).min(bytes.len());
        while at < stop {
            if matches!(bytes[at], b'\n' | b'\r' | 0) {
                return at;
            }
            at += 1;
        }
        if at >= bytes.len() {
            return bytes.len();
        }
    }
}

/// The position of the first byte at or after `from` that HTML text
/// must escape (`&`, `<`, `>` or `"`), or `bytes.len()` when none is.
///
/// `"` and `&` differ in one bit, and so do `<` and `>`; with that bit
/// masked off, each pair is a single lane test, so a word costs two
/// tests where four separate bytes would cost four.
#[inline]
pub(crate) fn find_html_special(bytes: &[u8], from: usize) -> usize {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && bytes.len() >= 16 {
        return zmark_simd::find_html_special(bytes, from);
    }
    find_html_special_in_words(bytes, from)
}

/// [`find_html_special`] eight bytes at a time.
#[inline]
fn find_html_special_in_words(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    loop {
        while let Some(chunk) = bytes.get(at..at + 8) {
            let word = u64::from_le_bytes(chunk.try_into().expect("eight bytes"));
            let quote_or_amp = lanes_equal(word & (LO * 0xFB), b'"');
            let angle = lanes_equal(word & (LO * 0xFD), b'<');
            if quote_or_amp | angle != 0 {
                break;
            }
            at += 8;
        }
        let stop = (at + 8).min(bytes.len());
        while at < stop {
            if matches!(bytes[at], b'&' | b'<' | b'>' | b'"') {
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
    use super::{
        find_any, find_html_special, find_html_special_in_words, find_line_end,
        find_line_end_in_words,
    };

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
                            for search in [find_line_end, find_line_end_in_words] {
                                assert_eq!(
                                    search(&bytes, from),
                                    naive(&bytes, from, &[b'\n', b'\r', 0]),
                                    "{bytes:?} from {from}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_line_end_is_found_among_every_other_byte() {
        // Each byte value as filler, with a line ending in each lane:
        // the bytes just under the limit must not hide one, nor stop
        // the search early.
        for fill in (1..=255u8).filter(|fill| !matches!(fill, b'\n' | b'\r')) {
            for end in [b'\n', b'\r', 0] {
                for lane in 0..17 {
                    let mut bytes = vec![fill; 17];
                    bytes[lane] = end;
                    for search in [find_line_end, find_line_end_in_words] {
                        assert_eq!(search(&bytes, 0), lane, "{fill} {end} {lane}");
                        assert_eq!(search(&bytes, lane + 1), 17);
                    }
                }
            }
        }
    }

    #[test]
    fn html_specials_are_the_four_and_no_other_byte() {
        // Every byte value in every lane, alone among every filler: the
        // masked tests must find the four and pass their neighbors
        // (`#` and `'` sit a bit away from `"` and `&`, `=` and `?`
        // from `<` and `>`).
        for byte in 0..=255u8 {
            let special = matches!(byte, b'&' | b'<' | b'>' | b'"');
            for fill in [b'a', b' ', 0x00, 0x7f, 0x80, 0xff, b'#', b'=', b'\'', b'?'] {
                for lane in 0..17 {
                    let mut bytes = vec![fill; 17];
                    bytes[lane] = byte;
                    let expected = if special { lane } else { 17 };
                    for search in [find_html_special, find_html_special_in_words] {
                        assert_eq!(search(&bytes, 0), expected, "{byte} in {fill} at {lane}");
                        assert_eq!(search(&bytes, lane + 1), 17);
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
