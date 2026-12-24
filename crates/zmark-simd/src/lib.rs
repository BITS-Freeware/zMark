//! Cross-ISA vector scans and Stage-1 structural classifiers for zMark.
//!
//! The zMark core forbids `unsafe` code, and stable Rust still needs it
//! to load a vector or call a vector instruction. So the vector code
//! lives here, in an optional crate behind a safe interface
//! (decision 0087). Every function gives the exact same answer as its
//! byte-at-a-time scalar reference, which is what this crate uses where
//! it has no vector code.
//!
//! - **x86-64 (little-endian, with SSE2):** runtime per-function
//!   dispatch via private `OnceLock` selecting AVX2 (`32 B` / `64 B`
//!   stride), SSSE3 (`16 B` nibble LUTs), or SSE2 fallback (no AVX-512).
//! - **AArch64 (little-endian, with NEON):** portable ARMv8.0-A 128-bit
//!   NEON (`16 B` searches and `4 × 16 B` 64-byte Stage-1 blocks with
//!   explicit 1-bit-per-byte compression; no SVE or SME).
//! - **Everywhere else**, including WebAssembly, big-endian targets, or
//!   builds with SSE2/NEON disabled: a byte at a time.
//!
//! ```
//! let text = b"one line\nanother";
//! assert_eq!(zmark_simd::find_line_end(text, 0), 8);
//! assert_eq!(zmark_simd::find_html_special(b"a <b> c", 0), 2);
//!
//! let mut table = [false; 256];
//! table[usize::from(b'*')] = true;
//! let set = zmark_simd::ByteSet::new(&table);
//! assert_eq!(set.find(b"plain *emphasis*", 0), 6);
//!
//! assert_eq!(zmark_simd::find_gfm_autolink_bigram(b"visit www.example.com", 0), 6);
//! assert_eq!(zmark_simd::find_table_pipe(br"a\|b|c", 0), 4);
//! assert_eq!(zmark_simd::find_table_cell_end(br"a\|b|c", 0), (4, true));
//!
//! let mut blocks = [zmark_simd::Stage1Block::default(); 1];
//! assert_eq!(zmark_simd::classify_tile_64(b"a *b* <c>\n", &mut blocks, false), 1);
//! assert_eq!(blocks[0].line_end, 1 << 9);
//!
//! let mut html_masks = [0u64; 1];
//! assert_eq!(zmark_simd::html_special_masks(b"a <b & c>", &mut html_masks), 1);
//! assert_eq!(html_masks[0], (1 << 2) | (1 << 5) | (1 << 8));
//!
//! let mut pipe_masks = [0u64; 1];
//! let mut has_escaped = false;
//! assert_eq!(zmark_simd::table_pipe_masks(br"a\|b|c", &mut pipe_masks, &mut has_escaped), 1);
//! assert_eq!(pipe_masks[0], 1 << 4);
//! assert!(has_escaped);
//! ```

#![no_std]
#![deny(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(all(
    target_arch = "x86_64",
    target_feature = "sse2",
    target_endian = "little"
))]
extern crate std;

/// Searches `$bytes`, which is at least sixteen bytes long, sixteen
/// bytes at a time from `$from`. `$bits` gives, for the window that
/// starts at `$at`, `1 << $shift` bits for each byte of the window,
/// all set where the byte is a hit and clear where it is not.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
))]
macro_rules! search {
    ($bytes:expr, $from:expr, $shift:expr, $at:ident => $bits:expr) => {{
        let len = $bytes.len();
        let from: usize = $from;
        'search: {
            if from >= len {
                break 'search len;
            }
            let mut at = from;
            while at <= len - 16 {
                let $at = at;
                let hits: u64 = $bits;
                if hits != 0 {
                    break 'search at + (hits.trailing_zeros() >> $shift) as usize;
                }
                at += 16;
            }
            if at < len {
                // The last bytes, read as the slice's final sixteen, with
                // the ones before `at` shifted out.
                let $at = len - 16;
                let hits: u64 = $bits >> ((at - (len - 16)) << $shift);
                if hits != 0 {
                    break 'search at + (hits.trailing_zeros() >> $shift) as usize;
                }
            }
            len
        }
    }};
}
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
))]
pub(crate) use search;

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
mod aarch64;
#[cfg(all(
    target_arch = "x86_64",
    target_feature = "sse2",
    target_endian = "little"
))]
mod x86_64;

