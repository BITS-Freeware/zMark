//! Every SIMD search and Stage-1 classifier agrees with its plain
//! byte-at-a-time scalar reference: across every length `0..512`, every
//! `from` (including past-the-end and `usize::MAX`), chunk boundaries
//! (`15/16`, `31/32`, `63/64`, `127/128`, `255/256`), backslash-pipe
//! chains, `ww`/`:/` bigrams across boundaries, all 256 byte values,
//! and pseudo-random fuzz inputs.

use zmark_simd::{
    ByteSet, Stage1Block, classify_line_and_stop, classify_tile_64, find_gfm_autolink_bigram,
    find_html_special, find_line_end, find_table_cell_end, find_table_pipe, html_special_masks,
    table_pipe_masks,
};

/// The plain byte-at-a-time answer for single-byte searches.
fn naive(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    (from..bytes.len())
        .find(|&at| hit(bytes[at]))
        .unwrap_or(bytes.len())
}

/// Scalar oracle for [`classify_tile_64`].
fn naive_classify_tile_64(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    for (b, slot) in out.iter_mut().take(blocks).enumerate() {
        let base = b * 64;
        let end = (base + 64).min(bytes.len());
        let mut line_end = 0u64;
        let mut inline_stop = 0u64;
        let mut html_special = 0u64;
        let mut gfm_extra = 0u64;
        for (k, &byte) in bytes[base..end].iter().enumerate() {
            let bit = 1u64 << k;
            if matches!(byte, b'\n' | b'\r' | 0) {
                line_end |= bit;
            }
            if matches!(
                byte,
                b'\n' | b'\r' | b'!' | b'&' | b'*' | b'<' | b'[' | b'\\' | b']' | b'_' | b'`'
            ) {
                inline_stop |= bit;
            }
            if matches!(byte, b'&' | b'<' | b'>' | b'"') {
                html_special |= bit;
            }
            if gfm {
                let is_gfm = matches!(byte, b'@' | b'~')
                    || (base + k + 1 < bytes.len()
                        && ((byte == b'w' && bytes[base + k + 1] == b'w')
                            || (byte == b':' && bytes[base + k + 1] == b'/')));
                if is_gfm {
                    gfm_extra |= bit;
                }
            }
        }
        *slot = Stage1Block {
            line_end,
            inline_stop,
            html_special,
            gfm_extra,
        };
    }
    blocks
}

/// Scalar oracle for [`classify_line_and_stop`].
fn naive_classify_line_and_stop(bytes: &[u8], out_line: &mut [u64], out_stop: &mut [u64]) -> usize {
    let blocks = bytes
        .len()
        .div_ceil(64)
        .min(out_line.len())
        .min(out_stop.len());
    let mut full = vec![Stage1Block::default(); blocks];
    naive_classify_tile_64(bytes, &mut full, false);
    for b in 0..blocks {
        out_line[b] = full[b].line_end;
        out_stop[b] = full[b].inline_stop | full[b].html_special;
    }
    blocks
}

/// Scalar oracle for [`find_gfm_autolink_bigram`].
fn naive_gfm_bigram(bytes: &[u8], from: usize) -> usize {
    if from >= bytes.len() || bytes.len() - from < 2 {
        return bytes.len();
    }
    for i in from..bytes.len() - 1 {
        if (bytes[i] == b'w' && bytes[i + 1] == b'w') || (bytes[i] == b':' && bytes[i + 1] == b'/')
        {
            return i;
        }
    }
    bytes.len()
}

/// Scalar oracle for [`find_table_pipe`] (`escaped_pipe = ((bs << 1) | carry) & pipe`,
/// carry starts at 0 at `from`).
fn naive_table_pipe(bytes: &[u8], from: usize) -> usize {
    let mut prev_bs = false;
    for (offset, &byte) in bytes.get(from..).unwrap_or(&[]).iter().enumerate() {
        if byte == b'|' {
            if !prev_bs {
                return from + offset;
            }
            prev_bs = false;
        } else {
            prev_bs = byte == b'\\';
        }
    }
    bytes.len()
}

