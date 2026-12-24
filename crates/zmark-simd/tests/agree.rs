//! Every search agrees with a byte-at-a-time search: on every placement
//! of up to two hits in slices around the vector width, from every
//! starting point, and on pseudo-random slices and sets.

use zmark_simd::{ByteSet, find_html_special, find_line_end};

/// The plain byte-at-a-time answer.
fn naive(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    (from..bytes.len())
        .find(|&at| hit(bytes[at]))
        .unwrap_or(bytes.len())
}

fn table(bytes: &[u8]) -> [bool; 256] {
    let mut table = [false; 256];
    for &byte in bytes {
        table[usize::from(byte)] = true;
    }
    table
}

/// The sets the engine searches for, and sets at the edges of what the
/// tables hold.
fn sets() -> Vec<[bool; 256]> {
    let mut sets = vec![
        // CommonMark's inline special characters.
        table(b"\n\r!&*<[\\]_`"),
        // With GitHub's and the other built-in extensions' triggers.
        table(b"\n\r!&*<[\\]_`~w:@\"'-.=$"),
        table(b""),
        table(&[0x80, 0xff, 0x00, 0x7f]),
        // Eight groups of high halves: as many as the tables hold.
        table(&[0x01, 0x12, 0x23, 0x34, 0x45, 0x56, 0x67, 0x78]),
        // Nine groups: searched a byte at a time.
        table(&[0x01, 0x12, 0x23, 0x34, 0x45, 0x56, 0x67, 0x78, 0x89]),
        // Sixteen high halves that share one group.
        table(&(0..16).map(|half| half << 4 | 5).collect::<Vec<u8>>()),
    ];
    sets.push([true; 256]);
    sets
}

/// Calls `check` on every slice of up to `max` bytes of `fill` with up
/// to two bytes replaced by `first` and `second`, from every start.
/// Under Miri, which runs far slower, only the lengths and places at
/// the edges of a window.
fn placements(max: usize, fill: u8, first: u8, second: u8, check: &mut impl FnMut(&[u8], usize)) {
    let lengths: Vec<usize> = if cfg!(miri) {
        vec![0, 1, 15, 16, 17, 31, 32, 33]
    } else {
        (0..=max).collect()
    };
    for len in lengths {
        let spots: Vec<usize> = if cfg!(miri) {
            let mut spots = vec![0, 1, len / 2, len.saturating_sub(1), len];
            spots.retain(|&spot| spot <= len);
            spots.dedup();
            spots
        } else {
            (0..=len).collect()
        };
        for &one in &spots {
            for &two in spots.iter().filter(|&&two| two >= one) {
                let mut bytes = vec![fill; len];
                if one < len {
                    bytes[one] = first;
                }
                if two < len {
                    bytes[two] = second;
                }
                for &from in &spots {
                    check(&bytes, from);
                }
                check(&bytes, len + 1);
            }
        }
    }
}

/// Slices up to this long cover a whole window, a partial one, and the
/// overlapping last read.
const MAX: usize = 40;

/// Bytes next to the searched ones, where a wrong mask would show.
const FILLERS: &[u8] = if cfg!(miri) {
    &[b'a', 0x0e, 0xff]
} else {
    &[b'a', b'\t', 0x0b, 0x0e, 0x80, 0xff, 0x01, b'%']
};

#[test]
fn line_ends() {
    let hit = |byte| matches!(byte, b'\n' | b'\r' | 0);
    for &fill in FILLERS {
        placements(MAX, fill, b'\r', 0, &mut |bytes, from| {
            assert_eq!(
                find_line_end(bytes, from),
                naive(bytes, from, hit),
                "{bytes:?} from {from}"
            );
        });
        placements(MAX, fill, b'\n', b'\n', &mut |bytes, from| {
            assert_eq!(
                find_line_end(bytes, from),
                naive(bytes, from, hit),
                "{bytes:?} from {from}"
            );
        });
    }
}

#[test]
fn html_specials() {
    let hit = |byte| matches!(byte, b'&' | b'<' | b'>' | b'"');
    // `'`, `$`, `>`'s and `<`'s neighbours, and bytes one bit away.
    let fillers: &[u8] = if cfg!(miri) {
        &[b'$', b'=', 0xBC]
    } else {
        &[b'\'', b'$', b'=', b';', b'?', b'.', 0xA2, 0xBC, b'a']
    };
    for &fill in fillers {
        for (first, second) in [(b'&', b'>'), (b'"', b'<')] {
            placements(MAX, fill, first, second, &mut |bytes, from| {
                assert_eq!(
                    find_html_special(bytes, from),
                    naive(bytes, from, hit),
                    "{bytes:?} from {from}"
                );
            });
        }
    }
}

#[test]
fn sets_of_bytes() {
    for marks in sets() {
        let set = ByteSet::new(&marks);
        for byte in 0..=255u8 {
            assert_eq!(set.contains(byte), marks[usize::from(byte)]);
        }
        let hit = |byte: u8| marks[usize::from(byte)];
        let members: Vec<u8> = (0..=255u8).filter(|&byte| hit(byte)).collect();
        let first = members.first().copied().unwrap_or(b'*');
        let last = members.last().copied().unwrap_or(b'*');
        for &fill in FILLERS {
            placements(MAX - 4, fill, first, last, &mut |bytes, from| {
                assert_eq!(
                    set.find(bytes, from),
                    naive(bytes, from, hit),
                    "{bytes:?} from {from}"
                );
            });
        }
    }
}

/// A small deterministic generator, so a failure repeats.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
}

#[test]
fn random_sets_and_slices() {
    let mut random = Lcg(0x5eed);
    for _ in 0..if cfg!(miri) { 6 } else { 300 } {
        // A set of a few bytes, mostly ASCII, sometimes many.
        let size = random.next() % 24;
        let mut marks = [false; 256];
        for _ in 0..size {
            let byte = if random.next() % 4 == 0 {
                random.next() % 256
            } else {
                random.next() % 128
            };
            marks[byte as usize] = true;
        }
        let set = ByteSet::new(&marks);
        for _ in 0..20 {
            let len = (random.next() % 100) as usize;
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    if random.next() % 8 == 0 {
                        (random.next() % 256) as u8
                    } else {
                        b'a' + (random.next() % 26) as u8
                    }
                })
                .collect();
            for from in 0..=len {
                assert_eq!(
                    set.find(&bytes, from),
                    naive(&bytes, from, |byte| marks[usize::from(byte)]),
                    "{marks:?} {bytes:?} from {from}"
                );
                assert_eq!(
                    find_line_end(&bytes, from),
                    naive(&bytes, from, |byte| matches!(byte, b'\n' | b'\r' | 0))
                );
                assert_eq!(
                    find_html_special(&bytes, from),
                    naive(&bytes, from, |byte| matches!(
                        byte,
                        b'&' | b'<' | b'>' | b'"'
                    ))
                );
            }
        }
    }
}

#[test]
fn a_start_past_the_end_finds_nothing() {
    let bytes = [b'a'; 40];
    let set = ByteSet::new(&table(b"a"));
    for from in [40, 41, usize::MAX] {
        assert_eq!(find_line_end(&bytes, from), 40);
        assert_eq!(find_html_special(&bytes, from), 40);
        assert_eq!(set.find(&bytes, from), 40);
        assert_eq!(set.find(&bytes[..5], from), 5);
    }
}

#[test]
fn vectors_flag_matches_compile_time_guards() {
    let expected = cfg!(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
        )
    ));
    assert_eq!(zmark_simd::VECTORS, expected);
}