/// Whether this target has vector searches: little-endian x86-64 with
/// SSE2 and little-endian AArch64 with NEON do. On any other target
/// every search here goes a byte at a time, and a caller with a faster
/// search of its own should keep using it.
pub const VECTORS: bool = cfg!(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
));

/// Builds a 256-entry membership table from a list of bytes.
const fn byte_table(bytes: &[u8]) -> [bool; 256] {
    let mut table = [false; 256];
    let mut i = 0;
    while i < bytes.len() {
        table[bytes[i] as usize] = true;
        i += 1;
    }
    table
}

/// CommonMark inline stop bytes: `\n`, `\r`, `!`, `&`, `*`, `<`, `[`,
/// `\`, `]`, `_`, and `` ` ``.
const CM_INLINE_STOP_BYTES: &[u8] = b"\n\r!&*<[\\]_`";
const CM_INLINE_STOP_TABLE: [bool; 256] = byte_table(CM_INLINE_STOP_BYTES);
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
))]
pub(crate) const CM_INLINE_STOP_SET: ByteSet = ByteSet::new(&CM_INLINE_STOP_TABLE);

/// Union of CommonMark inline stop bytes and HTML special bytes:
/// `\n`, `\r`, `!`, `"`, `&`, `*`, `<`, `>`, `[`, `\`, `]`, `_`, and
/// `` ` ``.
const CM_LINE_STOP_BYTES: &[u8] = b"\n\r!\"&*<>`[\\]_";
const CM_LINE_STOP_TABLE: [bool; 256] = byte_table(CM_LINE_STOP_BYTES);
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
))]
pub(crate) const CM_LINE_STOP_SET: ByteSet = ByteSet::new(&CM_LINE_STOP_TABLE);

#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
))]
const _: () = {
    assert!(CM_INLINE_STOP_SET.fits);
    assert!(CM_LINE_STOP_SET.fits);
};

/// Structural bitmasks for one 64-byte block of input.
///
/// Bit `k` (`0 <= k < 64`) of each field corresponds to byte `k` of the
/// block. For a trailing partial block shorter than 64 bytes, bits at
/// or above the remaining length are zero.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stage1Block {
    /// Line endings and NUL: `\n`, `\r`, or `\0`.
    pub line_end: u64,
    /// CommonMark inline stop bytes: `\n`, `\r`, `!`, `&`, `*`, `<`,
    /// `[`, `\`, `]`, `_`, or `` ` ``.
    pub inline_stop: u64,
    /// HTML special bytes: `&`, `<`, `>`, or `"`.
    pub html_special: u64,
    /// GFM extra triggers when `gfm` is enabled: `@`, `~`, and the
    /// starting byte of lowercase `ww` or `:/` bigrams (including
    /// bigrams that cross a 16-, 32-, or 64-byte boundary into the next
    /// byte of the input slice). Always zero when `gfm` is `false`.
    pub gfm_extra: u64,
}

/// Classifies `bytes` into 64-byte [`Stage1Block`] entries written into
/// `out`, returning the number of blocks written.
///
/// Writes `bytes.len().div_ceil(64).min(out.len())` blocks. Any
/// trailing partial block shorter than 64 bytes is classified without
/// out-of-bounds loads and has its upper unused bits cleared to zero.
/// When `gfm` is `true`, [`Stage1Block::gfm_extra`] marks `@`, `~`, and
/// the starting index of `ww` or `:/` bigrams, checking across 16-, 32-,
/// and 64-byte boundaries against the next byte of `bytes`.
#[inline]
pub fn classify_tile_64(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
    if bytes.is_empty() || out.is_empty() {
        return 0;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    let written = x86_64::classify_tile_64(bytes, out, gfm);
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    let written = aarch64::classify_tile_64(bytes, out, gfm);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
        )
    )))]
    let written = classify_tile_64_scalar(bytes, out, gfm);
    written
}