/// Scalar oracle for [`find_table_cell_end`] (matches `zmark-ext`'s
/// `scan_cell`).
fn naive_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    let mut prev_bs = false;
    let mut saw_escaped = false;
    for (offset, &byte) in bytes.get(from..).unwrap_or(&[]).iter().enumerate() {
        if byte == b'|' {
            if prev_bs {
                saw_escaped = true;
            } else {
                return (from + offset, saw_escaped);
            }
            prev_bs = false;
        } else if byte == b'\n' {
            return (from + offset, saw_escaped);
        } else {
            prev_bs = byte == b'\\';
        }
    }
    (bytes.len(), saw_escaped)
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

/// Boundary-rich length list used under Miri to cover every vector
/// width (16B, 32B, 64B, 128B) and partial tail without timeouts.
const MIRI_LENGTHS: &[usize] = &[
    0, 1, 2, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 192,
];

/// Calls `check` on every slice of up to `max` bytes of `fill` with up
/// to two bytes replaced by `first` and `second`, from every start.
/// Under Miri, tests the boundary lengths and spots around 16/32/64/128.
fn placements(max: usize, fill: u8, first: u8, second: u8, check: &mut impl FnMut(&[u8], usize)) {
    let lengths: Vec<usize> = if cfg!(miri) {
        vec![0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 128]
    } else {
        (0..=max).collect()
    };
    for len in lengths {
        let spots: Vec<usize> = if cfg!(miri) {
            let mut spots = vec![0, 1, len / 2, len.saturating_sub(1), len];
            spots.retain(|&spot| spot <= len);
            spots.sort_unstable();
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

/// Slices up to this long cover 16B and 32B windows and overlapping tails;
/// 64B and 128B boundaries are checked explicitly below so debug runs stay fast.
const MAX: usize = 40;

/// Checks two-hit placements around 64-byte and 128-byte chunk boundaries.
fn boundary_placements_wide(fill: u8, first: u8, second: u8, check: &mut impl FnMut(&[u8], usize)) {
    let lengths: &[usize] = if cfg!(miri) {
        &[63, 64, 65, 128]
    } else {
        &[63, 64, 65, 72, 96, 127, 128, 129, 140]
    };
    for &len in lengths {
        let mut spots = vec![
            0,
            1,
            15,
            16,
            31,
            32,
            62,
            63,
            64,
            65,
            126,
            127,
            128,
            len.saturating_sub(1),
            len,
        ];
        spots.retain(|&s| s <= len);
        spots.sort_unstable();
        spots.dedup();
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
            }
        }
    }
}

/// Bytes next to the searched ones, where a wrong mask would show.
const FILLERS: &[u8] = if cfg!(miri) {
    &[b'a', 0x0e, 0xff]
} else {
    &[b'a', b'\t', 0x0b, 0x0e, 0x80, 0xff, 0x01, b'%']
};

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
        boundary_placements_wide(fill, b'\r', b'\n', &mut |bytes, from| {
            assert_eq!(
                find_line_end(bytes, from),
                naive(bytes, from, hit),
                "wide {bytes:?} from {from}"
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
            boundary_placements_wide(fill, first, second, &mut |bytes, from| {
                assert_eq!(
                    find_html_special(bytes, from),
                    naive(bytes, from, hit),
                    "wide {bytes:?} from {from}"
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
            boundary_placements_wide(fill, first, last, &mut |bytes, from| {
                assert_eq!(
                    set.find(bytes, from),
                    naive(bytes, from, hit),
                    "wide {bytes:?} from {from}"
                );
            });
        }
    }
}

#[test]
fn classify_tile_all_bytes_every_lane() {
    // Verify every byte value 0..=255 at every lane 0..64 so any nibble
    // or bit-compression bug is immediately caught.
    let lanes: Vec<usize> = if cfg!(miri) {
        vec![0, 1, 7, 8, 15, 16, 31, 32, 47, 48, 63]
    } else {
        (0..64).collect()
    };
    for &lane in &lanes {
        for byte in 0..=255u8 {
            let mut buf = [b'a'; 64];
            buf[lane] = byte;
            for gfm in [false, true] {
                let mut got = [Stage1Block::default(); 1];
                let mut want = [Stage1Block::default(); 1];
                assert_eq!(classify_tile_64(&buf, &mut got, gfm), 1);
                assert_eq!(naive_classify_tile_64(&buf, &mut want, gfm), 1);
                assert_eq!(got, want, "lane={lane} byte={byte:#x} gfm={gfm}");
            }
            let mut got_l = [0u64; 1];
            let mut got_s = [0u64; 1];
            let mut want_l = [0u64; 1];
            let mut want_s = [0u64; 1];
            assert_eq!(classify_line_and_stop(&buf, &mut got_l, &mut got_s), 1);
            assert_eq!(
                naive_classify_line_and_stop(&buf, &mut want_l, &mut want_s),
                1
            );
            assert_eq!(got_l, want_l, "lane={lane} byte={byte:#x}");
            assert_eq!(got_s, want_s, "lane={lane} byte={byte:#x}");
        }
    }
}

#[test]
fn classify_tile_every_length_0_to_512_and_boundaries() {
    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..512).collect()
    };
    let mut rng = Lcg(0x1234_5678);
    let alphabet: &[u8] = b"abw:/@~\\|\n\r\0!&*<>\"[]_`W0\x80\xff";

    for len in lengths {
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            let idx = (rng.next() as usize) % alphabet.len();
            bytes.push(alphabet[idx]);
        }
        // Plant explicit bigrams across 15/16, 31/32, 63/64, 127/128, 255/256.
        for &(pos, pair) in &[
            (15, *b"ww"),
            (31, *b":/"),
            (63, *b"ww"),
            (127, *b":/"),
            (191, *b"ww"),
            (255, *b":/"),
            (319, *b"ww"),
        ] {
            if pos + 1 < len {
                bytes[pos] = pair[0];
                bytes[pos + 1] = pair[1];
            }
        }

        let needed = len.div_ceil(64);
        let sentinel = Stage1Block {
            line_end: 0xDEAD_BEEF,
            inline_stop: 0xCAFE_BABE,
            html_special: 0x1337_C0DE,
            gfm_extra: 0xFEED_FACE,
        };

        // Test full output buffer (+2 sentinel slots), exact, and truncated capacities.
        let mut caps = vec![0, needed, needed + 2];
        if needed > 1 {
            caps.push(1);
            caps.push(needed - 1);
        }
        caps.sort_unstable();
        caps.dedup();

        for cap in caps {
            for gfm in [false, true] {
                let mut got = vec![sentinel; cap];
                let mut want = vec![sentinel; cap];
                let n_got = classify_tile_64(&bytes, &mut got, gfm);
                let n_want = naive_classify_tile_64(&bytes, &mut want, gfm);
                assert_eq!(n_got, n_want, "len={len} cap={cap} gfm={gfm}");
                assert_eq!(got, want, "len={len} cap={cap} gfm={gfm}");
                if !gfm {
                    for blk in &got[..n_got] {
                        assert_eq!(blk.gfm_extra, 0);
                    }
                }
            }

            // Test classify_line_and_stop including asymmetric slice lengths.
            let mut got_l = vec![u64::MAX; cap];
            let mut got_s = vec![u64::MAX; cap.saturating_add(1)];
            let mut want_l = vec![u64::MAX; cap];
            let mut want_s = vec![u64::MAX; cap.saturating_add(1)];
            let n_got = classify_line_and_stop(&bytes, &mut got_l, &mut got_s);
            let n_want = naive_classify_line_and_stop(&bytes, &mut want_l, &mut want_s);
            assert_eq!(n_got, n_want, "2-mask len={len} cap={cap}");
            assert_eq!(got_l, want_l, "2-mask line len={len} cap={cap}");
            assert_eq!(got_s, want_s, "2-mask stop len={len} cap={cap}");

            // Cross-check invariant: 2-mask stop == inline_stop | html_special.
            let mut full = vec![Stage1Block::default(); n_got];
            classify_tile_64(&bytes, &mut full, false);
            for b in 0..n_got {
                assert_eq!(got_l[b], full[b].line_end);
                assert_eq!(got_s[b], full[b].inline_stop | full[b].html_special);
            }
        }
    }
}

#[test]
fn gfm_bigram_boundaries_and_lengths() {
    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..512).collect()
    };

    // Single bigram placed at boundary crossings and edges.
    for len in lengths {
        let mut spots = vec![
            0,
            1,
            14,
            15,
            16,
            17,
            30,
            31,
            32,
            33,
            62,
            63,
            64,
            65,
            126,
            127,
            128,
            129,
            len.saturating_sub(2),
            len.saturating_sub(1),
        ];
        spots.retain(|&p| p < len);
        spots.sort_unstable();
        spots.dedup();

        // No-match slice with near-misses (`W`, `w`, `:`, `/`, `/:`, `Ww`, `wW`).
        let mut near = vec![b'a'; len];
        for (i, slot) in near.iter_mut().enumerate() {
            *slot = match i % 7 {
                0 => b'W',
                1 => b'w',
                2 => b'a',
                3 => b':',
                4 => b'a',
                5 => b'/',
                _ => b':',
            };
        }
        for &from in &spots {
            assert_eq!(
                find_gfm_autolink_bigram(&near, from),
                naive_gfm_bigram(&near, from),
                "near-miss len={len} from={from}"
            );
        }

        // Plant each bigram (`ww`, `:/`) at each interesting position.
        for pair in [*b"ww", *b":/"] {
            for &pos in &spots {
                if pos + 1 >= len {
                    continue;
                }
                let mut buf = vec![b'x'; len];
                buf[pos] = pair[0];
                buf[pos + 1] = pair[1];
                let starts: Vec<usize> = if cfg!(miri) {
                    let mut s = vec![
                        0,
                        pos.saturating_sub(1),
                        pos,
                        pos + 1,
                        len.saturating_sub(1),
                        len,
                    ];
                    s.retain(|&f| f <= len);
                    s.sort_unstable();
                    s.dedup();
                    s
                } else {
                    (0..=len).collect()
                };
                for from in starts {
                    assert_eq!(
                        find_gfm_autolink_bigram(&buf, from),
                        naive_gfm_bigram(&buf, from),
                        "pair={pair:?} len={len} pos={pos} from={from}"
                    );
                }
            }
        }
    }

    // Trailing single `w` or `:` at exact end of slice must never match or read OOB.
    for len in [1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 128] {
        for tail in *b"w:" {
            let mut buf = vec![b'a'; len];
            buf[len - 1] = tail;
            assert_eq!(find_gfm_autolink_bigram(&buf, 0), len);
            assert_eq!(find_gfm_autolink_bigram(&buf, len - 1), len);
        }
    }
}

