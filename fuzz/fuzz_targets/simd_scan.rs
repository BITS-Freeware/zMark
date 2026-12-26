//! Fuzz target: every vector search, 64-byte Stage-1 SoA classifier mode,
//! and fused HTML escaper of `zmark-simd` (decisions 0087 and 0103) must
//! match an independent byte-at-a-time scalar reference. The first byte
//! says how many of the bytes after it make up a set; the rest is the text.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_simd::{
    ByteSet, TileBuf, TileMaskMode, TileMasksMut, classify_line_and_stop, classify_tile_64,
    escape_html_into, find_gfm_autolink_bigram, find_html_special, find_line_end,
    find_table_cell_end, find_table_pipe, html_special_masks, table_pipe_masks,
};

fn naive(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    (from..bytes.len())
        .find(|&at| hit(bytes[at]))
        .unwrap_or(bytes.len())
}

/// Walks `bytes` from `start` with `search`, checking every step.
fn walk(
    bytes: &[u8],
    start: usize,
    search: impl Fn(&[u8], usize) -> usize,
    hit: impl Fn(u8) -> bool,
) {
    let mut from = start;
    loop {
        let found = search(bytes, from);
        assert_eq!(found, naive(bytes, from, &hit), "from {from}");
        if found >= bytes.len() {
            break;
        }
        from = found + 1;
    }
}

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

fn naive_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    let mut prev_bs = false;
    let mut saw_escaped = false;
    for (offset, &byte) in bytes.get(from..).unwrap_or(&[]).iter().enumerate() {
        if byte == b'\n' {
            return (from + offset, saw_escaped);
        }
        if byte == b'|' {
            if prev_bs {
                saw_escaped = true;
                prev_bs = false;
            } else {
                return (from + offset, saw_escaped);
            }
        } else {
            prev_bs = byte == b'\\';
        }
    }
    (bytes.len(), saw_escaped)
}

fn is_cm_inline_stop(byte: u8) -> bool {
    matches!(
        byte,
        b'\n' | b'\r' | b'!' | b'&' | b'*' | b'<' | b'[' | b'\\' | b']' | b'_' | b'`'
    )
}

fn is_html_special(byte: u8) -> bool {
    matches!(byte, b'&' | b'<' | b'>' | b'"')
}

