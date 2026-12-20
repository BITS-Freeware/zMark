//! Fuzz target: the vector searches of zmark-simd (decision 0087) give
//! the same answer as a byte-at-a-time search. The first byte says how
//! many of the bytes after it make up a set; the rest is the text. Each
//! search walks the text from hit to hit, as the engine does, from each
//! of the first seventeen starting points.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_simd::{ByteSet, find_html_special, find_line_end};

fn naive(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    (from..bytes.len())
        .find(|&at| hit(bytes[at]))
        .unwrap_or(bytes.len())
}

/// Walks `bytes` from `start` with `search`, checking every step.
fn walk(bytes: &[u8], start: usize, search: impl Fn(&[u8], usize) -> usize, hit: impl Fn(u8) -> bool) {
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
        walk(text, start, |bytes, from| set.find(bytes, from), |byte| table[usize::from(byte)]);
        walk(text, start, find_line_end, |byte| matches!(byte, b'\n' | b'\r' | 0));
        walk(text, start, find_html_special, |byte| matches!(byte, b'&' | b'<' | b'>' | b'"'));
    }
});