#[test]
fn table_pipe_and_cell_end_chains_and_boundaries() {
    // Explicit GFM backslash-pipe chains:
    // `|` -> unescaped (0)
    // `\|` -> escaped
    // `\\|` -> escaped (NOT even/odd parity!)
    // `\\\|` -> escaped
    // `\\\\|` -> escaped
    assert_eq!(find_table_pipe(b"|", 0), 0);
    assert_eq!(find_table_pipe(b"\\|", 0), 2);
    assert_eq!(find_table_pipe(b"\\\\|", 0), 3);
    assert_eq!(find_table_pipe(b"\\\\\\|", 0), 4);
    assert_eq!(find_table_pipe(b"\\\\\\\\|", 0), 5);
    assert_eq!(find_table_pipe(b"\\|a|", 0), 3);
    assert_eq!(find_table_pipe(b"\\\\|a|", 0), 4);
    assert_eq!(find_table_pipe(b"\\\\\\|a|", 0), 5);

    // Carry starts at 0 at `from` (never peeks behind `from`).
    assert_eq!(find_table_pipe(b"\\|", 1), 1);
    assert_eq!(find_table_cell_end(b"\\|", 1), (1, false));

    // Cell end with escaped pipes before/after `\n` or unescaped `|`.
    assert_eq!(find_table_cell_end(b"a\\|b|c", 0), (4, true));
    assert_eq!(find_table_cell_end(b"a\\\\|b|c", 0), (5, true));
    assert_eq!(find_table_cell_end(b"a\\\\\\|b|c", 0), (6, true));
    assert_eq!(find_table_cell_end(b"a\\|\n|", 0), (3, true));
    assert_eq!(find_table_cell_end(b"a\n\\||", 0), (1, false));
    assert_eq!(find_table_cell_end(b"a\\\nb|", 0), (2, false));
    assert_eq!(find_table_cell_end(b"a|b\\|c", 0), (1, false));

    // Place every backslash-pipe chain across chunk boundaries 15/16, 31/32, 63/64, 127/128.
    let patterns: &[&[u8]] = &[
        b"|",
        b"\\|",
        b"\\\\|",
        b"\\\\\\|",
        b"\\|x|",
        b"\\\\|x|",
        b"\\\\\\|x|",
        b"\\|\n",
        b"\\\n|",
        b"\n\\|",
    ];
    let boundaries: &[usize] = &[0, 14, 15, 16, 30, 31, 32, 62, 63, 64, 126, 127, 128];

    for &pat in patterns {
        for &pos in boundaries {
            let total = pos + pat.len() + 19;
            let mut buf = vec![b'a'; total];
            buf[pos..pos + pat.len()].copy_from_slice(pat);

            let starts: Vec<usize> = if cfg!(miri) {
                let mut s = vec![0, 1, pos.saturating_sub(1), pos, pos + 1, total];
                s.retain(|&f| f <= total);
                s.sort_unstable();
                s.dedup();
                s
            } else {
                (0..=total).collect()
            };
            for from in starts {
                assert_eq!(
                    find_table_pipe(&buf, from),
                    naive_table_pipe(&buf, from),
                    "pipe pat={pat:?} pos={pos} from={from}"
                );
                assert_eq!(
                    find_table_cell_end(&buf, from),
                    naive_table_cell_end(&buf, from),
                    "cell_end pat={pat:?} pos={pos} from={from}"
                );
            }
        }
    }

    // Every length 0..512 filled with backslashes and a trailing pipe or alternating chains.
    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..512).collect()
    };
    for len in lengths {
        if len > 0 {
            let mut all_bs_then_pipe = vec![b'\\'; len];
            all_bs_then_pipe[len - 1] = b'|';
            assert_eq!(
                find_table_pipe(&all_bs_then_pipe, 0),
                naive_table_pipe(&all_bs_then_pipe, 0),
                "all_bs len={len}"
            );
            assert_eq!(
                find_table_cell_end(&all_bs_then_pipe, 0),
                naive_table_cell_end(&all_bs_then_pipe, 0),
                "all_bs cell_end len={len}"
            );
        }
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
        for _ in 0..if cfg!(miri) { 6 } else { 20 } {
            let len = (random.next() % if cfg!(miri) { 140 } else { 260 }) as usize;
            let bytes: Vec<u8> = (0..len)
                .map(|_| match random.next() % 16 {
                    0 => b'w',
                    1 => b':',
                    2 => b'/',
                    3 => b'\\',
                    4 => b'|',
                    5 => b'\n',
                    6 => (random.next() % 256) as u8,
                    _ => b'a' + (random.next() % 26) as u8,
                })
                .collect();

            let needed = len.div_ceil(64);
            let mut got_cm = vec![Stage1Block::default(); needed];
            let mut want_cm = vec![Stage1Block::default(); needed];
            assert_eq!(classify_tile_64(&bytes, &mut got_cm, false), needed);
            assert_eq!(naive_classify_tile_64(&bytes, &mut want_cm, false), needed);
            assert_eq!(got_cm, want_cm);

            let mut got_gfm = vec![Stage1Block::default(); needed];
            let mut want_gfm = vec![Stage1Block::default(); needed];
            assert_eq!(classify_tile_64(&bytes, &mut got_gfm, true), needed);
            assert_eq!(naive_classify_tile_64(&bytes, &mut want_gfm, true), needed);
            assert_eq!(got_gfm, want_gfm);

            let mut got_l = vec![0u64; needed];
            let mut got_s = vec![0u64; needed];
            let mut want_l = vec![0u64; needed];
            let mut want_s = vec![0u64; needed];
            assert_eq!(
                classify_line_and_stop(&bytes, &mut got_l, &mut got_s),
                needed
            );
            assert_eq!(
                naive_classify_line_and_stop(&bytes, &mut want_l, &mut want_s),
                needed
            );
            assert_eq!(got_l, want_l);
            assert_eq!(got_s, want_s);

            let mut got_html = vec![0u64; needed];
            let mut want_html = vec![0u64; needed];
            assert_eq!(html_special_masks(&bytes, &mut got_html), needed);
            assert_eq!(naive_html_special_masks(&bytes, &mut want_html), needed);
            assert_eq!(got_html, want_html);

            let mut got_pipes = vec![0u64; needed];
            let mut want_pipes = vec![0u64; needed];
            let mut got_esc = false;
            let mut want_esc = false;
            assert_eq!(
                table_pipe_masks(&bytes, &mut got_pipes, &mut got_esc),
                needed
            );
            assert_eq!(
                naive_table_pipe_masks(&bytes, &mut want_pipes, &mut want_esc),
                needed
            );
            assert_eq!(got_pipes, want_pipes);
            assert_eq!(got_esc, want_esc);

            let starts: Vec<usize> = if cfg!(miri) {
                let mut s = vec![0, 1, 15, 16, 31, 32, 63, 64, len / 2, len];
                s.retain(|&f| f <= len);
                s.sort_unstable();
                s.dedup();
                s
            } else {
                (0..=len).collect()
            };
            for from in starts {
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
                assert_eq!(
                    find_gfm_autolink_bigram(&bytes, from),
                    naive_gfm_bigram(&bytes, from)
                );
                assert_eq!(
                    find_table_pipe(&bytes, from),
                    naive_table_pipe(&bytes, from)
                );
                assert_eq!(
                    find_table_cell_end(&bytes, from),
                    naive_table_cell_end(&bytes, from)
                );
            }
        }
    }
}

