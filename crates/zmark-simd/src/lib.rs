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
//! - **WebAssembly (`wasm32`, little-endian, with `simd128`):** portable
//!   128-bit `v128` scans and 64-byte Stage-1 classifiers when compiled
//!   with `-C target-feature=+simd128`.
//! - **Everywhere else**, including default WebAssembly without `simd128`,
//!   big-endian targets, or builds with SSE2/NEON disabled: a byte at a
//!   time.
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
//! let mut line = [0u64; 1];
//! let mut stop = [0u64; 1];
//! let mut html = [0u64; 1];
//! let mut gfm = [0u64; 1];
//! let mut out = zmark_simd::TileMasksMut::four_mask(&mut line, &mut stop, &mut html, &mut gfm);
//! assert_eq!(
//!     zmark_simd::classify_tile_64(b"a *b* <c>\n", &mut out, zmark_simd::TileMaskMode::FourMaskCm),
//!     1
//! );
//! assert_eq!(line[0], 1 << 9);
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

#[cfg(feature = "alloc")]
extern crate alloc;

#[cfg(all(
    target_arch = "x86_64",
    target_feature = "sse2",
    target_endian = "little"
))]
extern crate std;

/// Searches `$bytes`, which is at least sixteen bytes long, sixteen
/// bytes at a time from `$from` using pointer arithmetic (no
/// per-iteration bounds checks). `$bits` gives, for the 16-byte window
/// at raw pointer `$ptr`, `1 << $shift` bits for each byte of the
/// window, all set where the byte is a hit and clear where it is not.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
macro_rules! search_ptr {
    ($bytes:expr, $from:expr, $shift:expr, $ptr:ident => $bits:expr) => {{
        let len = $bytes.len();
        let from: usize = $from;
        'search: {
            if from >= len {
                break 'search len;
            }
            let base = $bytes.as_ptr();
            let limit = len - 16;
            let mut at = from;
            while at <= limit {
                // SAFETY: `at <= len - 16` guarantees 16 readable bytes at `base.add(at)`.
                let $ptr = unsafe { base.add(at) };
                let hits: u64 = $bits;
                if hits != 0 {
                    break 'search at + (hits.trailing_zeros() >> $shift) as usize;
                }
                at += 16;
            }
            if at < len {
                let tail = len - 16;
                // SAFETY: `len >= 16` guarantees 16 readable bytes at `base.add(tail)`.
                let $ptr = unsafe { base.add(tail) };
                let hits: u64 = $bits >> ((at - tail) << $shift);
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
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
pub(crate) use search_ptr;

#[cfg(feature = "alloc")]
mod escape;

#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
mod swar;

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
mod aarch64;
#[cfg(all(
    target_arch = "wasm32",
    target_feature = "simd128",
    target_endian = "little"
))]
mod wasm32;
#[cfg(all(
    target_arch = "x86_64",
    target_feature = "sse2",
    target_endian = "little"
))]
mod x86_64;