fn naive_escape_html(src: &str, out: &mut String) {
    for ch in src.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

fn check_stage1_classifiers(text: &[u8]) {
    let full_blocks = text.len().div_ceil(64);
    for cap in [
        0usize,
        1,
        full_blocks.saturating_sub(1),
        full_blocks,
        full_blocks + 1,
    ] {
        for mode in [
            TileMaskMode::TwoMaskCm,
            TileMaskMode::FourMaskCm,
            TileMaskMode::FourMaskGfm,
        ] {
            let mut got_line = vec![0xDEAD_BEEFu64; cap];
            let mut got_stop = vec![0xCAFE_BABEu64; cap];
            let mut got_html = vec![0x1337_C0DEu64; cap];
            let mut got_gfm = vec![0xFEED_FACEu64; cap];
            let mut out =
                TileMasksMut::four_mask(&mut got_line, &mut got_stop, &mut got_html, &mut got_gfm);
            let written = classify_tile_64(text, &mut out, mode);
            let expected_blocks = full_blocks.min(cap);
            assert_eq!(written, expected_blocks);

            for b in 0..written {
                let base = b * 64;
                let end = (base + 64).min(text.len());
                let mut line_end = 0u64;
                let mut inline_stop = 0u64;
                let mut html_special = 0u64;
                let mut gfm_extra = 0u64;
                for (k, &byte) in text[base..end].iter().enumerate() {
                    let bit = 1u64 << k;
                    if matches!(byte, b'\n' | b'\r' | 0) {
                        line_end |= bit;
                    }
                    if is_cm_inline_stop(byte) {
                        inline_stop |= bit;
                    }
                    if is_html_special(byte) {
                        html_special |= bit;
                    }
                    if mode == TileMaskMode::FourMaskGfm {
                        let is_gfm = matches!(byte, b'@' | b'~')
                            || (base + k + 1 < text.len()
                                && ((byte == b'w' && text[base + k + 1] == b'w')
                                    || (byte == b':' && text[base + k + 1] == b'/')));
                        if is_gfm {
                            gfm_extra |= bit;
                        }
                    }
                }
                assert_eq!(got_line[b], line_end, "line block {b} mode={mode:?}");
                if mode == TileMaskMode::TwoMaskCm {
                    assert_eq!(
                        got_stop[b],
                        inline_stop | html_special,
                        "2-mask stop block {b}"
                    );
                } else {
                    assert_eq!(got_stop[b], inline_stop, "stop block {b} mode={mode:?}");
                    assert_eq!(got_html[b], html_special, "html block {b} mode={mode:?}");
                    assert_eq!(got_gfm[b], gfm_extra, "gfm block {b} mode={mode:?}");
                }
            }
            if mode == TileMaskMode::TwoMaskCm {
                assert!(got_html.iter().all(|&x| x == 0x1337_C0DE));
                assert!(got_gfm.iter().all(|&x| x == 0xFEED_FACE));
            }
        }

        let mut got_line = vec![0u64; cap];
        let mut got_stop = vec![0u64; cap];
        let written = classify_line_and_stop(text, &mut got_line, &mut got_stop);
        assert_eq!(written, full_blocks.min(cap));
        for b in 0..written {
            let base = b * 64;
            let end = (base + 64).min(text.len());
            let mut line = 0u64;
            let mut stop = 0u64;
            for (k, &byte) in text[base..end].iter().enumerate() {
                let bit = 1u64 << k;
                if matches!(byte, b'\n' | b'\r' | 0) {
                    line |= bit;
                }
                if is_cm_inline_stop(byte) || is_html_special(byte) {
                    stop |= bit;
                }
            }
            assert_eq!(got_line[b], line, "classify_line_and_stop line block {b}");
            assert_eq!(got_stop[b], stop, "classify_line_and_stop stop block {b}");
        }

        let mut got_html = vec![0u64; cap];
        let written = html_special_masks(text, &mut got_html);
        assert_eq!(written, full_blocks.min(cap));
        for (b, &mask) in got_html.iter().take(written).enumerate() {
            let base = b * 64;
            let end = (base + 64).min(text.len());
            let mut expected = 0u64;
            for (k, &byte) in text[base..end].iter().enumerate() {
                if is_html_special(byte) {
                    expected |= 1u64 << k;
                }
            }
            assert_eq!(mask, expected, "html_special_masks block {b}");
        }

        let mut got_pipes = vec![0u64; cap];
        let mut has_escaped = true;
        let written = table_pipe_masks(text, &mut got_pipes, &mut has_escaped);
        assert_eq!(written, full_blocks.min(cap));
        let mut prev_bs = false;
        let mut expected_escaped = false;
        for (b, &mask) in got_pipes.iter().take(written).enumerate() {
            let base = b * 64;
            let end = (base + 64).min(text.len());
            let mut expected = 0u64;
            for (k, &byte) in text[base..end].iter().enumerate() {
                if byte == b'|' {
                    if prev_bs {
                        expected_escaped = true;
                    } else {
                        expected |= 1u64 << k;
                    }
                    prev_bs = false;
                } else {
                    prev_bs = byte == b'\\';
                }
            }
            assert_eq!(mask, expected, "table_pipe_masks block {b}");
        }
        assert_eq!(has_escaped, expected_escaped, "table_pipe_masks escaped");
    }

    // Exercise TileBuf mode transitions (`FourMaskGfm -> TwoMaskCm`).
    let mut tile = TileBuf::default();
    assert_eq!(tile.classify(text, TileMaskMode::FourMaskGfm), full_blocks);
    assert!(tile.html().is_some());
    assert!(tile.gfm().is_some());
    assert_eq!(tile.classify(text, TileMaskMode::TwoMaskCm), full_blocks);
    assert!(tile.html().is_none());
    assert!(tile.gfm().is_none());
}

fn check_escape_html(text: &[u8]) {
    let s = String::from_utf8_lossy(text);
    let mut want = String::new();
    naive_escape_html(&s, &mut want);

    for cap in [0usize, s.len(), want.len(), 399, 400, 401] {
        let mut got = String::with_capacity(cap);
        escape_html_into(&s, &mut got);
        assert_eq!(got, want, "escape_html_into cap={cap}");
    }

    let prefix = "pre€";
    let mut want_pre = String::from(prefix);
    want_pre.push_str(&want);
    let mut got_pre = String::with_capacity(prefix.len() + 400);
    got_pre.push_str(prefix);
    escape_html_into(&s, &mut got_pre);
    assert_eq!(got_pre, want_pre, "escape_html_into prefilled");
}

fuzz_target!(|data: &[u8]| {
    let Some((&count, rest)) = data.split_first() else {
        return;
    };
    let (members, text) = rest.split_at(usize::from(count % 33).min(rest.len()));
    let mut table = [false; 256];
    for &byte in members {
        table[usize::from(byte)] = true;
    }
    let set = ByteSet::new(&table);
    for byte in 0..=255u8 {
        assert_eq!(set.contains(byte), table[usize::from(byte)]);
    }
    for start in 0..=text.len().min(17) {
        walk(
            text,
            start,
            |bytes, from| set.find(bytes, from),
            |byte| table[usize::from(byte)],
        );
        walk(text, start, find_line_end, |byte| {
            matches!(byte, b'\n' | b'\r' | 0)
        });
        walk(text, start, find_html_special, is_html_special);

        let mut from = start;
        loop {
            let found = find_gfm_autolink_bigram(text, from);
            assert_eq!(found, naive_gfm_bigram(text, from), "bigram from {from}");
            if found >= text.len() {
                break;
            }
            from = found + 1;
        }

        let mut from = start;
        loop {
            let found = find_table_pipe(text, from);
            assert_eq!(found, naive_table_pipe(text, from), "pipe from {from}");
            if found >= text.len() {
                break;
            }
            from = found + 1;
        }

        let mut from = start;
        loop {
            let got = find_table_cell_end(text, from);
            assert_eq!(
                got,
                naive_table_cell_end(text, from),
                "cell_end from {from}"
            );
            if got.0 >= text.len() {
                break;
            }
            from = got.0 + 1;
        }
    }
    check_stage1_classifiers(text);
    check_escape_html(text);
});
