//! L1d-resident tiled 64-byte Stage-1 SIMD classifier driver.
//!
//! Consumes `zmark_simd::classify_line_and_stop` (CommonMark 2-mask lean
//! path) and `zmark_simd::classify_tile_64` (GFM 4-mask path) when the
//! `simd` feature is enabled, with an exact scalar fallback when `simd` is
//! off. Tile sizes (`4 KiB`, `8 KiB`, `16 KiB`) are configurable via
//! [`TileSize`].

use crate::prepared::GfmMask;

use super::tape::TileSize;

/// Explicit validity level for Stage-1 tile mask storage.
///
/// Guarantees that 2-mask CommonMark runs (including `TABLES`, `TASKLIST`,
/// and `TAGFILTER` subsets without `STRIKETHROUGH | AUTOLINK`) read only
/// `buf.line` / `buf.stop` and never touch stale or unallocated `buf.blocks`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TileMaskLevel {
    /// 2-mask storage (`buf.line`, `buf.stop`).
    Cm2Mask,
    /// 4-mask storage (`buf.blocks`), active iff
    /// `mask.intersects(GfmMask::STRIKETHROUGH | GfmMask::AUTOLINK)`.
    Gfm4Mask,
}

impl TileMaskLevel {
    /// Selects the required Stage-1 tile mask storage level for `mask`.
    #[inline]
    pub(crate) const fn for_mask(mask: GfmMask) -> Self {
        if mask.intersects(GfmMask::INLINE_ANY) {
            Self::Gfm4Mask
        } else {
            Self::Cm2Mask
        }
    }
}

#[cfg(feature = "simd")]
pub(crate) use zmark_simd::Stage1Block;

/// Scalar mirror of `zmark_simd::Stage1Block` when the `simd` feature is off.
#[cfg(not(feature = "simd"))]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stage1Block {
    pub(crate) line_end: u64,
    pub(crate) inline_stop: u64,
    pub(crate) html_special: u64,
    pub(crate) gfm_extra: u64,
}

const _: () = assert!(!core::mem::needs_drop::<Stage1Block>());

/// Reusable tile mask storage held in [`TapeScratch`](super::tape::TapeScratch).
#[derive(Default)]
pub(crate) struct TileBuf {
    pub(crate) line: Vec<u64>,
    pub(crate) stop: Vec<u64>,
    pub(crate) blocks: Vec<Stage1Block>,
}

impl TileBuf {
    #[inline]
    fn ensure_cm(&mut self, blocks: usize) {
        if self.line.len() < blocks {
            self.line.resize(blocks, 0);
        }
        if self.stop.len() < blocks {
            self.stop.resize(blocks, 0);
        }
    }

    #[inline]
    fn ensure_gfm(&mut self, blocks: usize) {
        if self.blocks.len() < blocks {
            self.blocks.resize(blocks, Stage1Block::default());
        }
    }
}

/// Result of OR-reducing Stage-1 GFM bitmasks across `[start, end)`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RangeFlags {
    pub(crate) inline_stop: bool,
    pub(crate) html_special: bool,
    pub(crate) gfm_extra: bool,
}

/// Sliding L1d-resident Stage-1 classification cursor over `src`.
///
/// Maintains a live remaining-line `u64` mask (`cur_mask`) for the active
/// 64-byte block (`cur_blk` at byte offset `cur_base`), so consecutive
/// line-ending lookups consume bits directly via `trailing_zeros` without
/// recomputing block indices or reloading mask tables.
pub(crate) struct TileCursor<'a, 'b> {
    bytes: &'a [u8],
    limit: usize,
    buf: &'b mut TileBuf,
    level: TileMaskLevel,
    tile_blocks: usize,
    tile_bytes: usize,
    tile_start: usize,
    tile_end: usize,
    active_blocks: usize,
    cur_blk: usize,
    cur_base: usize,
    cur_mask: u64,
}

