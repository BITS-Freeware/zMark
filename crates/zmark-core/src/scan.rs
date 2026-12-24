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

/// The high bit of each lane of `word` that is `byte`. The lowest set
/// bit is exact; the subtraction's borrow can also mark a lane above a
/// lane that really matched, never one below, so the first match is
/// always found where the mask says.
#[inline]
fn lanes_equal(word: u64, byte: u8) -> u64 {
    let x = word ^ (LO * u64::from(byte));
    x.wrapping_sub(LO) & !x & HI
}

/// The index of the lane holding the lowest high bit of `mask`.
#[inline]
fn first_lane(mask: u64) -> usize {
    (mask.trailing_zeros() / 8) as usize
}

/// Searches `bytes` from `from` a word at a time. `hits` gives the
/// high bit of each lane of a word that holds a byte searched for,
/// exact in its lowest set bit (see [`lanes_equal`]), and never marks
/// a lane that is `skipped` unless a lane below it holds a match. Every
/// word ends the search where its mask says, with no byte-at-a-time
/// finish: the last word of a slice is read where the slice ends, with
/// the lanes already searched read as `skipped`, and a slice shorter
/// than a word is read padded with it.
#[inline(always)]
fn search_words(bytes: &[u8], from: usize, skipped: u8, hits: impl Fn(u64) -> u64) -> usize {
    let len = bytes.len();
    let word_at =
        |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"));
    if len < 8 {
        let Some(rest) = bytes.get(from..) else {
            return len;
        };
        let mut padded = [skipped; 8];
        padded[..rest.len()].copy_from_slice(rest);
        let found = hits(u64::from_le_bytes(padded));
        return if found == 0 {
            len
        } else {
            from + first_lane(found)
        };
    }
    // Whole words from `from`, each read without a bounds check of its
    // own.
    let mut at = from;
    for word in bytes.get(from..).unwrap_or_default().chunks_exact(8) {
        let found = hits(u64::from_le_bytes(word.try_into().expect("eight bytes")));
        if found != 0 {
            return at + first_lane(found);
        }
        at += 8;
    }
    if at < len {
        let base = len - 8;
        let searched = u64::MAX >> (64 - 8 * (at - base));
        let found = hits((word_at(base) & !searched) | ((LO * u64::from(skipped)) & searched));
        if found != 0 {
            return base + first_lane(found);
        }
    }
    len
}

/// The position of the first byte at or after `from` that is one of
/// `set`, or `bytes.len()` when none is. `set` leaves out some byte;
/// the highest one it leaves out pads the words read past the search.
#[inline]
pub(crate) fn find_any<const N: usize>(bytes: &[u8], from: usize, set: [u8; N]) -> usize {
    let skipped = (0..=u8::MAX)
        .rev()
        .find(|byte| !set.contains(byte))
        .expect("a set that leaves out some byte");
    search_words(bytes, from, skipped, |word| {
        set.iter()
            .fold(0, |hits, &byte| hits | lanes_equal(word, byte))
    })
}

/// Whether `bytes` holds any byte of `set`: a word search for a set of
/// up to three bytes, a byte loop for a larger one. `skipped` is a byte
/// the set leaves out. The searches are their own, so the searches for
/// fixed sets keep their constant folding.
pub(crate) fn holds_any(bytes: &[u8], set: &[u8], skipped: u8) -> bool {
    let found = match *set {
        [] => return false,
        [a] => search_words(bytes, 0, skipped, |word| lanes_equal(word, a)),
        [a, b] => search_words(bytes, 0, skipped, |word| {
            lanes_equal(word, a) | lanes_equal(word, b)
        }),
        [a, b, c] => search_words(bytes, 0, skipped, |word| {
            lanes_equal(word, a) | lanes_equal(word, b) | lanes_equal(word, c)
        }),
        _ => return bytes.iter().any(|byte| set.contains(byte)),
    };
    found < bytes.len()
}

/// The highest byte `set` leaves out, for [`holds_any`]; zero when it
/// leaves out none.
pub(crate) fn skipped_by(set: &[u8]) -> u8 {
    (0..=u8::MAX)
        .rev()
        .find(|byte| !set.contains(byte))
        .unwrap_or_default()
}

/// The position of the first byte at or after `from` that a bare link
/// destination must look at: a backslash, a parenthesis, or a space or
/// control byte (below `!`), or `bytes.len()` when none is. The control
/// bytes that are not whitespace are ordinary to a destination, and the
/// caller passes them.
#[inline]
pub(crate) fn find_destination_stop(bytes: &[u8], from: usize) -> usize {
    search_words(bytes, from, 0xFF, |word| {
        lanes_equal(word, b'\\')
            | lanes_equal(word, b'(')
            | lanes_equal(word, b')')
            | lanes_below(word, b'!')
    })
}