/// Lean two-mask Stage-1 classifier over 64-byte blocks.
///
/// Writes `bytes.len().div_ceil(64).min(out_line.len()).min(out_stop.len())`
/// entries and returns that block count:
/// - `out_line[b]`: `\n`, `\r`, or `\0` (identical to
///   [`Stage1Block::line_end`]).
/// - `out_stop[b]`: union of CommonMark inline stop bytes and HTML
///   special bytes (`\n`, `\r`, `!`, `"`, `&`, `*`, `<`, `>`, `[`, `\`,
///   `]`, `_`, `` ` ``; identical to `inline_stop | html_special`).
///
/// For any trailing partial block shorter than 64 bytes, bits at or
/// above the remaining length are zero.
#[inline]
pub fn classify_line_and_stop(bytes: &[u8], out_line: &mut [u64], out_stop: &mut [u64]) -> usize {
    if bytes.is_empty() || out_line.is_empty() || out_stop.is_empty() {
        return 0;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    let written = x86_64::classify_line_and_stop(bytes, out_line, out_stop);
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    let written = aarch64::classify_line_and_stop(bytes, out_line, out_stop);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
        )
    )))]
    let written = classify_line_and_stop_scalar(bytes, out_line, out_stop);
    written
}

/// Computes 1-bit-per-byte masks of HTML special bytes (`&`, `<`, `>`,
/// and `"`) in 64-byte blocks written into `out`, returning the number
/// of blocks written.
///
/// Writes `bytes.len().div_ceil(64).min(out.len())` entries. Bit `k`
/// (`0 <= k < 64`) of `out[b]` is set iff `bytes[b * 64 + k]` is `&`,
/// `<`, `>`, or `"`. Any trailing partial block shorter than 64 bytes
/// is classified without out-of-bounds loads and has its upper unused
/// bits cleared to zero.
#[inline]
pub fn html_special_masks(bytes: &[u8], out: &mut [u64]) -> usize {
    if bytes.is_empty() || out.is_empty() {
        return 0;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    let written = x86_64::html_special_masks(bytes, out);
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    let written = aarch64::html_special_masks(bytes, out);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
        )
    )))]
    let written = html_special_masks_scalar(bytes, out);
    written
}

/// Computes 1-bit-per-byte masks of unescaped `|` bytes in 64-byte
/// blocks written into `out_unescaped_pipe`, returning the number of
/// blocks written.
///
/// Writes `bytes.len().div_ceil(64).min(out_unescaped_pipe.len())`
/// entries following the GFM table cell rule
/// (`escaped = ((bs << 1) | carry) & pipe`,
/// `unescaped_pipe = pipe & !escaped`, with `carry` starting at `0` at
/// byte `0`). Any `|` immediately preceded by `\` (including `\|`,
/// `\\|`, and `\\\|`) is treated as escaped rather than using even/odd
/// backslash parity. `*out_has_escaped` is set to `true` iff any
/// escaped `|` occurred within the classified blocks, and `false`
/// otherwise. Any trailing partial block shorter than 64 bytes is
/// classified without out-of-bounds loads and has its upper unused bits
/// cleared to zero.
#[inline]
pub fn table_pipe_masks(
    bytes: &[u8],
    out_unescaped_pipe: &mut [u64],
    out_has_escaped: &mut bool,
) -> usize {
    if bytes.is_empty() || out_unescaped_pipe.is_empty() {
        *out_has_escaped = false;
        return 0;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    let written = x86_64::table_pipe_masks(bytes, out_unescaped_pipe, out_has_escaped);
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    let written = aarch64::table_pipe_masks(bytes, out_unescaped_pipe, out_has_escaped);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
        )
    )))]
    let written = table_pipe_masks_scalar(bytes, out_unescaped_pipe, out_has_escaped);
    written
}

/// The position of the first line ending or NUL at or after `from`:
/// the first `\n`, `\r` or zero byte, or `bytes.len()` when none is.
#[inline]
pub fn find_line_end(bytes: &[u8], from: usize) -> usize {
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return x86_64::find_line_end(bytes, from);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return aarch64::find_line_end(bytes, from);
    }
    scalar(bytes, from, |byte| matches!(byte, b'\n' | b'\r' | 0))
}

/// The position of the first byte at or after `from` that HTML text
/// must escape (`&`, `<`, `>` or `"`), or `bytes.len()` when none is.
#[inline]
pub fn find_html_special(bytes: &[u8], from: usize) -> usize {
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return x86_64::find_html_special(bytes, from);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return aarch64::find_html_special(bytes, from);
    }
    scalar(bytes, from, |byte| {
        matches!(byte, b'&' | b'<' | b'>' | b'"')
    })
}

