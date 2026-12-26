//! Checked 16-byte POD block tape and zero-`Drop` reusable storage for
//! the arena-free one-call HTML pipeline (decision 0100).

/// Architecture-aware default Stage-1 tile size: `4 KiB` on x86-64 (32 KiB L1d
/// friendly) and `8 KiB` on AArch64 and other targets (128 KiB L1d friendly).
#[cfg(target_arch = "x86_64")]
const DEFAULT_TILE_SIZE: TileSize = TileSize::Tile4K;
#[cfg(not(target_arch = "x86_64"))]
const DEFAULT_TILE_SIZE: TileSize = TileSize::Tile8K;

/// L1d tile window size for the 64-byte Stage-1 SIMD classifier.
///
/// Selectable across `4 KiB`, `8 KiB`, and `16 KiB` so benchmarks and
/// tests can evaluate L1 data cache crossover across `32 KiB` and
/// `128 KiB` L1d cache geometries.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileSize {
    /// 4 KiB tile (`64 × 64 B` blocks).
    Tile4K = 64,
    /// 8 KiB tile (`128 × 64 B` blocks).
    Tile8K = 128,
    /// 16 KiB tile (`256 × 64 B` blocks).
    Tile16K = 256,
}

impl Default for TileSize {
    #[inline]
    fn default() -> Self {
        DEFAULT_TILE_SIZE
    }
}

impl TileSize {
    /// Architecture-aware default tile size (`Tile4K` on `x86_64`,
    /// `Tile8K` on `aarch64` and other targets).
    #[must_use]
    #[inline]
    pub const fn default_for_target() -> Self {
        DEFAULT_TILE_SIZE
    }

    /// Number of 64-byte blocks in one tile.
    #[inline]
    pub(crate) const fn blocks(self) -> usize {
        self as usize
    }

    /// Number of input bytes in one tile.
    #[inline]
    pub(crate) const fn bytes(self) -> usize {
        (self as usize) * 64
    }
}

// ---------------------------------------------------------------------------
// Checked 16-byte POD BlockOp & 8-byte POD LineSlice
// ---------------------------------------------------------------------------

/// Tag identifying one operation in the linear Stage-2 → Stage-3 block tape.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpTag {
    OpenQuote = 0,
    CloseQuote = 1,
    OpenList = 2,
    CloseList = 3,
    OpenItem = 4,
    CloseItem = 5,
    Paragraph = 6,
    Heading = 7,
    ThematicBreak = 8,
    CodeBlock = 9,
    HtmlBlock = 10,
    #[cfg(feature = "native-gfm")]
    Table = 11,
}

// Per-op `flags: u8` bit definitions.
/// Leaf (`Paragraph` / `Heading`) or `CodeBlock` / `HtmlBlock`: content is
/// stored as `line_slices[start..start + end]` instead of contiguous
/// `&src[start..end]`.
pub(crate) const OP_FRAGMENTED: u8 = 1 << 0;
/// `Paragraph` / `Heading`: proven free of inline triggers, HTML specials,
/// GFM extras, trailing `\x0B`/`\x0C`, and internal trailing whitespace;
/// Stage 3 emits directly via `memcpy`.
pub(crate) const LEAF_CLEAN: u8 = 1 << 1;
/// `Paragraph` / `Heading`: proven free of inline triggers and GFM extras
/// (only HTML specials like `"` or `>` may occur); Stage 3 emits via
/// `escape_html_into` directly without entering `InlineSession`.
pub(crate) const LEAF_HTML_ESC_ONLY: u8 = 1 << 2;
/// `Paragraph` / `Heading` (GFM): proven free of `~`, `@`, `ww`, `:/`, and
/// `&` (no strikethrough, URL autolink, email autolink, or entity-encoded
/// `@` possible); Stage 3 streams through plain `render_inlines` while
/// `TapeSink` still enforces GFM `tagfilter` on raw HTML.
#[cfg(feature = "native-gfm")]
pub(crate) const LEAF_NO_GFM_INLINE: u8 = 1 << 3;

/// `OpenList`: list is tight (patched retroactively when the list closes).
pub(crate) const LIST_TIGHT: u8 = 1 << 0;
/// `OpenList`: ordered list (`<ol>`) rather than unordered (`<ul>`).
pub(crate) const LIST_ORDERED: u8 = 1 << 1;
/// `OpenList`: `extra` indexes `list_starts_u64` because `start > u32::MAX`.
pub(crate) const LIST_START_OVERFLOW: u8 = 1 << 2;