impl<'a, 'b> TileCursor<'a, 'b> {
    /// Returns the active Stage-1 tile mask validity level.
    #[inline(always)]
    pub(crate) const fn level(&self) -> TileMaskLevel {
        self.level
    }

    /// Creates a new tiled cursor starting at `start_offset`.
    pub(crate) fn new(
        bytes: &'a [u8],
        buf: &'b mut TileBuf,
        level: TileMaskLevel,
        tile_size: TileSize,
        start_offset: usize,
    ) -> Self {
        Self::new_bounded(bytes, buf, level, tile_size, start_offset, bytes.len())
    }

    /// Creates a tiled cursor strictly bounded to `[start_offset, end_limit)`
    /// so speculative chunk scans and boundary repairs never classify past
    /// their assigned byte range.
    pub(crate) fn new_bounded(
        bytes: &'a [u8],
        buf: &'b mut TileBuf,
        level: TileMaskLevel,
        tile_size: TileSize,
        start_offset: usize,
        end_limit: usize,
    ) -> Self {
        let limit = end_limit.min(bytes.len());
        let tile_blocks = tile_size.blocks();
        let tile_bytes = tile_size.bytes();
        match level {
            TileMaskLevel::Gfm4Mask => buf.ensure_gfm(tile_blocks),
            TileMaskLevel::Cm2Mask => buf.ensure_cm(tile_blocks),
        }
        let mut cursor = TileCursor {
            bytes,
            limit,
            buf,
            level,
            tile_blocks,
            tile_bytes,
            tile_start: start_offset,
            tile_end: start_offset,
            active_blocks: 0,
            cur_blk: 0,
            cur_base: start_offset,
            cur_mask: 0,
        };
        if start_offset < limit {
            cursor.refill(start_offset);
        }
        cursor
    }

    /// Refills the tile window starting at `from`.
    #[inline]
    fn refill(&mut self, from: usize) {
        let end = from.saturating_add(self.tile_bytes).min(self.limit);
        let slice = &self.bytes[from..end];
        self.tile_start = from;
        self.tile_end = end;
        self.cur_blk = 0;
        self.cur_base = from;
        if slice.is_empty() {
            self.active_blocks = 0;
            self.cur_mask = 0;
            return;
        }
        if self.level == TileMaskLevel::Gfm4Mask {
            let out = &mut self.buf.blocks[..self.tile_blocks];
            let written = classify_tile_64_dispatch(slice, out);
            self.active_blocks = written;
            // Fix up a `ww` or `:/` bigram straddling the end of this tile
            // into the first byte of the next tile (`end < self.limit`).
            if end < self.limit && written > 0 {
                let last_b = self.bytes[end - 1];
                let next_b = self.bytes[end];
                if (last_b == b'w' && next_b == b'w') || (last_b == b':' && next_b == b'/') {
                    let rel = end - 1 - from;
                    let blk = rel >> 6;
                    let bit = rel & 63;
                    self.buf.blocks[blk].gfm_extra |= 1u64 << bit;
                }
            }
            self.cur_mask = if written > 0 {
                self.buf.blocks[0].line_end
            } else {
                0
            };
        } else {
            let out_line = &mut self.buf.line[..self.tile_blocks];
            let out_stop = &mut self.buf.stop[..self.tile_blocks];
            let written = classify_line_and_stop_dispatch(slice, out_line, out_stop);
            self.active_blocks = written;
            self.cur_mask = if written > 0 { self.buf.line[0] } else { 0 };
        }
    }

    /// Repositions the live `(cur_blk, cur_base, cur_mask)` cursor to `pos`
    /// inside the currently active tile.
    #[inline(always)]
    fn seek_live_in_tile(&mut self, pos: usize) {
        let rel = pos - self.tile_start;
        let blk = rel >> 6;
        let bit = rel & 63;
        self.cur_blk = blk;
        self.cur_base = self.tile_start + (blk << 6);
        let raw = if self.level == TileMaskLevel::Gfm4Mask {
            self.buf.blocks[blk].line_end
        } else {
            self.buf.line[blk]
        };
        self.cur_mask = raw & (u64::MAX << bit);
    }