/// Whether this target has vector searches: little-endian x86-64 with
/// SSE2, little-endian AArch64 with NEON, and little-endian `wasm32`
/// with `simd128` do. On any other target every search here goes a byte
/// at a time, and a caller with a faster search of its own should keep
/// using it.
pub const VECTORS: bool = cfg!(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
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
pub(crate) const CM_INLINE_STOP_TABLE: [bool; 256] = byte_table(CM_INLINE_STOP_BYTES);

/// Union of CommonMark inline stop bytes and HTML special bytes:
/// `\n`, `\r`, `!`, `"`, `&`, `*`, `<`, `>`, `[`, `\`, `]`, `_`, and
/// `` ` ``.
const CM_LINE_STOP_BYTES: &[u8] = b"\n\r!\"&*<>`[\\]_";
pub(crate) const CM_LINE_STOP_TABLE: [bool; 256] = byte_table(CM_LINE_STOP_BYTES);
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
pub(crate) const CM_LINE_STOP_SET: ByteSet = ByteSet::new(&CM_LINE_STOP_TABLE);

/// Unified 8-bit nibble lookup table classifying `line_end`,
/// `inline_stop`, and `html_special` simultaneously in one `vpshufb` /
/// `vqtbl1q` / `u8x16.swizzle` pair (`cls = UNIFIED_LO[b & 0xF] & UNIFIED_HI[b >> 4]`).
///
/// Bit 7 (`0x80`) is `line_end`, so `movemask` / `bitmask` / `< 0`
/// extracts `line_end` directly without a mask constant.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
pub(crate) const UNIFIED_LO: [u8; 16] = [
    0x90, // 0: \0 (L0=0x80), ` (S6=0x10)
    0x02, // 1: ! (S2=0x02)
    0x40, // 2: " (H2=0x40)
    0x00, // 3
    0x00, // 4
    0x00, // 5
    0x42, // 6: & (S2=0x02 | H2=0x40)
    0x00, // 7
    0x00, // 8
    0x00, // 9
    0x83, // A: \n (L0=0x80 | S0=0x01), * (S2=0x02)
    0x08, // B: [ (S5=0x08)
    0x2C, // C: < (S3=0x04 | H3=0x20), \ (S5=0x08)
    0x89, // D: \r (L0=0x80 | S0=0x01), ] (S5=0x08)
    0x20, // E: > (H3=0x20)
    0x08, // F: _ (S5=0x08)
];

#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
pub(crate) const UNIFIED_HI: [u8; 16] = [
    0x81, // 0x0_: L0=0x80 | S0=0x01
    0x00, // 0x1_
    0x42, // 0x2_: S2=0x02 | H2=0x40
    0x24, // 0x3_: S3=0x04 | H3=0x20
    0x00, // 0x4_
    0x08, // 0x5_: S5=0x08
    0x10, // 0x6_: S6=0x10
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
pub(crate) const UNIFIED_MASK_STOP: u8 = 0x1F;
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
pub(crate) const UNIFIED_MASK_HTML: u8 = 0x60;

#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
const _: () = {
    assert!(CM_LINE_STOP_SET.fits);
    let mut b = 0usize;
    while b < 256 {
        let cls = UNIFIED_LO[b & 0x0F] & UNIFIED_HI[b >> 4];
        let want_line = b == b'\n' as usize || b == b'\r' as usize || b == 0;
        let want_stop = CM_INLINE_STOP_TABLE[b];
        let want_html =
            b == b'&' as usize || b == b'<' as usize || b == b'>' as usize || b == b'"' as usize;
        assert!(((cls & 0x80) != 0) == want_line);
        assert!(((cls & UNIFIED_MASK_STOP) != 0) == want_stop);
        assert!(((cls & UNIFIED_MASK_HTML) != 0) == want_html);
        b += 1;
    }
};

/// Explicit classification mode for [`classify_tile_64`] and [`TileBuf`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileMaskMode {
    /// Two-mask lean CommonMark classification: populates `line`
    /// (`\n`, `\r`, `\0`) and `stop` (`inline_stop | html_special`).
    /// Does not read or write `html` or `gfm`.
    TwoMaskCm,
    /// Four-mask CommonMark classification: populates `line`, `stop`
    /// (CommonMark `inline_stop` only), `html` (`&`, `<`, `>`, `"`),
    /// and writes zeros to `gfm`.
    FourMaskCm,
    /// Four-mask GFM classification: populates `line`, `stop`
    /// (CommonMark `inline_stop` only), `html` (`&`, `<`, `>`, `"`),
    /// and `gfm` (`@`, `~`, and the starting byte of `ww` or `:/`).
    FourMaskGfm,
}

/// Borrowed Structure-of-Arrays output buffers for [`classify_tile_64`].
pub struct TileMasksMut<'a> {
    /// Line endings and NUL: `\n`, `\r`, or `\0`.
    pub line: &'a mut [u64],
    /// Inline stop bytes (`inline_stop | html_special` in
    /// [`TileMaskMode::TwoMaskCm`]; CommonMark `inline_stop` only in
    /// four-mask modes).
    pub stop: &'a mut [u64],
    /// HTML special bytes (`&`, `<`, `>`, `"`) in four-mask modes.
    /// Untouched in [`TileMaskMode::TwoMaskCm`].
    pub html: &'a mut [u64],
    /// GFM extra triggers (`@`, `~`, `ww`, `:/`) in
    /// [`TileMaskMode::FourMaskGfm`], zeroed in
    /// [`TileMaskMode::FourMaskCm`], untouched in
    /// [`TileMaskMode::TwoMaskCm`].
    pub gfm: &'a mut [u64],
}

impl<'a> TileMasksMut<'a> {
    /// Creates a two-mask output view for [`TileMaskMode::TwoMaskCm`].
    #[inline]
    pub fn two_mask(line: &'a mut [u64], stop: &'a mut [u64]) -> Self {
        Self {
            line,
            stop,
            html: &mut [],
            gfm: &mut [],
        }
    }

    /// Creates a four-mask output view for [`TileMaskMode::FourMaskCm`]
    /// or [`TileMaskMode::FourMaskGfm`].
    #[inline]
    pub fn four_mask(
        line: &'a mut [u64],
        stop: &'a mut [u64],
        html: &'a mut [u64],
        gfm: &'a mut [u64],
    ) -> Self {
        Self {
            line,
            stop,
            html,
            gfm,
        }
    }
}