/// Scalar oracle for [`html_special_masks`].
fn naive_html_special_masks(bytes: &[u8], out: &mut [u64]) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    for (b, slot) in out.iter_mut().take(blocks).enumerate() {
        let base = b * 64;
        let end = (base + 64).min(bytes.len());
        let mut mask = 0u64;
        for (k, &byte) in bytes[base..end].iter().enumerate() {
            if matches!(byte, b'&' | b'<' | b'>' | b'"') {
                mask |= 1u64 << k;
            }
        }
        *slot = mask;
    }
    blocks
}

/// Scalar oracle for [`table_pipe_masks`].
fn naive_table_pipe_masks(
    bytes: &[u8],
    out_unescaped_pipe: &mut [u64],
    out_has_escaped: &mut bool,
) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out_unescaped_pipe.len());
    let mut prev_bs = false;
    let mut saw_escaped = false;
    for (b, slot) in out_unescaped_pipe.iter_mut().take(blocks).enumerate() {
        let base = b * 64;
        let end = (base + 64).min(bytes.len());
        let mut unescaped = 0u64;
        for (k, &byte) in bytes[base..end].iter().enumerate() {
            if byte == b'|' {
                if prev_bs {
                    saw_escaped = true;
                } else {
                    unescaped |= 1u64 << k;
                }
                prev_bs = false;
            } else {
                prev_bs = byte == b'\\';
            }
        }
        *slot = unescaped;
    }
    *out_has_escaped = saw_escaped;
    blocks
}

