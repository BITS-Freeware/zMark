//! Every SIMD search and Stage-1 classifier agrees with its plain
//! byte-at-a-time scalar reference across lengths `0..=512`, alignments
//! `0..=31`, every `from` (including past-the-end and `usize::MAX`),
//! chunk boundaries (`15/16`, `31/32`, `63/64`, `79/80`, `95/96`,
//! `127/128`, `255/256`), truncated and asymmetric output slices,
//! backslash-pipe chains, `ww`/`:/` bigrams across boundaries, all 256
//! byte values, every `TileMaskMode`, and pseudo-random inputs.

use zmark_simd::{
    ByteSet, TileMaskMode, TileMasksMut, classify_line_and_stop, classify_tile_64,
    find_gfm_autolink_bigram, find_html_special, find_line_end, find_table_cell_end,
    find_table_pipe, html_special_masks, table_pipe_masks,
};

/// The plain byte-at-a-time answer for single-byte searches.
fn naive(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    (from..bytes.len())
        .find(|&at| hit(bytes[at]))
        .unwrap_or(bytes.len())
}

/// Scalar oracle for four-mask [`classify_tile_64`].
fn naive_classify_four(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
    out_html: &mut [u64],
    out_gfm: &mut [u64],
    gfm: bool,
) -> usize {
    let blocks = bytes
        .len()
        .div_ceil(64)
        .min(out_line.len())
        .min(out_stop.len())
        .min(out_html.len())
        .min(out_gfm.len());
    for b in 0..blocks {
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
        out_line[b] = line_end;
        out_stop[b] = inline_stop;
        out_html[b] = html_special;
        out_gfm[b] = gfm_extra;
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
    let mut fl = vec![0u64; blocks];
    let mut fs = vec![0u64; blocks];
    let mut fh = vec![0u64; blocks];
    let mut fg = vec![0u64; blocks];
    naive_classify_four(bytes, &mut fl, &mut fs, &mut fh, &mut fg, false);
    for b in 0..blocks {
        out_line[b] = fl[b];
        out_stop[b] = fs[b] | fh[b];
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

/// Scalar oracle for [`find_table_pipe`].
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

/// Scalar oracle for [`find_table_cell_end`].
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

fn sets() -> Vec<[bool; 256]> {
    let mut sets = vec![
        table(b"\n\r!&*<[\\]_`"),
        table(b"\n\r!&*<[\\]_`~w:@\"'-.=$"),
        table(b""),
        table(&[0x80, 0xff, 0x00, 0x7f]),
        table(&[0x01, 0x12, 0x23, 0x34, 0x45, 0x56, 0x67, 0x78]),
        table(&[0x01, 0x12, 0x23, 0x34, 0x45, 0x56, 0x67, 0x78, 0x89]),
        table(&(0..16).map(|half| half << 4 | 5).collect::<Vec<u8>>()),
    ];
    sets.push([true; 256]);
    sets
}

const MIRI_LENGTHS: &[usize] = &[
    0, 1, 2, 7, 8, 9, 15, 16, 17, 31, 32, 33, 47, 48, 49, 63, 64, 65, 79, 80, 81, 95, 96, 97, 127,
    128, 129, 192, 257,
];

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

const MAX: usize = 40;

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

const FILLERS: &[u8] = if cfg!(miri) {
    &[b'a', 0x0e, 0xff]
} else {
    &[b'a', b'\t', 0x0b, 0x0e, 0x80, 0xff, 0x01, b'%']
};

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
    let lanes: Vec<usize> = if cfg!(miri) {
        vec![0, 1, 7, 8, 15, 16, 31, 32, 47, 48, 63]
    } else {
        (0..64).collect()
    };
    for &lane in &lanes {
        for byte in 0..=255u8 {
            let mut buf = [b'a'; 64];
            buf[lane] = byte;
            for mode in [TileMaskMode::FourMaskCm, TileMaskMode::FourMaskGfm] {
                let gfm = mode == TileMaskMode::FourMaskGfm;
                let (mut gl, mut gs, mut gh, mut gg) =
                    ([u64::MAX], [u64::MAX], [u64::MAX], [u64::MAX]);
                let (mut wl, mut ws, mut wh, mut wg) =
                    ([u64::MAX], [u64::MAX], [u64::MAX], [u64::MAX]);
                let mut out = TileMasksMut::four_mask(&mut gl, &mut gs, &mut gh, &mut gg);
                assert_eq!(classify_tile_64(&buf, &mut out, mode), 1);
                assert_eq!(
                    naive_classify_four(&buf, &mut wl, &mut ws, &mut wh, &mut wg, gfm),
                    1
                );
                assert_eq!(
                    (gl, gs, gh, gg),
                    (wl, ws, wh, wg),
                    "lane={lane} byte={byte:#x} mode={mode:?}"
                );
            }
            let (mut gl, mut gs, mut wl, mut ws) = ([0u64], [0u64], [0u64], [0u64]);
            let mut gh = [0xDEAD_BEEFu64];
            let mut gg = [0xCAFE_BABEu64];
            let mut out = TileMasksMut::four_mask(&mut gl, &mut gs, &mut gh, &mut gg);
            assert_eq!(classify_tile_64(&buf, &mut out, TileMaskMode::TwoMaskCm), 1);
            assert_eq!(naive_classify_line_and_stop(&buf, &mut wl, &mut ws), 1);
            assert_eq!(gl, wl, "lane={lane} byte={byte:#x}");
            assert_eq!(gs, ws, "lane={lane} byte={byte:#x}");
            assert_eq!(gh, [0xDEAD_BEEF], "TwoMaskCm must not touch html");
            assert_eq!(gg, [0xCAFE_BABE], "TwoMaskCm must not touch gfm");
        }
    }
}

#[test]
fn classify_tile_every_length_and_alignment_and_truncation() {
    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..=257).chain([320, 384, 511, 512]).collect()
    };
    let alignments: Vec<usize> = if cfg!(miri) {
        vec![0, 1, 7, 15, 16, 31]
    } else {
        (0..=31).collect()
    };
    let mut rng = Lcg(0x1234_5678);
    let alphabet: &[u8] = b"abw:/@~\\|\n\r\0!&*<>\"[]_`W0\x80\xff";

    for len in lengths {
        let mut backing = vec![0xFFu8; len + 32];
        let payload: Vec<u8> = (0..len)
            .map(|_| alphabet[(rng.next() as usize) % alphabet.len()])
            .collect();

        for &align in &alignments {
            // Only sweep every alignment for key sizes in non-Miri so runtime stays fast.
            if !cfg!(miri) && align > 0 && len > 135 && !matches!(len, 191..=193 | 255..=257 | 512)
            {
                continue;
            }
            backing[align..align + len].copy_from_slice(&payload);
            let bytes = &mut backing[align..align + len];
            for &(pos, pair) in &[
                (15, *b"ww"),
                (31, *b":/"),
                (63, *b"ww"),
                (79, *b":/"),
                (95, *b"ww"),
                (127, *b":/"),
                (191, *b"ww"),
                (255, *b":/"),
            ] {
                if pos + 1 < len {
                    bytes[pos] = pair[0];
                    bytes[pos + 1] = pair[1];
                }
            }
            let bytes: &[u8] = &backing[align..align + len];
            let needed = len.div_ceil(64);
            let mut caps = vec![0, needed, needed + 2];
            if needed > 1 {
                caps.push(1);
                caps.push(needed - 1);
            }
            caps.sort_unstable();
            caps.dedup();

            for cap in caps {
                for mode in [TileMaskMode::FourMaskCm, TileMaskMode::FourMaskGfm] {
                    let gfm = mode == TileMaskMode::FourMaskGfm;
                    let mut gl = vec![0xDEAD_BEEFu64; cap];
                    let mut gs = vec![0xCAFE_BABEu64; cap.saturating_add(1)];
                    let mut gh = vec![0x1337_C0DEu64; cap];
                    let mut gg = vec![0xFEED_FACEu64; cap.saturating_add(2)];
                    let mut wl = gl.clone();
                    let mut ws = gs.clone();
                    let mut wh = gh.clone();
                    let mut wg = gg.clone();
                    let mut out = TileMasksMut::four_mask(&mut gl, &mut gs, &mut gh, &mut gg);
                    let n_got = classify_tile_64(bytes, &mut out, mode);
                    let n_want =
                        naive_classify_four(bytes, &mut wl, &mut ws, &mut wh, &mut wg, gfm);
                    assert_eq!(
                        n_got, n_want,
                        "len={len} align={align} cap={cap} mode={mode:?}"
                    );
                    assert_eq!(
                        gl, wl,
                        "line len={len} align={align} cap={cap} mode={mode:?}"
                    );
                    assert_eq!(
                        gs, ws,
                        "stop len={len} align={align} cap={cap} mode={mode:?}"
                    );
                    assert_eq!(
                        gh, wh,
                        "html len={len} align={align} cap={cap} mode={mode:?}"
                    );
                    assert_eq!(
                        gg, wg,
                        "gfm len={len} align={align} cap={cap} mode={mode:?}"
                    );
                }

                let mut gl = vec![u64::MAX; cap];
                let mut gs = vec![u64::MAX; cap.saturating_add(1)];
                let mut wl = gl.clone();
                let mut ws = gs.clone();
                let n_got = classify_line_and_stop(bytes, &mut gl, &mut gs);
                let n_want = naive_classify_line_and_stop(bytes, &mut wl, &mut ws);
                assert_eq!(n_got, n_want, "2-mask len={len} align={align} cap={cap}");
                assert_eq!(gl, wl, "2-mask line len={len} align={align} cap={cap}");
                assert_eq!(gs, ws, "2-mask stop len={len} align={align} cap={cap}");

                let mut gh_m = vec![0xAAAA_BBBBu64; cap];
                let mut wh_m = gh_m.clone();
                assert_eq!(
                    html_special_masks(bytes, &mut gh_m),
                    naive_html_special_masks(bytes, &mut wh_m)
                );
                assert_eq!(
                    gh_m, wh_m,
                    "html_special_masks len={len} align={align} cap={cap}"
                );

                let mut gp = vec![0x5555_AAAAu64; cap];
                let mut wp = gp.clone();
                let (mut ge, mut we) = (true, true);
                assert_eq!(
                    table_pipe_masks(bytes, &mut gp, &mut ge),
                    naive_table_pipe_masks(bytes, &mut wp, &mut we)
                );
                assert_eq!(gp, wp, "table_pipe_masks len={len} align={align} cap={cap}");
                assert_eq!(
                    ge, we,
                    "table_pipe_masks esc len={len} align={align} cap={cap}"
                );
            }
        }
    }
}