    /// Scans forward across `self.buf.line` (CM) or `self.buf.blocks` (GFM)
    /// from `self.cur_blk + 1` until a nonzero line-end mask is found,
    /// keeping the `self.level` dispatch outside the inner loop.
    #[inline(always)]
    fn advance_next_nonzero_block(&mut self) -> bool {
        let active = self.active_blocks;
        let mut blk = self.cur_blk + 1;
        if self.level == TileMaskLevel::Cm2Mask {
            let line = &self.buf.line;
            while blk < active {
                let m = line[blk];
                if m != 0 {
                    self.cur_blk = blk;
                    self.cur_base = self.tile_start + (blk << 6);
                    self.cur_mask = m;
                    return true;
                }
                blk += 1;
            }
        } else {
            let blocks = &self.buf.blocks;
            while blk < active {
                let m = blocks[blk].line_end;
                if m != 0 {
                    self.cur_blk = blk;
                    self.cur_base = self.tile_start + (blk << 6);
                    self.cur_mask = m;
                    return true;
                }
                blk += 1;
            }
        }
        self.cur_blk = active;
        self.cur_base = self.tile_end;
        self.cur_mask = 0;
        false
    }

    /// Finds the next line ending (`\n`, `\r`, or EOF) at or after `line_start`,
    /// returning `(line_end, has_nul)`.
    ///
    /// Consumes set bits directly from the live `cur_mask` of the current
    /// 64-byte block. When a line crosses the current tile boundary and is
    /// shorter than one tile, the tile refills anchored at `line_start` so
    /// the full line's Stage-1 bitmasks stay resident in L1d.
    #[inline(always)]
    pub(crate) fn next_line_end(&mut self, line_start: usize) -> (usize, bool) {
        let len = self.limit;
        if line_start >= len {
            return (len, false);
        }
        if line_start < self.tile_start || line_start >= self.tile_end {
            self.refill(line_start);
        } else if line_start < self.cur_base || line_start >= self.cur_base + 64 {
            self.seek_live_in_tile(line_start);
        }
        let mut has_nul = false;
        let mut anchored = line_start == self.tile_start;
        loop {
            while self.cur_mask != 0 {
                let tz = self.cur_mask.trailing_zeros() as usize;
                self.cur_mask &= self.cur_mask - 1;
                let hit = self.cur_base + tz;
                if hit < line_start {
                    // Skip `\n` already consumed by a preceding `\r\n`.
                    continue;
                }
                if self.bytes[hit] != 0 {
                    return (hit, has_nul);
                }
                has_nul = true;
            }
            if self.advance_next_nonzero_block() {
                continue;
            }
            if self.tile_end >= len {
                return (len, has_nul);
            }
            // Refill anchored at `line_start` once so lines crossing a tile
            // boundary remain completely inside the active tile.
            if !anchored {
                anchored = true;
                let prev_end = self.tile_end;
                self.refill(line_start);
                if prev_end < self.tile_end {
                    self.seek_live_in_tile(prev_end);
                }
            } else {
                let next_from = self.tile_end;
                self.refill(next_from);
            }
        }
    }

    /// Whether `[start, end)` is completely inside the currently classified
    /// tile.
    #[inline(always)]
    pub(crate) fn covers(&self, start: usize, end: usize) -> bool {
        start >= self.tile_start && end <= self.tile_end
    }