#[test]
fn html_special_masks_every_length_and_dense() {
    // Every byte value 0..=255 at every lane 0..64.
    let lanes: Vec<usize> = if cfg!(miri) {
        vec![0, 1, 15, 16, 31, 32, 47, 48, 63]
    } else {
        (0..64).collect()
    };
    for &lane in &lanes {
        for byte in 0..=255u8 {
            let mut buf = [b'a'; 64];
            buf[lane] = byte;
            let mut got = [u64::MAX; 1];
            let mut want = [u64::MAX; 1];
            assert_eq!(html_special_masks(&buf, &mut got), 1);
            assert_eq!(naive_html_special_masks(&buf, &mut want), 1);
            assert_eq!(got, want, "lane={lane} byte={byte:#x}");
        }
    }

    // Lengths 0..512 (boundary-rich under Miri) with dense HTML specials,
    // near-miss 1-bit neighbors, and truncated/oversized output buffers.
    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..512).collect()
    };
    let mut rng = Lcg(0xA1B2_C3D4);
    let alphabet: &[u8] = b"&<>\"'$=;?a\xA2\xBC\x00\xff";
    for len in lengths {
        let bytes: Vec<u8> = (0..len)
            .map(|_| alphabet[(rng.next() as usize) % alphabet.len()])
            .collect();
        let needed = len.div_ceil(64);
        let mut caps = vec![0, needed, needed + 2];
        if needed > 1 {
            caps.push(1);
            caps.push(needed - 1);
        }
        caps.sort_unstable();
        caps.dedup();
        for cap in caps {
            let mut got = vec![0xDEAD_BEEF_CAFE_BABEu64; cap];
            let mut want = vec![0xDEAD_BEEF_CAFE_BABEu64; cap];
            let n_got = html_special_masks(&bytes, &mut got);
            let n_want = naive_html_special_masks(&bytes, &mut want);
            assert_eq!(n_got, n_want, "len={len} cap={cap}");
            assert_eq!(got, want, "len={len} cap={cap}");
            // Cross-check against Stage1Block::html_special.
            let mut stage1 = vec![Stage1Block::default(); n_got];
            classify_tile_64(&bytes, &mut stage1, false);
            for b in 0..n_got {
                assert_eq!(got[b], stage1[b].html_special, "len={len} block={b}");
            }
        }
    }

    // All-special dense run (1 KiB = 16 blocks).
    let dense = vec![b'<'; 1024];
    let mut masks = [0u64; 16];
    assert_eq!(html_special_masks(&dense, &mut masks), 16);
    assert_eq!(masks, [u64::MAX; 16]);
}