#[cfg(feature = "alloc")]
#[test]
fn tile_buf_enforces_explicit_mask_mode() {
    let mut buf = zmark_simd::TileBuf::default();
    assert_eq!(buf.mode(), None);
    assert_eq!(buf.html(), None);
    assert_eq!(buf.gfm(), None);

    let gfm_doc = b"hello www.example.com <tag> ~strike~\n";
    let n = buf.classify(gfm_doc, TileMaskMode::FourMaskGfm);
    assert_eq!(n, 1);
    assert_eq!(buf.mode(), Some(TileMaskMode::FourMaskGfm));
    assert!(buf.html().unwrap()[0] != 0);
    assert!(buf.gfm().unwrap()[0] != 0);

    // Switching back to TwoMaskCm hides stale html/gfm arrays.
    let cm_doc = b"plain text\n";
    let n2 = buf.classify(cm_doc, TileMaskMode::TwoMaskCm);
    assert_eq!(n2, 1);
    assert_eq!(buf.mode(), Some(TileMaskMode::TwoMaskCm));
    assert_eq!(buf.html(), None);
    assert_eq!(buf.gfm(), None);
    assert_eq!(buf.line()[0], 1u64 << 10);
}

#[test]
fn gfm_bigram_boundaries_and_lengths() {
    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..260).collect()
    };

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
    assert_eq!(find_table_pipe(b"|", 0), 0);
    assert_eq!(find_table_pipe(b"\\|", 0), 2);
    assert_eq!(find_table_pipe(b"\\\\|", 0), 3);
    assert_eq!(find_table_pipe(b"\\\\\\|", 0), 4);
    assert_eq!(find_table_pipe(b"\\\\\\\\|", 0), 5);
    assert_eq!(find_table_pipe(b"\\|a|", 0), 3);
    assert_eq!(find_table_pipe(b"\\\\|a|", 0), 4);
    assert_eq!(find_table_pipe(b"\\\\\\|a|", 0), 5);

    assert_eq!(find_table_pipe(b"\\|", 1), 1);
    assert_eq!(find_table_cell_end(b"\\|", 1), (1, false));

    assert_eq!(find_table_cell_end(b"a\\|b|c", 0), (4, true));
    assert_eq!(find_table_cell_end(b"a\\\\|b|c", 0), (5, true));
    assert_eq!(find_table_cell_end(b"a\\\\\\|b|c", 0), (6, true));
    assert_eq!(find_table_cell_end(b"a\\|\n|", 0), (3, true));
    assert_eq!(find_table_cell_end(b"a\n\\||", 0), (1, false));
    assert_eq!(find_table_cell_end(b"a\\\nb|", 0), (2, false));
    assert_eq!(find_table_cell_end(b"a|b\\|c", 0), (1, false));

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

    let lengths: Vec<usize> = if cfg!(miri) {
        MIRI_LENGTHS.to_vec()
    } else {
        (0..260).collect()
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
            for mode in [TileMaskMode::FourMaskCm, TileMaskMode::FourMaskGfm] {
                let gfm = mode == TileMaskMode::FourMaskGfm;
                let (mut gl, mut gs, mut gh, mut gg) = (
                    vec![0u64; needed],
                    vec![0u64; needed],
                    vec![0u64; needed],
                    vec![u64::MAX; needed],
                );
                let (mut wl, mut ws, mut wh, mut wg) = (
                    vec![0u64; needed],
                    vec![0u64; needed],
                    vec![0u64; needed],
                    vec![u64::MAX; needed],
                );
                let mut out = TileMasksMut::four_mask(&mut gl, &mut gs, &mut gh, &mut gg);
                assert_eq!(classify_tile_64(&bytes, &mut out, mode), needed);
                assert_eq!(
                    naive_classify_four(&bytes, &mut wl, &mut ws, &mut wh, &mut wg, gfm),
                    needed
                );
                assert_eq!((gl, gs, gh, gg), (wl, ws, wh, wg));
            }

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
            let (mut l, mut s, mut h, mut g) = (
                vec![0u64; n_got],
                vec![0u64; n_got],
                vec![0u64; n_got],
                vec![0u64; n_got],
            );
            let mut out = TileMasksMut::four_mask(&mut l, &mut s, &mut h, &mut g);
            classify_tile_64(&bytes, &mut out, TileMaskMode::FourMaskCm);
            for b in 0..n_got {
                assert_eq!(got[b], h[b], "len={len} block={b}");
            }
        }
    }

    let dense = vec![b'<'; 1024];
    let mut masks = [0u64; 16];
    assert_eq!(html_special_masks(&dense, &mut masks), 16);
    assert_eq!(masks, [u64::MAX; 16]);
}

