//! L1d-resident tiled 64-byte Stage-1 SIMD classifier driver.
//!
//! Consumes `zmark_simd::classify_tile_64` with Structure-of-Arrays
//! buffers and explicit [`TileMaskLevel`] validity when the `simd`
//! feature is enabled, with an exact scalar SoA fallback when `simd` is
//! off. Tile sizes (`4 KiB`, `8 KiB`, `16 KiB`) are configurable via
//! [`TileSize`].

use crate::prepared::GfmMask;

use super::tape::TileSize;

/// Explicit validity level for Stage-1 tile mask storage.
///
/// Guarantees that 2-mask CommonMark runs (including `TABLES`, `TASKLIST`,
/// and `TAGFILTER` subsets without `STRIKETHROUGH | AUTOLINK`) read only
/// `buf.line` / `buf.stop` and never touch stale or unallocated `buf.html`
/// or `buf.gfm`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TileMaskLevel {
    /// 2-mask storage (`buf.line`, `buf.stop`).
    Cm2Mask,
    /// 4-mask storage (`buf.line`, `buf.stop`, `buf.html`, `buf.gfm`),
    /// active iff `mask.intersects(GfmMask::STRIKETHROUGH | GfmMask::AUTOLINK)`.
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

/// Reusable Structure-of-Arrays tile mask storage held in
/// [`TapeScratch`](super::tape::TapeScratch).
///
/// `line` is always valid for both [`TileMaskLevel::Cm2Mask`] and
/// [`TileMaskLevel::Gfm4Mask`], so `TileCursor::next_line_end` reads
/// `buf.line` with zero mode branching. `html` and `gfm` are populated
/// only when `level == Some(TileMaskLevel::Gfm4Mask)`.
#[derive(Default)]
pub(crate) struct TileBuf {
    pub(crate) line: Vec<u64>,
    pub(crate) stop: Vec<u64>,
    pub(crate) html: Vec<u64>,
    pub(crate) gfm: Vec<u64>,
    pub(crate) level: Option<TileMaskLevel>,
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
        self.level = Some(TileMaskLevel::Cm2Mask);
    }

    #[inline]
    fn ensure_gfm(&mut self, blocks: usize) {
        if self.line.len() < blocks {
            self.line.resize(blocks, 0);
        }
        if self.stop.len() < blocks {
            self.stop.resize(blocks, 0);
        }
        if self.html.len() < blocks {
            self.html.resize(blocks, 0);
        }
        if self.gfm.len() < blocks {
            self.gfm.resize(blocks, 0);
        }
        self.level = Some(TileMaskLevel::Gfm4Mask);
    }
}

/// Result of OR-reducing Stage-1 GFM bitmasks across `[start, end)`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RangeFlags {
    pub(crate) inline_stop: bool,
    pub(crate) html_special: bool,
    pub(crate) gfm_extra: bool,
}

/// Register-cached `1..=3`-word mask window for a single GFM table row
/// inside the active tile (`last_blk - first_blk <= 2`, covering every
/// unaligned `<= 128 B` row).
///
/// Strictly respects [`TileMaskLevel`]: `Cm2Mask` loads only `stop` and
/// never touches `html` or `gfm`.
#[cfg(feature = "native-gfm")]
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowMaskCache {
    base_offset: usize,
    level: TileMaskLevel,
    stop: [u64; 3],
    html: [u64; 3],
    gfm: [u64; 3],
}

#[cfg(feature = "native-gfm")]
impl RowMaskCache {
    #[inline(always)]
    fn mask_range_or(words: &[u64; 3], rel_start: usize, rel_end: usize) -> u64 {
        debug_assert!(rel_start < rel_end && rel_end <= 192);
        let b0 = rel_start >> 6;
        let b1 = (rel_end - 1) >> 6;
        let m0 = u64::MAX << (rel_start & 63);
        let m1 = u64::MAX >> ((64 - (rel_end & 63)) & 63);
        if b0 == b1 {
            words[b0] & m0 & m1
        } else if b0 + 1 == b1 {
            (words[b0] & m0) | (words[b1] & m1)
        } else {
            (words[0] & m0) | words[1] | (words[2] & m1)
        }
    }