/// `OpenItem`: 2-bit native GFM tasklist state (`0 = none`, `1 = unchecked`,
/// `2 = checked`).
#[cfg(feature = "native-gfm")]
pub(crate) const ITEM_TASK_MASK: u8 = 0b11;

/// `CodeBlock`: fenced rather than indented.
pub(crate) const CODE_FENCED: u8 = 1 << 1;

/// Sentinel `extra` value on `CodeBlock` when no info string is present.
pub(crate) const NO_INFO: u32 = u32::MAX;

/// One 16-byte plain-old-data operation in the block tape.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockOp {
    pub(crate) tag: OpTag,
    pub(crate) flags: u8,
    /// `Heading`: level (`1..=6`); `HtmlBlock`: kind (`1..=7`); otherwise `0`.
    pub(crate) aux: u16,
    /// Contiguous `&src[start..end]` start, OR index into `line_slices`,
    /// OR `table_idx` for `OpTag::Table`.
    pub(crate) start: u32,
    /// Contiguous `&src[start..end]` end, OR slice count in `line_slices`.
    pub(crate) end: u32,
    /// `OpenList`: start number (or index into `list_starts_u64` if
    /// `LIST_START_OVERFLOW`); `CodeBlock`: index into `info_slices` (or
    /// `NO_INFO`).
    pub(crate) extra: u32,
}

/// One 8-byte plain-old-data line slice, indexing the full `u32::MAX` range
/// of either `src` or `TapeScratch::rebuilt_buf` (selected by the parallel
/// bit in `TapeScratch::rebuilt_bits`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct LineSlice {
    pub(crate) start: u32,
    pub(crate) end: u32,
}

/// Info string reference for a fenced code block (full `u32::MAX` range).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct InfoSlice {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) in_rebuilt: bool,
}

const _: () = {
    assert!(core::mem::size_of::<BlockOp>() == 16);
    assert!(!core::mem::needs_drop::<BlockOp>());
    assert!(core::mem::size_of::<LineSlice>() == 8);
    assert!(!core::mem::needs_drop::<LineSlice>());
    assert!(!core::mem::needs_drop::<InfoSlice>());
};

// ---------------------------------------------------------------------------
// Flat zero-Drop native GFM table storage (full u32 column counts)
// ---------------------------------------------------------------------------

/// `TapeTableCell::flags`: slice indexes `TapeTables::buf` rather than `src`.
#[cfg(feature = "native-gfm")]
pub(crate) const CELL_IN_BUF: u8 = 1 << 0;
/// `TapeTableCell::flags`: proven clean (direct `memcpy` bypass).
#[cfg(feature = "native-gfm")]
pub(crate) const CELL_CLEAN: u8 = 1 << 1;
/// `TapeTableCell::flags`: only HTML specials possible (`escape_html_into`
/// bypass).
#[cfg(feature = "native-gfm")]
pub(crate) const CELL_HTML_ESC_ONLY: u8 = 1 << 2;
/// `TapeTableCell::flags`: proven free of `~`, `@`, `ww`, `:/`, and `&`;
/// Stage 3 streams through plain `render_inlines` directly.
#[cfg(feature = "native-gfm")]
pub(crate) const CELL_NO_GFM_INLINE: u8 = 1 << 3;

/// One table stored flat in [`TapeTables`], with full 32-bit column count.
#[cfg(feature = "native-gfm")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TapeTable {
    pub(crate) align_start: u32,
    pub(crate) columns: u32,
    pub(crate) row_start: u32,
    pub(crate) row_len: u32,
}

/// One row stored flat in [`TapeTables`].
#[cfg(feature = "native-gfm")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TapeTableRow {
    pub(crate) cell_start: u32,
    pub(crate) cell_len: u32,
}

/// One cell stored flat in [`TapeTables`].
#[cfg(feature = "native-gfm")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TapeTableCell {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) flags: u8,
}

/// Scanned cell coordinates inside a row line before committing to
/// [`TapeTables`].
#[cfg(feature = "native-gfm")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScannedCell {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) escaped: bool,
}