/// The high bit of each lane of `word` below `limit`, which is at most
/// 128; exact in its lowest set bit, like [`lanes_equal`]. A lane that
/// is 0xFF is never marked and lends no borrow to the lane above it.
#[inline]
fn lanes_below(word: u64, limit: u8) -> u64 {
    word.wrapping_sub(LO * u64::from(limit)) & !word & HI
}

/// The position of the first byte at or after `from` that `marked`
/// marks, or `bytes.len()` when none is: the search for a set too large
/// for lane tests, such as the inline scan's stop bytes. Eight bytes
/// are looked up together, without a branch between them, while none
/// is marked.
#[inline]
pub(crate) fn find_marked(bytes: &[u8], from: usize, marked: &[bool; 256]) -> usize {
    let mut at = from;
    while let Some(chunk) = bytes.get(at..at + 8) {
        if chunk
            .iter()
            .fold(false, |hit, &byte| hit | marked[usize::from(byte)])
        {
            break;
        }
        at += 8;
    }
    while at < bytes.len() && !marked[usize::from(bytes[at])] {
        at += 1;
    }
    at
}

/// The position of the first line ending or NUL at or after `from`:
/// the first `\n`, `\r` or zero byte, or `bytes.len()` when none is.
#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && bytes.len() >= 16 {
        return zmark_simd::find_line_end(bytes, from);
    }
    find_line_end_in_words(bytes, from)
}

/// [`find_line_end`] eight bytes at a time. A line ending and a NUL
/// are all below `\x0E`, so one test passes most words, which hold no
/// byte that low; only a word that does, a line's last or one with a
/// tab, is tested for each of the three.
#[inline]
fn find_line_end_in_words(bytes: &[u8], from: usize) -> usize {
    search_words(bytes, from, 0xFF, |word| {
        if lanes_below(word, 0x0E) == 0 {
            0
        } else {
            lanes_equal(word, b'\n') | lanes_equal(word, b'\r') | lanes_equal(word, 0)
        }
    })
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
    // 0xFF masks to 0xFB and 0xFD, neither a byte the tests look for.
    search_words(bytes, from, 0xFF, |word| {
        lanes_equal(word & (LO * 0xFB), b'"') | lanes_equal(word & (LO * 0xFD), b'<')
    })
}

#[cfg(test)]
mod tests {
    use super::{
        find_any, find_destination_stop, find_html_special, find_html_special_in_words,
        find_line_end, find_line_end_in_words, holds_any, skipped_by,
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
    fn holds_any_finds_each_byte_of_sets_of_every_size() {
        // Every set size the word search and the byte loop take, each
        // searched byte alone in every lane of buffers around the word
        // size, among fillers next to the searched bytes.
        let sets: [&[u8]; 7] = [b"", b"@", b"@~", b"@~]", b"@~]$", b"\xff\x00", b"\x00\x01"];
        for set in sets {
            for len in 0..20 {
                for fill in [b'a', b'?', b'A', b'}', b'\x7f', 0x80, 0xfe] {
                    let mut bytes = vec![fill; len];
                    let skipped = skipped_by(set);
                    assert_eq!(holds_any(&bytes, set, skipped), naive(&bytes, 0, set) < len);
                    for lane in 0..len {
                        for &byte in set {
                            bytes[lane] = byte;
                            assert!(holds_any(&bytes, set, skipped), "{set:?} {bytes:?}");
                            bytes[lane] = fill;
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
    fn a_destination_stops_at_its_bytes_and_no_other() {
        // Every byte value in every lane, alone among fillers on both
        // sides of the limit and of the three bytes: a backslash, a
        // parenthesis, or a byte below `!` stops a bare destination.
        let stops = |byte: u8| matches!(byte, b'\\' | b'(' | b')') || byte < b'!';
        for byte in 0..=255u8 {
            for fill in [b'a', b'!', b'"', b'[', b']', b'\'', b'*', 0x7f, 0x80, 0xff] {
                for len in [1, 7, 8, 9, 17] {
                    for lane in 0..len {
                        let mut bytes = vec![fill; len];
                        bytes[lane] = byte;
                        let expected = if stops(byte) { lane } else { len };
                        for from in 0..=lane {
                            assert_eq!(
                                find_destination_stop(&bytes, from),
                                expected,
                                "{byte} in {fill} at {lane} of {len} from {from}"
                            );
                        }
                        assert_eq!(find_destination_stop(&bytes, lane + 1), len);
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