/// Reusable Structure-of-Arrays tile mask buffer with explicit
/// [`TileMaskMode`] validity tracking.
///
/// Readers cannot observe stale `html` or `gfm` masks after a
/// [`TileMaskMode::TwoMaskCm`] fill: [`TileBuf::html`] and
/// [`TileBuf::gfm`] return `None` unless the last classification ran in
/// a four-mask mode.
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, Default)]
pub struct TileBuf {
    line: alloc::vec::Vec<u64>,
    stop: alloc::vec::Vec<u64>,
    html: alloc::vec::Vec<u64>,
    gfm: alloc::vec::Vec<u64>,
    mode: Option<TileMaskMode>,
    blocks: usize,
}

#[cfg(feature = "alloc")]
impl TileBuf {
    /// Classifies `bytes` in `mode`, resizing only the arrays required
    /// by `mode`, and returns the number of 64-byte blocks written.
    #[inline]
    pub fn classify(&mut self, bytes: &[u8], mode: TileMaskMode) -> usize {
        let needed = bytes.len().div_ceil(64);
        if self.line.len() < needed {
            self.line.resize(needed, 0);
        }
        if self.stop.len() < needed {
            self.stop.resize(needed, 0);
        }
        let written = match mode {
            TileMaskMode::TwoMaskCm => {
                let mut out =
                    TileMasksMut::two_mask(&mut self.line[..needed], &mut self.stop[..needed]);
                classify_tile_64(bytes, &mut out, mode)
            }
            TileMaskMode::FourMaskCm | TileMaskMode::FourMaskGfm => {
                if self.html.len() < needed {
                    self.html.resize(needed, 0);
                }
                if self.gfm.len() < needed {
                    self.gfm.resize(needed, 0);
                }
                let mut out = TileMasksMut::four_mask(
                    &mut self.line[..needed],
                    &mut self.stop[..needed],
                    &mut self.html[..needed],
                    &mut self.gfm[..needed],
                );
                classify_tile_64(bytes, &mut out, mode)
            }
        };
        self.mode = Some(mode);
        self.blocks = written;
        written
    }

    /// Returns the active [`TileMaskMode`] of the last classification.
    #[inline]
    pub const fn mode(&self) -> Option<TileMaskMode> {
        self.mode
    }

    /// Returns the number of valid 64-byte blocks from the last
    /// classification.
    #[inline]
    pub const fn blocks(&self) -> usize {
        self.blocks
    }

    /// Returns the active `line` bitmasks (`\n`, `\r`, `\0`).
    #[inline]
    pub fn line(&self) -> &[u64] {
        &self.line[..self.blocks]
    }

    /// Returns the active `stop` bitmasks (`inline_stop | html_special`
    /// in two-mask mode; CommonMark `inline_stop` in four-mask modes).
    #[inline]
    pub fn stop(&self) -> &[u64] {
        &self.stop[..self.blocks]
    }

    /// Returns the active `html` bitmasks iff the last classification
    /// ran in a four-mask mode.
    #[inline]
    pub fn html(&self) -> Option<&[u64]> {
        match self.mode {
            Some(TileMaskMode::FourMaskCm | TileMaskMode::FourMaskGfm) => {
                Some(&self.html[..self.blocks])
            }
            _ => None,
        }
    }

    /// Returns the active `gfm` bitmasks iff the last classification
    /// ran in a four-mask mode.
    #[inline]
    pub fn gfm(&self) -> Option<&[u64]> {
        match self.mode {
            Some(TileMaskMode::FourMaskCm | TileMaskMode::FourMaskGfm) => {
                Some(&self.gfm[..self.blocks])
            }
            _ => None,
        }
    }
}

/// Classifies `bytes` into Structure-of-Arrays 64-byte bitmasks written
/// into `out` according to `mode`, returning the number of blocks
/// written.
///
/// - In [`TileMaskMode::TwoMaskCm`], writes
///   `bytes.len().div_ceil(64).min(out.line.len()).min(out.stop.len())`
///   blocks and never reads or writes `out.html` or `out.gfm`.
/// - In [`TileMaskMode::FourMaskCm`] and [`TileMaskMode::FourMaskGfm`],
///   writes
///   `bytes.len().div_ceil(64).min(out.line.len()).min(out.stop.len()).min(out.html.len()).min(out.gfm.len())`
///   blocks.
///
/// Any trailing partial block shorter than 64 bytes is classified
/// without out-of-bounds loads and has its upper unused bits cleared to
/// zero.
#[inline]
pub fn classify_tile_64(bytes: &[u8], out: &mut TileMasksMut<'_>, mode: TileMaskMode) -> usize {
    if mode == TileMaskMode::TwoMaskCm {
        return classify_line_and_stop(bytes, out.line, out.stop);
    }
    if bytes.is_empty()
        || out.line.is_empty()
        || out.stop.is_empty()
        || out.html.is_empty()
        || out.gfm.is_empty()
    {
        return 0;
    }
    let gfm = mode == TileMaskMode::FourMaskGfm;
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    let written = x86_64::classify_tile_64(bytes, out.line, out.stop, out.html, out.gfm, gfm);
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    let written = aarch64::classify_tile_64(bytes, out.line, out.stop, out.html, out.gfm, gfm);
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    let written = wasm32::classify_tile_64(bytes, out.line, out.stop, out.html, out.gfm, gfm);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
            all(target_arch = "wasm32", target_feature = "simd128"),
        )
    )))]
    let written = classify_tile_64_scalar(bytes, out.line, out.stop, out.html, out.gfm, gfm);
    written
}