#[cfg(feature = "native-gfm")]
const _: () = {
    assert!(!core::mem::needs_drop::<TapeTable>());
    assert!(!core::mem::needs_drop::<TapeTableRow>());
    assert!(!core::mem::needs_drop::<TapeTableCell>());
    assert!(!core::mem::needs_drop::<ScannedCell>());
};

/// Flat zero-drop table storage reused across `Session` calls.
#[cfg(feature = "native-gfm")]
#[derive(Default)]
pub(crate) struct TapeTables {
    pub(crate) tables: Vec<TapeTable>,
    pub(crate) align_words: Vec<u64>,
    pub(crate) rows: Vec<TapeTableRow>,
    pub(crate) cells: Vec<TapeTableCell>,
    pub(crate) buf: String,
    pub(crate) scan_cells: Vec<ScannedCell>,
    pub(crate) delim_cells: Vec<ScannedCell>,
}

#[cfg(feature = "native-gfm")]
impl TapeTables {
    #[inline]
    pub(crate) fn clear(&mut self) {
        self.tables.clear();
        self.align_words.clear();
        self.rows.clear();
        self.cells.clear();
        self.buf.clear();
        self.scan_cells.clear();
        self.delim_cells.clear();
    }

    /// Reads the 2-bit alignment code (`0=None, 1=Left, 2=Center, 3=Right`)
    /// for column `col` of `table`.
    #[inline]
    pub(crate) fn align_of(&self, table: &TapeTable, col: usize) -> usize {
        let word = self.align_words[table.align_start as usize + (col >> 5)];
        ((word >> ((col & 31) * 2)) & 3) as usize
    }

    /// Resolves `cell`'s text slice from `src` or `self.buf`.
    #[inline]
    pub(crate) fn cell_str<'s>(&'s self, src: &'s str, cell: TapeTableCell) -> &'s str {
        let (start, end) = (cell.start as usize, cell.end as usize);
        if cell.flags & CELL_IN_BUF != 0 {
            &self.buf[start..end]
        } else {
            &src[start..end]
        }
    }

    /// Packs 2-bit alignments from `delim_cells` over `delim_row`, returning
    /// the starting word index or `None` on `u32` overflow.
    pub(crate) fn push_aligns_from_delim(&mut self, delim_row: &[u8]) -> Option<u32> {
        let start = u32::try_from(self.align_words.len()).ok()?;
        let cols = self.delim_cells.len();
        let words = cols.div_ceil(32);
        let new_len = self.align_words.len().checked_add(words)?;
        u32::try_from(new_len).ok()?;
        self.align_words.resize(new_len, 0);
        for (col, cell) in self.delim_cells.iter().enumerate() {
            let slice = &delim_row[cell.start..cell.end];
            let left = slice.first() == Some(&b':');
            let right = slice.last() == Some(&b':');
            let code: u64 = match (left, right) {
                (false, false) => 0,
                (true, false) => 1,
                (true, true) => 2,
                (false, true) => 3,
            };
            if code != 0 {
                self.align_words[start as usize + (col >> 5)] |= code << ((col & 31) * 2);
            }
        }
        Some(start)
    }

    /// Pushes one cell into `self.cells`, borrowing from `src` at `src_base`
    /// when unescaped and borrowed, or copying / unescaping `\|` into
    /// `self.buf` with checked `u32` bounds.
    #[inline]
    pub(crate) fn push_cell(
        &mut self,
        row_text: &str,
        src_base: Option<usize>,
        cell: ScannedCell,
        clean_flags: u8,
    ) -> Option<()> {
        if !cell.escaped {
            if let Some(base) = src_base {
                let start = u32::try_from(base.checked_add(cell.start)?).ok()?;
                let end = u32::try_from(base.checked_add(cell.end)?).ok()?;
                self.cells.push(TapeTableCell {
                    start,
                    end,
                    flags: clean_flags,
                });
                return Some(());
            }
            let slice = &row_text[cell.start..cell.end];
            let start = self.buf.len();
            let end = start.checked_add(slice.len())?;
            let start_u32 = u32::try_from(start).ok()?;
            let end_u32 = u32::try_from(end).ok()?;
            self.buf.push_str(slice);
            self.cells.push(TapeTableCell {
                start: start_u32,
                end: end_u32,
                flags: CELL_IN_BUF,
            });
            return Some(());
        }
        let slice = &row_text[cell.start..cell.end];
        let start = self.buf.len();
        // Unescaping `\|` -> `|` never grows beyond `slice.len()`.
        let max_end = start.checked_add(slice.len())?;
        let start_u32 = u32::try_from(start).ok()?;
        u32::try_from(max_end).ok()?;
        crate::native_gfm::unescape_pipes_into(slice, &mut self.buf);
        let end_u32 = u32::try_from(self.buf.len()).ok()?;
        self.cells.push(TapeTableCell {
            start: start_u32,
            end: end_u32,
            flags: CELL_IN_BUF,
        });
        Some(())
    }
}