    #[inline(always)]
    fn cm_classify_nonclean(self, bytes: &[u8], start: usize, end: usize) -> Option<bool> {
        let rel_start = start - self.base_offset;
        let rel_end = end - self.base_offset;
        let b0 = rel_start >> 6;
        let b1 = (rel_end - 1) >> 6;
        let m0 = u64::MAX << (rel_start & 63);
        let m1 = u64::MAX >> ((64 - (rel_end & 63)) & 63);
        let mut saw_html = false;
        for blk in b0..=b1 {
            let mut m = self.stop[blk];
            if blk == b0 {
                m &= m0;
            }
            if blk == b1 {
                m &= m1;
            }
            let base = self.base_offset + (blk << 6);
            while m != 0 {
                let k = base + m.trailing_zeros() as usize;
                let b = bytes[k];
                if b == b'"' || b == b'>' {
                    saw_html = true;
                } else if b == b'_'
                    && k > start
                    && k + 1 < end
                    && bytes[k - 1].is_ascii_alphanumeric()
                    && bytes[k + 1].is_ascii_alphanumeric()
                {
                } else {
                    return None;
                }
                m &= m - 1;
            }
        }
        Some(saw_html)
    }

    #[inline(always)]
    fn gfm_only_intraword_underscore(self, bytes: &[u8], start: usize, end: usize) -> bool {
        let rel_start = start - self.base_offset;
        let rel_end = end - self.base_offset;
        let b0 = rel_start >> 6;
        let b1 = (rel_end - 1) >> 6;
        let m0 = u64::MAX << (rel_start & 63);
        let m1 = u64::MAX >> ((64 - (rel_end & 63)) & 63);
        for blk in b0..=b1 {
            let mut m = self.stop[blk];
            if blk == b0 {
                m &= m0;
            }
            if blk == b1 {
                m &= m1;
            }
            let base = self.base_offset + (blk << 6);
            while m != 0 {
                let k = base + m.trailing_zeros() as usize;
                if bytes[k] != b'_'
                    || k <= start
                    || k + 1 >= end
                    || !bytes[k - 1].is_ascii_alphanumeric()
                    || !bytes[k + 1].is_ascii_alphanumeric()
                {
                    return false;
                }
                m &= m - 1;
            }
        }
        true
    }

    /// Whether the entire cached row `[start, end)` is clean (no inline stops,
    /// no HTML specials, no GFM extras, or only intraword `_`).
    #[inline(always)]
    pub(crate) fn is_whole_row_clean(self, bytes: &[u8], start: usize, end: usize) -> bool {
        if start == end {
            return true;
        }
        let rs = start - self.base_offset;
        let re = end - self.base_offset;
        if self.level == TileMaskLevel::Cm2Mask {
            if Self::mask_range_or(&self.stop, rs, re) == 0 {
                return true;
            }
            return matches!(self.cm_classify_nonclean(bytes, start, end), Some(false));
        }
        if Self::mask_range_or(&self.gfm, rs, re) != 0
            || Self::mask_range_or(&self.html, rs, re) != 0
        {
            return false;
        }
        Self::mask_range_or(&self.stop, rs, re) == 0
            || self.gfm_only_intraword_underscore(bytes, start, end)
    }

    /// Classifies one unescaped table cell `[abs_start, abs_end)` strictly
    /// within the cached row using register shifts and bitwise ANDs.
    #[inline(always)]
    pub(crate) fn classify_cell(self, bytes: &[u8], abs_start: usize, abs_end: usize) -> u8 {
        use super::tape::{CELL_CLEAN, CELL_HTML_ESC_ONLY, CELL_NO_GFM_INLINE};
        if abs_start == abs_end {
            return CELL_CLEAN;
        }
        let rs = abs_start - self.base_offset;
        let re = abs_end - self.base_offset;
        if self.level == TileMaskLevel::Cm2Mask {
            if matches!(bytes[abs_end - 1], b'\x0B' | b'\x0C') {
                return CELL_NO_GFM_INLINE;
            }
            if Self::mask_range_or(&self.stop, rs, re) == 0 {
                return CELL_CLEAN;
            }
            return match self.cm_classify_nonclean(bytes, abs_start, abs_end) {
                Some(false) => CELL_CLEAN,
                Some(true) => CELL_HTML_ESC_ONLY,
                None => CELL_NO_GFM_INLINE,
            };
        }
        if Self::mask_range_or(&self.gfm, rs, re) != 0 {
            return 0;
        }
        let has_html = Self::mask_range_or(&self.html, rs, re) != 0;
        if Self::mask_range_or(&self.stop, rs, re) == 0 {
            if matches!(bytes[abs_end - 1], b'\x0B' | b'\x0C') {
                return CELL_NO_GFM_INLINE;
            }
            return if has_html {
                CELL_HTML_ESC_ONLY
            } else {
                CELL_CLEAN
            };
        }
        if !has_html
            && !matches!(bytes[abs_end - 1], b'\x0B' | b'\x0C')
            && !matches!(
                bytes[abs_start],
                b'`' | b'*' | b'[' | b'~' | b'!' | b'<' | b'\\' | b'_'
            )
            && self.gfm_only_intraword_underscore(bytes, abs_start, abs_end)
        {
            return CELL_CLEAN;
        }
        if !has_html || !bytes[abs_start..abs_end].contains(&b'&') {
            CELL_NO_GFM_INLINE
        } else {
            0
        }
    }
}