/// The position of the first index `i >= from` where `bytes[i..]`
/// starts with lowercase `ww` or `:/`, or `bytes.len()` when none does.
///
/// Handles bigrams spanning 16-, 32-, and 64-byte chunk boundaries and
/// short tails cleanly without out-of-bounds loads.
#[inline]
pub fn find_gfm_autolink_bigram(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len || len - from < 2 {
        return len;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    if len >= 17 {
        return x86_64::find_gfm_autolink_bigram(bytes, from);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if len >= 16 {
        return aarch64::find_gfm_autolink_bigram(bytes, from);
    }
    find_gfm_autolink_bigram_scalar(bytes, from)
}

/// The position of the first unescaped `|` at or after `from`, or
/// `bytes.len()` when none is.
///
/// Follows the GFM table cell rule (`escaped_pipe = ((bs << 1) | carry) & pipe`
/// with a 1-bit carry across chunks): any `|` immediately preceded by
/// `\` inside `&bytes[from..]` (including `\|`, `\\|`, and `\\\|`) is
/// escaped. Scanning begins at `from` with carry `0` and never inspects
/// bytes before `from`.
#[inline]
pub fn find_table_pipe(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len {
        return len;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    if len - from >= 16 {
        return x86_64::find_table_pipe(bytes, from);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if len - from >= 16 {
        return aarch64::find_table_pipe(bytes, from);
    }
    find_table_pipe_scalar(bytes, from, false)
}

/// Finds the end of a GFM table cell starting at `from`, returning
/// `(end_index, saw_escaped_pipe)`.
///
/// Stops at the first index `i >= from` where `bytes[i]` is `\n` or an
/// unescaped `|`, or returns `bytes.len()` if neither appears.
/// Following the GFM table cell rule
/// (`escaped_pipe = ((bs << 1) | carry) & pipe` with a 1-bit carry
/// across chunks), any `|` immediately preceded by `\` within
/// `&bytes[from..]` is escaped, while `\n` is never escaped by `\`.
/// `saw_escaped_pipe` is `true` iff at least one escaped `|` occurred
/// strictly before `end_index`. Scanning begins at `from` with carry
/// `0` and never inspects bytes before `from`.
#[inline]
pub fn find_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    let len = bytes.len();
    if from >= len {
        return (len, false);
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    if len - from >= 16 {
        return x86_64::find_table_cell_end(bytes, from);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if len - from >= 16 {
        return aarch64::find_table_cell_end(bytes, from);
    }
    find_table_cell_end_scalar(bytes, from, false, false)
}

/// A set of bytes, with the two sixteen-entry tables a vector lookup
/// reads.
///
/// A byte is split into its high and low four bits, and each half
/// picks an entry of its table; the byte is in the set when the two
/// entries share a bit. Each bit stands for one group of high halves
/// whose bytes have the same low halves, so eight bits cover any set
/// whose bytes fall into at most eight such groups. A set with more is
/// searched a byte at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteSet {
    /// Whether each byte is in the set.
    table: [bool; 256],
    /// For each low half, the groups whose bytes have it.
    pub(crate) low: [u8; 16],
    /// For each high half, its group's bit, or zero.
    pub(crate) high: [u8; 16],
    /// Whether the set fits the tables.
    fits: bool,
}

impl ByteSet {
    /// The set of the bytes `table` marks.
    pub const fn new(table: &[bool; 256]) -> Self {
        // For each high half, the low halves of the set's bytes.
        let mut rows = [0u16; 16];
        let mut byte = 0;
        while byte < 256 {
            if table[byte] {
                rows[byte >> 4] |= 1 << (byte & 15);
            }
            byte += 1;
        }
        let mut groups = [0u16; 8];
        let mut count = 0;
        let mut low = [0u8; 16];
        let mut high = [0u8; 16];
        let mut fits = true;
        let mut half = 0;
        while half < 16 {
            let row = rows[half];
            if row != 0 {
                let mut group = 0;
                while group < count && groups[group] != row {
                    group += 1;
                }
                if group == count {
                    if count == groups.len() {
                        fits = false;
                        break;
                    }
                    groups[count] = row;
                    count += 1;
                }
                high[half] = 1 << group;
                let mut lo = 0;
                while lo < 16 {
                    if row & (1 << lo) != 0 {
                        low[lo] |= 1 << group;
                    }
                    lo += 1;
                }
            }
            half += 1;
        }
        if !fits {
            low = [0; 16];
            high = [0; 16];
        }
        ByteSet {
            table: *table,
            low,
            high,
            fits,
        }
    }

    /// Whether `byte` is in the set.
    #[inline]
    pub const fn contains(&self, byte: u8) -> bool {
        self.table[byte as usize]
    }

    /// The position of the first byte at or after `from` that is in the
    /// set, or `bytes.len()` when none is.
    #[inline]
    pub fn find(&self, bytes: &[u8], from: usize) -> usize {
        #[cfg(all(
            target_arch = "x86_64",
            target_feature = "sse2",
            target_endian = "little"
        ))]
        if self.fits && bytes.len() >= 16 {
            return x86_64::find_in_set(&self.low, &self.high, &self.table, bytes, from);
        }
        #[cfg(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        ))]
        if self.fits && bytes.len() >= 16 {
            return aarch64::find_in_set(&self.low, &self.high, bytes, from);
        }
        scalar(bytes, from, |byte| self.table[usize::from(byte)])
    }
}

/// The byte-at-a-time search every vector search must agree with.
#[inline]
pub(crate) fn scalar(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    match bytes.get(from..) {
        Some(rest) => rest
            .iter()
            .position(|&byte| hit(byte))
            .map_or(bytes.len(), |at| from + at),
        None => bytes.len(),
    }
}

/// Scalar reference for [`classify_tile_64`].
#[cfg(not(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
)))]
fn classify_tile_64_scalar(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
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
            if CM_INLINE_STOP_TABLE[usize::from(byte)] {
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

/// Scalar reference for [`classify_line_and_stop`].
#[cfg(not(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
)))]
fn classify_line_and_stop_scalar(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
) -> usize {
    let blocks = bytes
        .len()
        .div_ceil(64)
        .min(out_line.len())
        .min(out_stop.len());
    for b in 0..blocks {
        let base = b * 64;
        let end = (base + 64).min(bytes.len());
        let mut line = 0u64;
        let mut stop = 0u64;
        for (k, &byte) in bytes[base..end].iter().enumerate() {
            let bit = 1u64 << k;
            if matches!(byte, b'\n' | b'\r' | 0) {
                line |= bit;
            }
            if CM_LINE_STOP_TABLE[usize::from(byte)] {
                stop |= bit;
            }
        }
        out_line[b] = line;
        out_stop[b] = stop;
    }
    blocks
}