    /// CommonMark lean query: returns `true` iff `[start, end)` is inside
    /// the active tile AND contains zero CommonMark inline stop bytes and
    /// zero HTML special bytes (`out_stop == 0`).
    #[inline]
    pub(crate) fn cm_range_clean(&self, start: usize, end: usize) -> bool {
        assert_eq!(
            self.level,
            TileMaskLevel::Cm2Mask,
            "cm_range_clean requires TileMaskLevel::Cm2Mask"
        );
        if start == end {
            return true;
        }
        if !self.covers(start, end) {
            return false;
        }
        let rel_start = start - self.tile_start;
        let rel_end = end - self.tile_start;
        let first_blk = rel_start >> 6;
        let last_blk = (rel_end - 1) >> 6;
        let first_mask = u64::MAX << (rel_start & 63);
        let last_shift = (64 - (rel_end & 63)) & 63;
        let last_mask = u64::MAX >> last_shift;
        if first_blk == last_blk {
            return (self.buf.stop[first_blk] & first_mask & last_mask) == 0;
        }
        if (self.buf.stop[first_blk] & first_mask) != 0 {
            return false;
        }
        for &mask in &self.buf.stop[(first_blk + 1)..last_blk] {
            if mask != 0 {
                return false;
            }
        }
        (self.buf.stop[last_blk] & last_mask) == 0
    }

    /// CommonMark detailed classification over `[start, end)` when
    /// `cm_range_clean` returned `false`.
    ///
    /// Returns:
    /// - `Some(false)` if EVERY set bit in `out_stop` is a valid intraword
    ///   `_` strictly between two ASCII alphanumerics (`LEAF_CLEAN`).
    /// - `Some(true)` if every set bit in `out_stop` is `"` or `>` or a
    ///   valid intraword `_`, with at least one `"` or `>`
    ///   (`LEAF_HTML_ESC_ONLY`).
    /// - `None` if any real CommonMark inline stop byte occurs (`COMPLEX`).
    #[inline]
    pub(crate) fn cm_classify_nonclean(&self, start: usize, end: usize) -> Option<bool> {
        assert_eq!(
            self.level,
            TileMaskLevel::Cm2Mask,
            "cm_classify_nonclean requires TileMaskLevel::Cm2Mask"
        );
        if start == end {
            return Some(false);
        }
        if !self.covers(start, end) {
            return None;
        }
        let rel_start = start - self.tile_start;
        let rel_end = end - self.tile_start;
        let first_blk = rel_start >> 6;
        let last_blk = (rel_end - 1) >> 6;
        let first_mask = u64::MAX << (rel_start & 63);
        let last_shift = (64 - (rel_end & 63)) & 63;
        let last_mask = u64::MAX >> last_shift;
        let mut saw_html = false;

        for blk in first_blk..=last_blk {
            let mut m = self.buf.stop[blk];
            if blk == first_blk {
                m &= first_mask;
            }
            if blk == last_blk {
                m &= last_mask;
            }
            let base = self.tile_start + (blk << 6);
            while m != 0 {
                let tz = m.trailing_zeros() as usize;
                let k = base + tz;
                let b = self.bytes[k];
                if b == b'"' || b == b'>' {
                    saw_html = true;
                } else if b == b'_'
                    && k > start
                    && k + 1 < end
                    && self.bytes[k - 1].is_ascii_alphanumeric()
                    && self.bytes[k + 1].is_ascii_alphanumeric()
                {
                    // Safe intraword underscore per CommonMark §6.2.
                } else {
                    return None;
                }
                m &= m - 1;
            }
        }
        Some(saw_html)
    }