#[test]
fn table_pipe_masks_chains_boundaries_and_lengths() {
    // Direct GFM backslash-pipe chain checks (`|`, `\|`, `\\|`, `\\\|`, `\\\\|`, `\||`).
    for (input, want_mask, want_esc) in [
        (&b"|"[..], 0b1u64, false),
        (&b"\\|"[..], 0u64, true),
        (&b"\\\\|"[..], 0u64, true),
        (&b"\\\\\\|"[..], 0u64, true),
        (&b"\\\\\\\\|"[..], 0u64, true),
        (&b"\\||"[..], 0b100u64, true),
        (&b"a|b\\|c|d"[..], (1u64 << 1) | (1u64 << 6), true),
        (&b"a|b|c"[..], (1u64 << 1) | (1u64 << 3), false),
        (&b"a\\b\\c"[..], 0u64, false),
    ] {
        let mut got = [u64::MAX; 1];
        // Initialize `esc` to the opposite of `want_esc` to verify clean overwrite.
        let mut esc = !want_esc;
        assert_eq!(table_pipe_masks(input, &mut got, &mut esc), 1);
        assert_eq!(got[0], want_mask, "input={input:?}");
        assert_eq!(esc, want_esc, "input={input:?}");
    }

    // Cross 15/16, 31/32, 63/64, 127/128 boundaries with every chain pattern.
    let patterns: &[&[u8]] = &[
        b"|",
        b"\\|",
        b"\\\\|",
        b"\\\\\\|",
        b"\\|x|",
        b"\\\\|x|",
        b"\\\\\\|x|",
        b"\\||",
        b"|\\|",
    ];
    let boundaries: &[usize] = &[0, 14, 15, 16, 30, 31, 32, 62, 63, 64, 126, 127, 128];
    for &pat in patterns {
        for &pos in boundaries {
            for extra in [0usize, 1, 2, 19] {
                let total = pos + pat.len() + extra;
                let mut buf = vec![b'a'; total];
                buf[pos..pos + pat.len()].copy_from_slice(pat);
                let needed = total.div_ceil(64);
                let mut got = vec![u64::MAX; needed + 1];
                let mut want = vec![u64::MAX; needed + 1];
                let mut got_esc = true;
                let mut want_esc = true;
                let n_got = table_pipe_masks(&buf, &mut got, &mut got_esc);
                let n_want = naive_table_pipe_masks(&buf, &mut want, &mut want_esc);
                assert_eq!(n_got, n_want, "pat={pat:?} pos={pos} extra={extra}");
                assert_eq!(got, want, "pat={pat:?} pos={pos} extra={extra}");
                assert_eq!(got_esc, want_esc, "pat={pat:?} pos={pos} extra={extra}");
            }
        }
    }

    // Lengths 0..512 (boundary-rich under Miri) with truncated/oversized outputs.
    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..512).collect()
    };
    let mut rng = Lcg(0xCAFE_1234);
    let alphabet: &[u8] = b"|\\a \t\n\x80\xff";
    for len in lengths {
        let bytes: Vec<u8> = (0..len)
            .map(|_| alphabet[(rng.next() as usize) % alphabet.len()])
            .collect();
        let needed = len.div_ceil(64);
        let mut caps = vec![0, needed, needed + 2];
        if needed > 1 {
            caps.push(1);
            caps.push(needed - 1);
        }
        caps.sort_unstable();
        caps.dedup();
        for cap in caps {
            let mut got = vec![0xAAAA_5555_AAAA_5555u64; cap];
            let mut want = vec![0xAAAA_5555_AAAA_5555u64; cap];
            let mut got_esc = true;
            let mut want_esc = true;
            let n_got = table_pipe_masks(&bytes, &mut got, &mut got_esc);
            let n_want = naive_table_pipe_masks(&bytes, &mut want, &mut want_esc);
            assert_eq!(n_got, n_want, "len={len} cap={cap}");
            assert_eq!(got, want, "len={len} cap={cap}");
            assert_eq!(got_esc, want_esc, "len={len} cap={cap}");
        }
    }
}