// ---------------------------------------------------------------------------
// Reusable Session scratch for the Stage-1/2/3 tape pipeline
// ---------------------------------------------------------------------------

/// All reusable buffers owned by [`Session`](crate::Session) for the
/// arena-free block-tape pipeline. Tape vectors hold `!needs_drop()` POD
/// elements so recycling between documents is O(1); `recycled_strings`
/// retains normalized link-definition key `String` capacities across calls
/// while `LinkDef<'a>` destinations/titles borrow straight from `src`
/// (zero clone allocations on reference resolution).
#[derive(Default)]
pub(crate) struct TapeScratch {
    pub(crate) tape: Vec<BlockOp>,
    pub(crate) line_slices: Vec<LineSlice>,
    pub(crate) rebuilt_bits: Vec<u64>,
    pub(crate) rebuilt_buf: String,
    pub(crate) info_slices: Vec<InfoSlice>,
    pub(crate) info_buf: String,
    pub(crate) list_starts_u64: Vec<u64>,
    pub(crate) tight_overflow: Vec<bool>,
    pub(crate) open: Vec<crate::stage1::blocks::OpenFrame>,
    pub(crate) def_join: String,
    pub(crate) label_buf: String,
    pub(crate) nul_line: Vec<u8>,
    /// Reusable `'static` link reference definition table retaining `HashMap`
    /// bucket capacity and recycled key `String`s across warm `Session` calls.
    pub(crate) link_defs: super::parallel_seam::TapeLinkDefs,
    pub(crate) tile: crate::stage1::tile::TileBuf,
    #[cfg(feature = "native-gfm")]
    pub(crate) tables: TapeTables,
}

const MAX_RECYCLED_STRINGS: usize = 2048;
const MAX_RECYCLED_STRING_CAP: usize = 4096;

/// Returns a `String` buffer back into `pool` for reuse, bounded by pool
/// size and capacity caps.
#[inline]
pub(crate) fn recycle_string(pool: &mut Vec<String>, mut s: String) {
    if pool.len() < MAX_RECYCLED_STRINGS && s.capacity() <= MAX_RECYCLED_STRING_CAP {
        s.clear();
        pool.push(s);
    }
}

/// Pops a cleared reusable `String` from `pool`, or returns an empty one.
#[inline]
pub(crate) fn take_recycled_string(pool: &mut Vec<String>) -> String {
    pool.pop().unwrap_or_default()
}

impl TapeScratch {
    /// Empties every buffer in O(1) while retaining all heap capacities.
    #[inline]
    pub(crate) fn clear(&mut self) {
        self.tape.clear();
        self.line_slices.clear();
        self.rebuilt_bits.clear();
        self.rebuilt_buf.clear();
        self.info_slices.clear();
        self.info_buf.clear();
        self.list_starts_u64.clear();
        self.tight_overflow.clear();
        self.open.clear();
        self.def_join.clear();
        self.label_buf.clear();
        self.nul_line.clear();
        self.link_defs.clear();
        #[cfg(feature = "native-gfm")]
        self.tables.clear();
    }

    /// Appends `bytes` to `self.rebuilt_buf`, returning `None` if the new
    /// length would exceed `u32::MAX` (triggering transparent fallback).
    #[inline]
    pub(crate) fn push_rebuilt(&mut self, bytes: &str) -> Option<(u32, u32)> {
        let start = self.rebuilt_buf.len();
        let end = start.checked_add(bytes.len())?;
        let start_u32 = u32::try_from(start).ok()?;
        let end_u32 = u32::try_from(end).ok()?;
        self.rebuilt_buf.push_str(bytes);
        Some((start_u32, end_u32))
    }