/// Sliding L1d-resident Stage-1 classification cursor over `src`.
///
/// Maintains a live remaining-line `u64` mask (`cur_mask`) for the active
/// 64-byte block (`cur_blk` at byte offset `cur_base`), so consecutive
/// line-ending lookups consume bits directly via `trailing_zeros` without
/// recomputing block indices or branching on [`TileMaskLevel`].
pub(crate) struct TileCursor<'a, 'b> {
    bytes: &'a [u8],
    limit: usize,
    buf: &'b mut TileBuf,
    level: TileMaskLevel,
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
    #[inline(never)]
    fn refill(&mut self, from: usize) {
        let end = from.saturating_add(self.tile_bytes).min(self.limit);
        self.tile_start = from;
        self.tile_end = end;
        self.cur_blk = 0;
        self.cur_base = from;
        let Some(slice) = self.bytes.get(from..end) else {
            self.active_blocks = 0;
            self.cur_mask = 0;
            return;
        };
        if slice.is_empty() {
            self.active_blocks = 0;
            self.cur_mask = 0;
            return;
        }
        if self.level == TileMaskLevel::Gfm4Mask {
            let written = classify_gfm_4mask_dispatch(
                slice,
                &mut self.buf.line,
                &mut self.buf.stop,
                &mut self.buf.html,
                &mut self.buf.gfm,
            );
            self.active_blocks = written;
            // Fix up a `ww` or `:/` bigram straddling the end of this tile
            // into the first byte of the next tile (`end < self.limit`).
            if end < self.limit && written > 0 {
                if let (Some(&last_b), Some(&next_b)) =
                    (self.bytes.get(end - 1), self.bytes.get(end))
                {
                    if (last_b == b'w' && next_b == b'w') || (last_b == b':' && next_b == b'/') {
                        let rel = end - 1 - from;
                        let blk = rel >> 6;
                        let bit = rel & 63;
                        if let Some(word) = self.buf.gfm.get_mut(blk) {
                            *word |= 1u64 << bit;
                        }
                    }
                }
            }
            self.cur_mask = if written > 0 {
                self.buf.line.first().copied().unwrap_or(0)
            } else {
                0
            };
        } else {
            let written =
                classify_line_and_stop_dispatch(slice, &mut self.buf.line, &mut self.buf.stop);
            self.active_blocks = written;
            self.cur_mask = if written > 0 {
                self.buf.line.first().copied().unwrap_or(0)
            } else {
                0
            };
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
        self.cur_mask = self.buf.line[blk] & (u64::MAX << bit);
    }

    /// Scans forward across `self.buf.line` from `self.cur_blk + 1` until a
    /// nonzero line-end mask is found (mode-independent on SoA `TileBuf`).
    #[inline(always)]
    fn advance_next_nonzero_block(&mut self) -> bool {
        let active = self.active_blocks;
        let mut blk = self.cur_blk + 1;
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

    /// Loads `1..=3` `u64` words per active mask into registers for a single
    /// table row `[start, end)` inside the active tile (`last_blk - first_blk <= 2`,
    /// covering every unaligned `<= 128 B` row).
    #[cfg(feature = "native-gfm")]
    #[inline]
    pub(crate) fn cache_row_masks(&self, start: usize, end: usize) -> Option<RowMaskCache> {
        if start >= end || !self.covers(start, end) {
            return None;
        }
        let rel_start = start - self.tile_start;
        let rel_end = end - self.tile_start;
        let first_blk = rel_start >> 6;
        let last_blk = (rel_end - 1) >> 6;
        let span = last_blk - first_blk;
        if span > 2 {
            return None;
        }
        let mut stop = [0u64; 3];
        let mut html = [0u64; 3];
        let mut gfm = [0u64; 3];
        stop[0] = self.buf.stop[first_blk];
        if span >= 1 {
            stop[1] = self.buf.stop[first_blk + 1];
        }
        if span == 2 {
            stop[2] = self.buf.stop[first_blk + 2];
        }
        if self.level == TileMaskLevel::Gfm4Mask {
            debug_assert_eq!(self.buf.level, Some(TileMaskLevel::Gfm4Mask));
            html[0] = self.buf.html[first_blk];
            gfm[0] = self.buf.gfm[first_blk];
            if span >= 1 {
                html[1] = self.buf.html[first_blk + 1];
                gfm[1] = self.buf.gfm[first_blk + 1];
            }
            if span == 2 {
                html[2] = self.buf.html[first_blk + 2];
                gfm[2] = self.buf.gfm[first_blk + 2];
            }
        } else {
            debug_assert_eq!(self.buf.level, Some(TileMaskLevel::Cm2Mask));
        }
        Some(RowMaskCache {
            base_offset: self.tile_start + (first_blk << 6),
            level: self.level,
            stop,
            html,
            gfm,
        })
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
        debug_assert_eq!(self.buf.level, Some(TileMaskLevel::Cm2Mask));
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
        debug_assert_eq!(self.buf.level, Some(TileMaskLevel::Cm2Mask));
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
        debug_assert_eq!(self.buf.level, Some(TileMaskLevel::Gfm4Mask));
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
            return Some(RangeFlags {
                inline_stop: (self.buf.stop[first_blk] & mask) != 0,
                html_special: (self.buf.html[first_blk] & mask) != 0,
                gfm_extra: (self.buf.gfm[first_blk] & mask) != 0,
            });
        }

        let mut stop = self.buf.stop[first_blk] & first_mask;
        let mut html = self.buf.html[first_blk] & first_mask;
        let mut gfm = self.buf.gfm[first_blk] & first_mask;

        for blk in (first_blk + 1)..last_blk {
            stop |= self.buf.stop[blk];
            html |= self.buf.html[blk];
            gfm |= self.buf.gfm[blk];
        }

        stop |= self.buf.stop[last_blk] & last_mask;
        html |= self.buf.html[last_blk] & last_mask;
        gfm |= self.buf.gfm[last_blk] & last_mask;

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
        debug_assert_eq!(self.buf.level, Some(TileMaskLevel::Gfm4Mask));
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

#[inline(never)]
fn classify_line_and_stop_dispatch(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
) -> usize {
    #[cfg(feature = "simd")]
    {
        let mut out = zmark_simd::TileMasksMut::two_mask(out_line, out_stop);
        zmark_simd::classify_tile_64(bytes, &mut out, zmark_simd::TileMaskMode::TwoMaskCm)
    }
    #[cfg(not(feature = "simd"))]
    {
        classify_line_and_stop_scalar(bytes, out_line, out_stop)
    }
}

#[inline(never)]
fn classify_gfm_4mask_dispatch(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
    out_html: &mut [u64],
    out_gfm: &mut [u64],
) -> usize {
    #[cfg(feature = "simd")]
    {
        let mut out = zmark_simd::TileMasksMut::four_mask(out_line, out_stop, out_html, out_gfm);
        zmark_simd::classify_tile_64(bytes, &mut out, zmark_simd::TileMaskMode::FourMaskGfm)
    }
    #[cfg(not(feature = "simd"))]
    {
        classify_gfm_4mask_scalar(bytes, out_line, out_stop, out_html, out_gfm)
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
fn classify_gfm_4mask_scalar(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
    out_html: &mut [u64],
    out_gfm: &mut [u64],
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
            let is_gfm = matches!(byte, b'@' | b'~')
                || (base + k + 1 < bytes.len()
                    && ((byte == b'w' && bytes[base + k + 1] == b'w')
                        || (byte == b':' && bytes[base + k + 1] == b'/')));
            if is_gfm {
                gfm_extra |= bit;
            }
        }
        out_line[b] = line_end;
        out_stop[b] = inline_stop;
        out_html[b] = html_special;
        out_gfm[b] = gfm_extra;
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
            for (pat, offset) in [("www.example.com", 1usize), ("http://example.com", 5usize)] {
                let mut doc = vec![b'a'; boundary + 128];
                doc[boundary - offset..boundary - offset + pat.len()]
                    .copy_from_slice(pat.as_bytes());
                doc[boundary + 64] = b'\n';
                let mut buf = TileBuf::default();
                let mut cursor =
                    TileCursor::new(&doc, &mut buf, TileMaskLevel::Gfm4Mask, tile_size, 0);
                let (end, has_nul) = cursor.next_line_end(0);
                assert_eq!(end, boundary + 64);
                assert!(!has_nul);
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