#[test]
fn a_start_past_the_end_finds_nothing() {
    let bytes = [b'a'; 72];
    let set = ByteSet::new(&table(b"a"));
    let mut blocks = [Stage1Block::default(); 2];
    let mut lines = [0u64; 2];
    let mut stops = [0u64; 2];
    let mut masks = [0u64; 2];
    let mut has_esc = true;
    assert_eq!(classify_tile_64(b"", &mut blocks, true), 0);
    assert_eq!(classify_tile_64(&bytes, &mut [], true), 0);
    assert_eq!(classify_line_and_stop(b"", &mut lines, &mut stops), 0);
    assert_eq!(classify_line_and_stop(&bytes, &mut [], &mut stops), 0);
    assert_eq!(classify_line_and_stop(&bytes, &mut lines, &mut []), 0);
    assert_eq!(html_special_masks(b"", &mut masks), 0);
    assert_eq!(html_special_masks(&bytes, &mut []), 0);
    assert_eq!(table_pipe_masks(b"", &mut masks, &mut has_esc), 0);
    assert!(!has_esc);
    has_esc = true;
    assert_eq!(table_pipe_masks(&bytes, &mut [], &mut has_esc), 0);
    assert!(!has_esc);

    for from in [72, 73, usize::MAX] {
        assert_eq!(find_line_end(&bytes, from), 72);
        assert_eq!(find_html_special(&bytes, from), 72);
        assert_eq!(set.find(&bytes, from), 72);
        assert_eq!(set.find(&bytes[..5], from), 5);
        assert_eq!(find_gfm_autolink_bigram(&bytes, from), 72);
        assert_eq!(find_gfm_autolink_bigram(&bytes[..5], from), 5);
        assert_eq!(find_table_pipe(&bytes, from), 72);
        assert_eq!(find_table_pipe(&bytes[..5], from), 5);
        assert_eq!(find_table_cell_end(&bytes, from), (72, false));
        assert_eq!(find_table_cell_end(&bytes[..5], from), (5, false));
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