    /// Appends one `LineSlice` and its `in_rebuilt` bit, returning `None`
    /// if the slice table would overflow `u32::MAX`.
    #[inline]
    pub(crate) fn push_line_slice(
        &mut self,
        start: u32,
        end: u32,
        in_rebuilt: bool,
    ) -> Option<u32> {
        let idx = u32::try_from(self.line_slices.len()).ok()?;
        self.line_slices.push(LineSlice { start, end });
        let word = (idx as usize) >> 6;
        let bit = 1u64 << ((idx as usize) & 63);
        if self.rebuilt_bits.len() <= word {
            self.rebuilt_bits.resize(word + 1, 0);
        }
        if in_rebuilt {
            self.rebuilt_bits[word] |= bit;
        } else {
            self.rebuilt_bits[word] &= !bit;
        }
        Some(idx)
    }

    /// Whether `line_slices[idx]` indexes `rebuilt_buf` rather than `src`.
    #[inline]
    pub(crate) fn slice_in_rebuilt(&self, idx: usize) -> bool {
        let word = idx >> 6;
        let bit = 1u64 << (idx & 63);
        self.rebuilt_bits.get(word).is_some_and(|w| (w & bit) != 0)
    }

    /// Resolves `line_slices[idx]` to its `&str` slice from `src` or
    /// `rebuilt_buf`.
    #[inline]
    pub(crate) fn slice_str<'s>(&'s self, src: &'s str, idx: usize) -> &'s str {
        let sl = self.line_slices[idx];
        let (start, end) = (sl.start as usize, sl.end as usize);
        if self.slice_in_rebuilt(idx) {
            &self.rebuilt_buf[start..end]
        } else {
            &src[start..end]
        }
    }
}

#[cfg(all(feature = "native-gfm", not(target_arch = "wasm32")))]
impl TapeTables {
    /// Total heap backing capacity retained by this table scratch, in bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        self.tables
            .capacity()
            .saturating_mul(core::mem::size_of::<TapeTable>())
            .saturating_add(
                self.align_words
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u64>()),
            )
            .saturating_add(
                self.rows
                    .capacity()
                    .saturating_mul(core::mem::size_of::<TapeTableRow>()),
            )
            .saturating_add(
                self.cells
                    .capacity()
                    .saturating_mul(core::mem::size_of::<TapeTableCell>()),
            )
            .saturating_add(self.buf.capacity())
            .saturating_add(
                self.scan_cells
                    .capacity()
                    .saturating_mul(core::mem::size_of::<ScannedCell>()),
            )
            .saturating_add(
                self.delim_cells
                    .capacity()
                    .saturating_mul(core::mem::size_of::<ScannedCell>()),
            )
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl TapeScratch {
    /// Total heap backing capacity retained by this tape scratch, in bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        let total = self
            .tape
            .capacity()
            .saturating_mul(core::mem::size_of::<BlockOp>())
            .saturating_add(
                self.line_slices
                    .capacity()
                    .saturating_mul(core::mem::size_of::<LineSlice>()),
            )
            .saturating_add(
                self.rebuilt_bits
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u64>()),
            )
            .saturating_add(self.rebuilt_buf.capacity())
            .saturating_add(
                self.info_slices
                    .capacity()
                    .saturating_mul(core::mem::size_of::<InfoSlice>()),
            )
            .saturating_add(self.info_buf.capacity())
            .saturating_add(
                self.list_starts_u64
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u64>()),
            )
            .saturating_add(
                self.tight_overflow
                    .capacity()
                    .saturating_mul(core::mem::size_of::<bool>()),
            )
            .saturating_add(
                self.open
                    .capacity()
                    .saturating_mul(core::mem::size_of::<crate::stage1::blocks::OpenFrame>()),
            )
            .saturating_add(self.def_join.capacity())
            .saturating_add(self.label_buf.capacity())
            .saturating_add(self.nul_line.capacity())
            .saturating_add(self.link_defs.retained_bytes())
            .saturating_add(
                self.tile
                    .line
                    .capacity()
                    .saturating_add(self.tile.stop.capacity())
                    .saturating_add(self.tile.html.capacity())
                    .saturating_add(self.tile.gfm.capacity())
                    .saturating_mul(core::mem::size_of::<u64>()),
            );
        #[cfg(feature = "native-gfm")]
        let total = total.saturating_add(self.tables.retained_bytes());
        total
    }
}