/// Lean two-mask Stage-1 classifier over 64-byte blocks.
///
/// Equivalent to [`classify_tile_64`] with [`TileMaskMode::TwoMaskCm`].
/// Writes `bytes.len().div_ceil(64).min(out_line.len()).min(out_stop.len())`
/// entries and returns that block count:
/// - `out_line[b]`: `\n`, `\r`, or `\0`.
/// - `out_stop[b]`: union of CommonMark inline stop bytes and HTML
///   special bytes (`\n`, `\r`, `!`, `"`, `&`, `*`, `<`, `>`, `[`, `\`,
///   `]`, `_`, `` ` ``).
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    let written = wasm32::classify_line_and_stop(bytes, out_line, out_stop);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
            all(target_arch = "wasm32", target_feature = "simd128"),
        )
    )))]
    let written = classify_line_and_stop_scalar(bytes, out_line, out_stop);
    written
}

/// Appends `src` to `out`, escaping HTML special bytes (`&`, `<`, `>`, `"`)
/// to `&amp;`, `&lt;`, `&gt;`, and `&quot;`.
///
/// Uses fused 64-byte SIMD scanning and branch-minimized short-run copying
/// on little-endian x86-64 (AVX2 / SSE2), AArch64 (NEON), and `wasm32`
/// (`simd128`), and a safe byte-at-a-time fallback everywhere else
/// (including big-endian targets and default `wasm32`).
///
/// Preserves valid UTF-8 in `out` even across mid-loop reallocation or OOM
/// unwinds when a multi-byte UTF-8 scalar straddles a 64-byte block seam.
///
/// ```
/// let mut out = String::new();
/// zmark_simd::escape_html_into(r#"a <b & "c">"#, &mut out);
/// assert_eq!(out, "a &lt;b &amp; &quot;c&quot;&gt;");
/// ```
#[cfg(feature = "alloc")]
#[inline]
pub fn escape_html_into(src: &str, out: &mut alloc::string::String) {
    if src.is_empty() {
        return;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    x86_64::escape_html_into(src, out);
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    aarch64::escape_html_into(src, out);
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    wasm32::escape_html_into(src, out);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
            all(target_arch = "wasm32", target_feature = "simd128"),
        )
    )))]
    escape::escape_html_into_scalar(src, out);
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    let written = wasm32::html_special_masks(bytes, out);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
            all(target_arch = "wasm32", target_feature = "simd128"),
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    let written = wasm32::table_pipe_masks(bytes, out_unescaped_pipe, out_has_escaped);
    #[cfg(not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
            all(target_arch = "wasm32", target_feature = "simd128"),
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return wasm32::find_line_end(bytes, from);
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return wasm32::find_html_special(bytes, from);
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    if len >= 16 {
        return wasm32::find_gfm_autolink_bigram(bytes, from);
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    if len - from >= 16 {
        return wasm32::find_table_pipe(bytes, from);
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
    #[cfg(all(
        target_arch = "wasm32",
        target_feature = "simd128",
        target_endian = "little"
    ))]
    if len - from >= 16 {
        return wasm32::find_table_cell_end(bytes, from);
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
    table: [bool; 256],
    pub(crate) low: [u8; 16],
    pub(crate) high: [u8; 16],
    fits: bool,
}

impl ByteSet {
    /// The set of the bytes `table` marks.
    pub const fn new(table: &[bool; 256]) -> Self {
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
        #[cfg(all(
            target_arch = "wasm32",
            target_feature = "simd128",
            target_endian = "little"
        ))]
        if self.fits && bytes.len() >= 16 {
            return wasm32::find_in_set(&self.low, &self.high, bytes, from);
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

/// Scalar reference for four-mask [`classify_tile_64`].
#[cfg(not(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
)))]
fn classify_tile_64_scalar(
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
        out_line[b] = line_end;
        out_stop[b] = inline_stop;
        out_html[b] = html_special;
        out_gfm[b] = gfm_extra;
    }
    blocks
}

/// Scalar reference for [`classify_line_and_stop`].
#[cfg(not(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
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
        all(target_arch = "wasm32", target_feature = "simd128"),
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
        all(target_arch = "wasm32", target_feature = "simd128"),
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