    /// GFM 4-mask range reduction over `[start, end)`. Returns `None` if
    /// `[start, end)` extends outside the active tile.
    #[inline]
    pub(crate) fn gfm_range_flags(&self, start: usize, end: usize) -> Option<RangeFlags> {
        assert_eq!(
            self.level,
            TileMaskLevel::Gfm4Mask,
            "gfm_range_flags requires TileMaskLevel::Gfm4Mask"
        );
        if start == end {
            return Some(RangeFlags::default());
        }
        if !self.covers(start, end) {
            return None;
        }
        let rel_start = start - self.tile_start;
        let rel_end = end - self.tile_start;
        let first_blk = rel_start >> 6;
        let last_blk = (rel_end - 1) >> 6;
        let first_mask = u64::MAX << (rel_start & 63);
        let last_shift = (64 - (rel_end & 63)) & 63;
        let last_mask = u64::MAX >> last_shift;

        if first_blk == last_blk {
            let mask = first_mask & last_mask;
            let b = self.buf.blocks[first_blk];
            return Some(RangeFlags {
                inline_stop: (b.inline_stop & mask) != 0,
                html_special: (b.html_special & mask) != 0,
                gfm_extra: (b.gfm_extra & mask) != 0,
            });
        }

        let b0 = self.buf.blocks[first_blk];
        let mut stop = b0.inline_stop & first_mask;
        let mut html = b0.html_special & first_mask;
        let mut gfm = b0.gfm_extra & first_mask;

        for &b in &self.buf.blocks[(first_blk + 1)..last_blk] {
            stop |= b.inline_stop;
            html |= b.html_special;
            gfm |= b.gfm_extra;
        }

        let bn = self.buf.blocks[last_blk];
        stop |= bn.inline_stop & last_mask;
        html |= bn.html_special & last_mask;
        gfm |= bn.gfm_extra & last_mask;

        Some(RangeFlags {
            inline_stop: stop != 0,
            html_special: html != 0,
            gfm_extra: gfm != 0,
        })
    }

    /// GFM intraword-`_` verification over `[start, end)` when
    /// `html_special == false && gfm_extra == false` and `inline_stop == true`.
    #[inline]
    pub(crate) fn gfm_only_intraword_underscore(&self, start: usize, end: usize) -> bool {
        assert_eq!(
            self.level,
            TileMaskLevel::Gfm4Mask,
            "gfm_only_intraword_underscore requires TileMaskLevel::Gfm4Mask"
        );
        if start == end {
            return true;
        }
        if !self.covers(start, end) {
            return false;
        }
        let rel_start = start - self.tile_start;
        let rel_end = end - self.tile_start;
        let first_blk = rel_start >> 6;
        let last_blk = (rel_end - 1) >> 6;
        let first_mask = u64::MAX << (rel_start & 63);
        let last_shift = (64 - (rel_end & 63)) & 63;
        let last_mask = u64::MAX >> last_shift;

        for blk in first_blk..=last_blk {
            let mut m = self.buf.blocks[blk].inline_stop;
            if blk == first_blk {
                m &= first_mask;
            }
            if blk == last_blk {
                m &= last_mask;
            }
            let base = self.tile_start + (blk << 6);
            while m != 0 {
                let tz = m.trailing_zeros() as usize;
                let k = base + tz;
                if self.bytes[k] != b'_'
                    || k <= start
                    || k + 1 >= end
                    || !self.bytes[k - 1].is_ascii_alphanumeric()
                    || !self.bytes[k + 1].is_ascii_alphanumeric()
                {
                    return false;
                }
                m &= m - 1;
            }
        }
        true
    }
}

#[inline]
fn classify_line_and_stop_dispatch(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
) -> usize {
    #[cfg(feature = "simd")]
    {
        zmark_simd::classify_line_and_stop(bytes, out_line, out_stop)
    }
    #[cfg(not(feature = "simd"))]
    {
        classify_line_and_stop_scalar(bytes, out_line, out_stop)
    }
}

#[inline]
fn classify_tile_64_dispatch(bytes: &[u8], out: &mut [Stage1Block]) -> usize {
    #[cfg(feature = "simd")]
    {
        zmark_simd::classify_tile_64(bytes, out, true)
    }
    #[cfg(not(feature = "simd"))]
    {
        classify_tile_64_scalar(bytes, out)
    }
}

#[cfg(not(feature = "simd"))]
const fn build_table(bytes: &[u8]) -> [bool; 256] {
    let mut t = [false; 256];
    let mut i = 0;
    while i < bytes.len() {
        t[bytes[i] as usize] = true;
        i += 1;
    }
    t
}

#[cfg(not(feature = "simd"))]
const CM_INLINE_STOP_TABLE: [bool; 256] = build_table(b"\n\r!&*<[\\]_`");
#[cfg(not(feature = "simd"))]
const CM_LINE_STOP_TABLE: [bool; 256] = build_table(b"\n\r!\"&*<>`[\\]_");