/// Scalar reference for [`html_special_masks`].
#[cfg(not(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
)))]
fn html_special_masks_scalar(bytes: &[u8], out: &mut [u64]) -> usize {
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

/// Scalar reference for [`table_pipe_masks`].
#[cfg(not(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
)))]
fn table_pipe_masks_scalar(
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

/// Scalar reference for [`find_gfm_autolink_bigram`].
#[inline]
pub(crate) fn find_gfm_autolink_bigram_scalar(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len || len - from < 2 {
        return len;
    }
    let mut i = from;
    let limit = len - 1;
    while i < limit {
        let b = bytes[i];
        let next = bytes[i + 1];
        if (b == b'w' && next == b'w') || (b == b':' && next == b'/') {
            return i;
        }
        i += 1;
    }
    len
}

/// Scalar reference for [`find_table_pipe`], continuing with `prev_bs`.
#[inline]
pub(crate) fn find_table_pipe_scalar(bytes: &[u8], mut at: usize, mut prev_bs: bool) -> usize {
    let len = bytes.len();
    while at < len {
        let b = bytes[at];
        if b == b'|' {
            if !prev_bs {
                return at;
            }
            prev_bs = false;
        } else {
            prev_bs = b == b'\\';
        }
        at += 1;
    }
    len
}

/// Scalar reference for [`find_table_cell_end`], continuing with
/// `prev_bs` and `saw_escaped`.
#[inline]
pub(crate) fn find_table_cell_end_scalar(
    bytes: &[u8],
    mut at: usize,
    mut prev_bs: bool,
    mut saw_escaped: bool,
) -> (usize, bool) {
    let len = bytes.len();
    while at < len {
        let b = bytes[at];
        if b == b'|' {
            if prev_bs {
                saw_escaped = true;
            } else {
                return (at, saw_escaped);
            }
            prev_bs = false;
        } else if b == b'\n' {
            return (at, saw_escaped);
        } else {
            prev_bs = b == b'\\';
        }
        at += 1;
    }
    (len, saw_escaped)
}