#[test]
fn table_pipe_masks_chains_boundaries_and_lengths() {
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
        let mut esc = !want_esc;
        assert_eq!(table_pipe_masks(input, &mut got, &mut esc), 1);
        assert_eq!(got[0], want_mask, "input={input:?}");
        assert_eq!(esc, want_esc, "input={input:?}");
    }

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
    let (mut l, mut s, mut h, mut g) = ([0u64; 2], [0u64; 2], [0u64; 2], [0u64; 2]);
    let mut masks = [0u64; 2];
    let mut has_esc = true;

    let mut out = TileMasksMut::four_mask(&mut l, &mut s, &mut h, &mut g);
    assert_eq!(
        classify_tile_64(b"", &mut out, TileMaskMode::FourMaskGfm),
        0
    );
    let mut out_empty = TileMasksMut::four_mask(&mut [], &mut s, &mut h, &mut g);
    assert_eq!(
        classify_tile_64(&bytes, &mut out_empty, TileMaskMode::FourMaskGfm),
        0
    );
    assert_eq!(classify_line_and_stop(b"", &mut l, &mut s), 0);
    assert_eq!(classify_line_and_stop(&bytes, &mut [], &mut s), 0);
    assert_eq!(classify_line_and_stop(&bytes, &mut l, &mut []), 0);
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
            all(target_arch = "wasm32", target_feature = "simd128"),
        )
    ));
    assert_eq!(zmark_simd::VECTORS, expected);
}