#[cfg(not(feature = "simd"))]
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

#[cfg(not(feature = "simd"))]
fn classify_tile_64_scalar(bytes: &[u8], out: &mut [Stage1Block]) -> usize {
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
            let is_gfm = matches!(byte, b'@' | b'~')
                || (base + k + 1 < bytes.len()
                    && ((byte == b'w' && bytes[base + k + 1] == b'w')
                        || (byte == b':' && bytes[base + k + 1] == b'/')));
            if is_gfm {
                gfm_extra |= bit;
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

#[cfg(test)]
mod tests {
    use super::{TileBuf, TileCursor, TileMaskLevel};
    use crate::prepared::GfmMask;
    use crate::stage1::tape::TileSize;

    #[test]
    fn tile_mask_level_selection_matches_inline_gfm_bits() {
        for bits in 0u8..=31 {
            let mask = GfmMask::from_bits(bits);
            let expected = if mask.intersects(GfmMask::STRIKETHROUGH.union(GfmMask::AUTOLINK)) {
                TileMaskLevel::Gfm4Mask
            } else {
                TileMaskLevel::Cm2Mask
            };
            assert_eq!(TileMaskLevel::for_mask(mask), expected, "bits={bits:#07b}");
        }
    }

    #[test]
    #[should_panic(expected = "gfm_range_flags requires TileMaskLevel::Gfm4Mask")]
    fn gfm_range_flags_rejects_cm2_level() {
        let mut buf = TileBuf::default();
        let cursor = TileCursor::new(
            b"hello\n",
            &mut buf,
            TileMaskLevel::Cm2Mask,
            TileSize::Tile4K,
            0,
        );
        let _ = cursor.gfm_range_flags(0, 5);
    }

    #[test]
    #[should_panic(expected = "gfm_only_intraword_underscore requires TileMaskLevel::Gfm4Mask")]
    fn gfm_only_intraword_underscore_rejects_cm2_level() {
        let mut buf = TileBuf::default();
        let cursor = TileCursor::new(
            b"a_b\n",
            &mut buf,
            TileMaskLevel::Cm2Mask,
            TileSize::Tile4K,
            0,
        );
        let _ = cursor.gfm_only_intraword_underscore(0, 3);
    }

    #[test]
    fn tile_boundary_bigrams_match_across_all_tile_sizes() {
        for tile_size in [TileSize::Tile4K, TileSize::Tile8K, TileSize::Tile16K] {
            let boundary = tile_size.bytes();
            // Place `www.` and `http://` straddling the exact tile boundary.
            for (pat, offset) in [("www.example.com", 1usize), ("http://example.com", 5usize)] {
                let mut doc = vec![b'a'; boundary + 128];
                doc[boundary - offset..boundary - offset + pat.len()]
                    .copy_from_slice(pat.as_bytes());
                doc[boundary + 64] = b'\n';
                let mut buf = TileBuf::default();
                let mut cursor =
                    TileCursor::new(&doc, &mut buf, TileMaskLevel::Gfm4Mask, tile_size, 0);
                // Force scanning a line that ends right before the bigram boundary,
                // then check the tile containing the straddling bigram.
                let (end, has_nul) = cursor.next_line_end(0);
                assert_eq!(end, boundary + 64);
                assert!(!has_nul);
                // Re-anchor at `boundary - 64` so the bigram is inside the tile
                // AND test exact boundary refill at `0` where `boundary - 1` is last byte!
                let mut buf2 = TileBuf::default();
                let cursor2 =
                    TileCursor::new(&doc, &mut buf2, TileMaskLevel::Gfm4Mask, tile_size, 0);
                let flags = cursor2
                    .gfm_range_flags(boundary - offset, boundary)
                    .expect("covered by first tile");
                assert!(
                    flags.gfm_extra,
                    "straddling {pat:?} at boundary {boundary} must set gfm_extra"
                );
            }
        }
    }
}
