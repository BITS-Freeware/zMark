//! Native GitHub Flavored Markdown fast path for one-call HTML
//! (`Session::to_html` and `to_html`, decisions 0099, 0104, and 0105).
//!
//! Enabled by default in `zmark-core` and `zmark-ext` (100%
//! `#![forbid(unsafe_code)]`) on native targets as well as the default
//! full WebAssembly module and opt-in `./html-simd`, while disabled via
//! `default-features = false` in the lean page-load `./html` bundle.
//!
//! Trust identity is core-owned, stateless, and non-delegable:
//! `zmark-ext`'s canonical GFM constructors return the five private
//! non-ZST `Arc<dyn Extension>` values defined here, each returning an
//! opaque [`NativeGfmToken`] binding both its private discriminant and
//! the live data pointer of `self`. `Prepared` computes a runtime
//! [`GfmMask`] over the registered extensions when every registered
//! extension returns a matching token whose pointer equals the trait
//! object's own data pointer, with no duplicate GFM extensions, no
//! extra extensions, no non-canonical extension options, and no
//! reference backtick memo. Under `stage1`, any non-empty subset (`31`
//! masks in any registration order) promotes to the masked fast path;
//! without `stage1`, `render_native_gfm` requires `GfmMask::ALL`.
//! Single-core `Session::to_html` and `to_html` also promote when a
//! `CodeHighlighter` is installed (after pre-render overflow checks),
//! while parallel worker dispatch keeps highlighters on the serial path.
//! Because the canonical types are private non-ZST values only handed
//! out behind `Arc<dyn Extension>`, an external wrapper that delegates
//! `native_gfm_token()` returns the inner allocation's pointer, which
//! cannot equal the wrapper's own allocation pointer.

use std::borrow::Cow;
use std::sync::Arc;

use crate::arena::NodeId;
use crate::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, CoreNode, ExtNode,
    Extension, Incremental, InlineTriggerCtx, KindDecl, Name, OverrideChildren, Run,
    StartContainer, StreamNode, TextLink, TreeCtx,
};
use crate::inline::unicode::{is_punct_or_symbol, is_space};
use crate::node::{LinkData, Node};
#[doc(hidden)]
pub use crate::prepared::GfmMask;
use crate::span::Span;

/// Whether the `stage1` block-tape pipeline is compiled into this build
/// (used by integration tests verifying partial-GFM promotion vs the
/// non-`stage1` `GfmMask::ALL` guard).
#[doc(hidden)]
pub const HAS_STAGE1: bool = cfg!(feature = "stage1");

// ---------------------------------------------------------------------------
// Core-owned non-delegable identity tokens (zero global state)
// ---------------------------------------------------------------------------

/// Core-owned, lifetime-bound, non-delegable token identifying one of
/// the five canonical GFM built-in extensions. Both its discriminant
/// and the receiver pointer it was minted for are private to
/// `zmark-core`, and its lifetime ties it to `&'a self` without `Copy`
/// or `Clone`, so external safe code can neither forge a token,
/// delegate a built-in's token from a wrapper, nor retain a token
/// past the canonical extension's lifetime.
#[doc(hidden)]
#[derive(Debug)]
pub struct NativeGfmToken<'a> {
    kind: u8,
    receiver: *const (),
    _life: std::marker::PhantomData<&'a ()>,
}

const KIND_TABLES: u8 = 0;
const KIND_STRIKETHROUGH: u8 = 1;
const KIND_AUTOLINK: u8 = 2;
const KIND_TASKLIST: u8 = 3;
const KIND_TAGFILTER: u8 = 4;

impl<'a> NativeGfmToken<'a> {
    #[inline]
    fn mint<T>(kind: u8, this: &'a T) -> Self {
        Self {
            kind,
            receiver: std::ptr::from_ref(this).cast::<()>(),
            _life: std::marker::PhantomData,
        }
    }

    #[inline]
    fn verified_bit(self, ext: &dyn Extension) -> Option<u8> {
        if !std::ptr::eq(self.receiver, std::ptr::from_ref(ext).cast::<()>()) {
            return None;
        }
        match self.kind {
            KIND_TABLES => Some(GfmMask::TABLES.bits()),
            KIND_STRIKETHROUGH => Some(GfmMask::STRIKETHROUGH.bits()),
            KIND_AUTOLINK => Some(GfmMask::AUTOLINK.bits()),
            KIND_TASKLIST => Some(GfmMask::TASKLIST.bits()),
            KIND_TAGFILTER => Some(GfmMask::TAGFILTER.bits()),
            _ => None,
        }
    }
}

/// Core-owned canonical GFM `tables` extension.
#[doc(hidden)]
#[must_use]
pub fn tables() -> Arc<dyn Extension> {
    Arc::new(CanonicalTables(KIND_TABLES))
}

/// Core-owned canonical GFM `strikethrough` extension.
#[doc(hidden)]
#[must_use]
pub fn strikethrough() -> Arc<dyn Extension> {
    Arc::new(CanonicalStrikethrough(KIND_STRIKETHROUGH))
}

/// Core-owned canonical GFM `autolink` extension.
#[doc(hidden)]
#[must_use]
pub fn autolink() -> Arc<dyn Extension> {
    Arc::new(CanonicalAutolink(KIND_AUTOLINK))
}

/// Core-owned canonical GFM `tasklist` extension.
#[doc(hidden)]
#[must_use]
pub fn tasklist() -> Arc<dyn Extension> {
    Arc::new(CanonicalTasklist(KIND_TASKLIST))
}

/// Core-owned canonical GFM `tagfilter` extension.
#[doc(hidden)]
#[must_use]
pub fn tagfilter() -> Arc<dyn Extension> {
    Arc::new(CanonicalTagfilter(KIND_TAGFILTER))
}

/// Returns `true` when `ext` is one of the five core-owned canonical GFM
/// extensions verified by receiver-pointer identity.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn is_canonical_gfm_extension(ext: &dyn Extension) -> bool {
    ext.native_gfm_token()
        .and_then(|token| token.verified_bit(ext))
        .is_some()
}

/// Returns `Some(mask)` when `extensions` consists solely of `0..=5`
/// distinct canonical GFM extensions with receiver-pointer-verified
/// [`NativeGfmToken`]s (in any order, with zero duplicates), or `None`
/// otherwise.
pub(crate) fn canonical_gfm_mask(extensions: &[Arc<dyn Extension>]) -> Option<GfmMask> {
    if extensions.is_empty() {
        return Some(GfmMask::NONE);
    }
    if extensions.len() > 5 {
        return None;
    }
    let mut mask = 0u8;
    for ext in extensions {
        let ext_ref = ext.as_ref();
        let bit = ext_ref.native_gfm_token()?.verified_bit(ext_ref)?;
        if (mask & bit) != 0 {
            return None;
        }
        mask |= bit;
    }
    Some(GfmMask::from_bits(mask))
}

// ---------------------------------------------------------------------------
// Borrow-free SWAR helper
// ---------------------------------------------------------------------------

const LO: u64 = 0x0101_0101_0101_0101;
const HI: u64 = 0x8080_8080_8080_8080;

/// Exact per-lane byte equality with zero cross-lane borrow or carry:
/// lane `k`'s high bit (`1 << (8*k + 7)`) is 1 iff lane `k` equals
/// `byte`, independent of all other lanes.
#[inline(always)]
fn eq_exact(word: u64, byte: u8) -> u64 {
    let x = word ^ (LO * u64::from(byte));
    !(((x & !HI).wrapping_add(!HI)) | x | !HI)
}

// ---------------------------------------------------------------------------
// Flat-slice zero-alloc table + tasklist store (reused across Session)
// ---------------------------------------------------------------------------

/// One table stored flat in [`TableStore`].
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NativeTable {
    /// Start index in `TableStore::align_words` (32 cols per `u64`, 2 bits/col).
    pub(crate) align_start: u32,
    /// Number of columns declared by the delimiter row.
    pub(crate) columns: u32,
    /// Start index in `TableStore::rows` (row 0 is the header).
    pub(crate) row_start: u32,
    /// Total rows including the header row.
    pub(crate) row_len: u32,
}

/// One row stored flat in [`TableStore`].
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NativeTableRow {
    /// Start index in `TableStore::cells`.
    pub(crate) cell_start: u32,
    /// Actual (non-padded) cells stored (`<= table.columns`).
    pub(crate) cell_len: u32,
}

/// One cell stored flat in [`TableStore`].
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NativeTableCell {
    /// Start byte offset in `src` (if `!in_buf`) or `TableStore::buf` (if `in_buf`).
    pub(crate) start: u32,
    /// End byte offset.
    pub(crate) end: u32,
    /// Whether `[start..end]` indexes `TableStore::buf` rather than `src`.
    pub(crate) in_buf: bool,
}

/// One scanned cell before being committed into [`TableStore::cells`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScannedCell {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) escaped: bool,
}

/// Reusable storage for native GFM tables and tasklist item states
/// during a one-call parse + render.
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
#[derive(Default)]
pub(crate) struct TableStore {
    pub(crate) tables: Vec<NativeTable>,
    pub(crate) align_words: Vec<u64>,
    pub(crate) rows: Vec<NativeTableRow>,
    pub(crate) cells: Vec<NativeTableCell>,
    /// Text buffer for cells that required `\|` unescaping or came from
    /// non-borrowed paragraph/NUL lines.
    pub(crate) buf: String,
    /// Per-node 1-based index into `tables` (0 = not a native table).
    /// Grown lazily only when a document actually contains a table.
    pub(crate) table_of: Vec<u32>,
    /// Per-node tasklist state (0 = normal item, 1 = unchecked, 2 = checked).
    /// Grown lazily only when a document actually contains a tasklist item.
    pub(crate) task_items: Vec<u8>,
    /// Reusable scratch cell slice during row scanning (0 warm allocs).
    pub(crate) scan_cells: Vec<ScannedCell>,
    /// Reusable delimiter cell scratch during header probing.
    pub(crate) delim_cells: Vec<ScannedCell>,
    /// Set when any 32-bit offset or index in `TableStore` overflows
    /// (for example when NUL replacement expands owned cell storage
    /// past `u32::MAX`), signaling the caller to fall back to the
    /// standard tree path without panicking.
    pub(crate) overflow: bool,
}

/// Checked conversion of a `[start, end)` byte range into `u32` offsets.
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
#[inline]
pub(crate) fn checked_u32_range(start: usize, end: usize) -> Option<(u32, u32)> {
    let start = u32::try_from(start).ok()?;
    let end = u32::try_from(end).ok()?;
    (start <= end).then_some((start, end))
}

#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
impl TableStore {
    /// Empties all vectors while keeping their heap capacities for reuse.
    pub(crate) fn clear(&mut self) {
        self.tables.clear();
        self.align_words.clear();
        self.rows.clear();
        self.cells.clear();
        self.buf.clear();
        self.table_of.clear();
        self.task_items.clear();
        self.scan_cells.clear();
        self.delim_cells.clear();
        self.overflow = false;
    }

    /// Registers `id` as holding native table `table_idx`.
    pub(crate) fn bind_table(&mut self, id: NodeId, table_idx: u32) {
        let index = id.index();
        if self.table_of.len() <= index {
            self.table_of.resize(index + 1, 0);
        }
        self.table_of[index] = table_idx + 1;
    }

    /// The native table bound to `id`, if any.
    #[inline]
    pub(crate) fn table_for(&self, id: NodeId) -> Option<&NativeTable> {
        let raw = *self.table_of.get(id.index())?;
        raw.checked_sub(1).map(|idx| &self.tables[idx as usize])
    }

    /// Records the tasklist state of list item `id` (`1` unchecked, `2` checked).
    pub(crate) fn set_task_state(&mut self, id: NodeId, state: u8) {
        let index = id.index();
        if self.task_items.len() <= index {
            self.task_items.resize(index + 1, 0);
        }
        self.task_items[index] = state;
    }

    /// The tasklist state of list item `id` (`0` none, `1` unchecked, `2` checked).
    #[inline]
    pub(crate) fn task_state(&self, id: NodeId) -> u8 {
        if self.task_items.is_empty() {
            return 0;
        }
        self.task_items.get(id.index()).copied().unwrap_or(0)
    }

    /// Reads the 2-bit alignment code (`0=None, 1=Left, 2=Center, 3=Right`)
    /// for column `col` of `table`.
    #[inline]
    pub(crate) fn align_of(&self, table: &NativeTable, col: usize) -> usize {
        let word = self.align_words[table.align_start as usize + (col >> 5)];
        ((word >> ((col & 31) * 2)) & 3) as usize
    }

    /// Resolves `cell`'s text slice from either `src` or `self.buf`.
    #[inline]
    pub(crate) fn cell_str<'s>(&'s self, src: &'s str, cell: NativeTableCell) -> &'s str {
        let (start, end) = (cell.start as usize, cell.end as usize);
        if cell.in_buf {
            &self.buf[start..end]
        } else {
            &src[start..end]
        }
    }

    /// Pushes one cell's text into `self.cells`, borrowing directly from
    /// `src` at `src_base` when unescaped and borrowed, or copying /
    /// unescaping `\|` into `self.buf`. Sets `self.overflow` instead of
    /// truncating if any offset exceeds `u32::MAX`.
    #[inline]
    pub(crate) fn push_cell(&mut self, row_text: &str, src_base: Option<usize>, cell: ScannedCell) {
        if self.overflow {
            return;
        }
        if !cell.escaped {
            if let Some(base) = src_base {
                let Some(start) = base.checked_add(cell.start) else {
                    self.overflow = true;
                    return;
                };
                let Some(end) = base.checked_add(cell.end) else {
                    self.overflow = true;
                    return;
                };
                let Some((start, end)) = checked_u32_range(start, end) else {
                    self.overflow = true;
                    return;
                };
                self.cells.push(NativeTableCell {
                    start,
                    end,
                    in_buf: false,
                });
                return;
            }
            let slice = &row_text[cell.start..cell.end];
            let start = self.buf.len();
            let Some(end) = start.checked_add(slice.len()) else {
                self.overflow = true;
                return;
            };
            let Some((start_u32, end_u32)) = checked_u32_range(start, end) else {
                self.overflow = true;
                return;
            };
            self.buf.push_str(slice);
            self.cells.push(NativeTableCell {
                start: start_u32,
                end: end_u32,
                in_buf: true,
            });
            return;
        }
        let slice = &row_text[cell.start..cell.end];
        let start = self.buf.len();
        // Unescaping `\|` never increases byte length, so pre-check the
        // upper bound before mutating `self.buf`.
        let Some(max_end) = start.checked_add(slice.len()) else {
            self.overflow = true;
            return;
        };
        if checked_u32_range(start, max_end).is_none() {
            self.overflow = true;
            return;
        }
        unescape_pipes_into(slice, &mut self.buf);
        let Some((start_u32, end_u32)) = checked_u32_range(start, self.buf.len()) else {
            self.overflow = true;
            return;
        };
        self.cells.push(NativeTableCell {
            start: start_u32,
            end: end_u32,
            in_buf: true,
        });
    }

    /// Packs alignment codes (`0=None, 1=Left, 2=Center, 3=Right`) for
    /// `delim_cells` over `delim_row` into `self.align_words`, returning
    /// the starting word index.
    pub(crate) fn push_aligns_from_delim(&mut self, delim_row: &[u8]) -> u32 {
        if self.overflow {
            return 0;
        }
        let Ok(start) = u32::try_from(self.align_words.len()) else {
            self.overflow = true;
            return 0;
        };
        let cols = self.delim_cells.len();
        let words = cols.div_ceil(32);
        let Some(new_len) = self.align_words.len().checked_add(words) else {
            self.overflow = true;
            return 0;
        };
        if u32::try_from(new_len).is_err() {
            self.overflow = true;
            return 0;
        }
        self.align_words.resize(new_len, 0);
        for (col, cell) in self.delim_cells.iter().enumerate() {
            let slice = &delim_row[cell.start..cell.end];
            let code = align_code(slice);
            if code != 0 {
                self.align_words[start as usize + (col >> 5)] |= code << ((col & 31) * 2);
            }
        }
        start
    }
}

/// Unescapes `\|` to `|` from `raw` directly into `out`.
pub(crate) fn unescape_pipes_into(raw: &str, out: &mut String) {
    let bytes = raw.as_bytes();
    let mut from = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'|') {
            out.push_str(&raw[from..i]);
            out.push('|');
            i += 2;
            from = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&raw[from..]);
}

/// 2-bit alignment code for a trimmed delimiter cell.
#[inline]
fn align_code(cell: &[u8]) -> u64 {
    let left = cell.first() == Some(&b':');
    let right = cell.last() == Some(&b':');
    match (left, right) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    }
}

// ---------------------------------------------------------------------------
// Table grammar & borrow-free SWAR pipe scanner (decision 0070)
// ---------------------------------------------------------------------------

/// `MAX_AUTOCOMPLETED_CELLS` from cmark-gfm.
pub(crate) const MAX_PADDED_CELLS: usize = 0x8_0000;
/// Base padding floor per table (decision 0070).
pub(crate) const PADDING_FLOOR: usize = 0x4000;
/// Padding allowed per byte of the table's own rows beyond the floor.
pub(crate) const PADDING_PER_BYTE: usize = 32;

/// Strict padding limit for a table that has read `bytes` of rows
/// (decision 0070).
#[inline]
pub(crate) fn padding_limit(bytes: usize) -> usize {
    PADDING_FLOOR
        .max(PADDING_PER_BYTE.saturating_mul(bytes))
        .min(MAX_PADDED_CELLS)
}

#[inline(always)]
fn is_scanner_space_byte(byte: u8) -> bool {
    byte <= b' ' && matches!(byte, b' ' | b'\t' | b'\x0b' | b'\x0c')
}

#[inline]
fn is_scanner_space(byte: Option<&u8>) -> bool {
    byte.is_some_and(|&b| is_scanner_space_byte(b))
}

#[inline]
fn is_trim_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

/// Whether `input` is a valid GFM table delimiter row.
pub(crate) fn scan_delimiter_row(input: &[u8]) -> bool {
    let mut index = usize::from(input.first() == Some(&b'|'));
    if !marker_at(input, &mut index) {
        return false;
    }
    while input.get(index) == Some(&b'|') {
        let mut after = index + 1;
        if !marker_at(input, &mut after) {
            after = index + 1;
            while is_scanner_space(input.get(after)) {
                after += 1;
            }
            return after == input.len();
        }
        index = after;
    }
    index == input.len()
}

fn marker_at(input: &[u8], index: &mut usize) -> bool {
    let len = input.len();
    while is_scanner_space(input.get(*index)) {
        *index += 1;
    }
    if input.get(*index) == Some(&b':') {
        *index += 1;
    }
    let dash_start = *index;
    while input.get(*index) == Some(&b'-') {
        *index += 1;
    }
    if *index == dash_start {
        return false;
    }
    if input.get(*index) == Some(&b':') {
        *index += 1;
    }
    while is_scanner_space(input.get(*index)) {
        *index += 1;
    }
    *index <= len
}

#[inline]
fn scan_cell_end(input: &[u8], offset: usize) -> usize {
    if input.get(offset) != Some(&b'|') {
        return 0;
    }
    let mut end = offset + 1;
    while is_scanner_space(input.get(end)) {
        end += 1;
    }
    end - offset
}

/// Trims leading/trailing ASCII space and tab from `input[start..end]`
/// and appends one [`ScannedCell`] to `out`.
#[inline(always)]
fn push_trimmed_cell(
    input: &[u8],
    mut start: usize,
    mut end: usize,
    escaped: bool,
    out: &mut Vec<ScannedCell>,
) {
    while start < end && is_trim_space(input[start]) {
        start += 1;
    }
    while end > start && is_trim_space(input[end - 1]) {
        end -= 1;
    }
    out.push(ScannedCell {
        start,
        end,
        escaped,
    });
}

/// Scans a table row out of `input` into `out` (reusing its capacity),
/// returning `Some(paragraph_offset)` where the last row-shaped line
/// starts, or `None` when `input` does not end with a valid row.
///
/// Uses a single-pass borrow-free 8-byte SWAR loop so every byte of a
/// row is loaded at most once (extracting multiple narrow cells from a
/// single `u64` word), and hands wide cells (`>= 16` bytes without a
/// pipe) off to `zmark_simd::find_table_cell_end` when vector scans are
/// enabled.
pub(crate) fn scan_row_into(input: &[u8], out: &mut Vec<ScannedCell>) -> Option<usize> {
    out.clear();
    let len = input.len();
    let mut at = scan_cell_end(input, 0);
    let mut cell_start = at;
    let mut paragraph_offset = 0;
    let mut prev_bs: u64 = 0;
    let mut escaped = false;

    loop {
        if at + 8 <= len {
            let word = u64::from_le_bytes(input[at..at + 8].try_into().expect("8 bytes"));
            let pipes = eq_exact(word, b'|');
            let bs = eq_exact(word, b'\\');
            let nls = eq_exact(word, b'\n');
            let escaped_pipes = ((bs << 8) | prev_bs) & pipes;
            let mut stops = (pipes & !escaped_pipes) | nls;

            if stops == 0 {
                escaped |= escaped_pipes != 0;
                prev_bs = bs >> 56;
                at += 8;
                #[cfg(feature = "simd")]
                if zmark_simd::VECTORS && at - cell_start >= 16 {
                    // If byte `at - 1` is `\`, start SIMD at `at - 1` so
                    // `find_table_cell_end` (carry = 0) still escapes `at`
                    // when it is `|`.
                    let resume = if prev_bs != 0 { at - 1 } else { at };
                    if len - resume >= 16 {
                        let (end, escaped_tail) = zmark_simd::find_table_cell_end(input, resume);
                        escaped |= escaped_tail;
                        at = end;
                        prev_bs = 0;
                        if at == len {
                            push_trimmed_cell(input, cell_start, at, escaped, out);
                            break;
                        }
                        if input[at] == b'|' {
                            push_trimmed_cell(input, cell_start, at, escaped, out);
                            at += scan_cell_end(input, at);
                            cell_start = at;
                            escaped = false;
                            if at == len {
                                break;
                            }
                            continue;
                        }
                        // input[at] == b'\n'
                        if at > cell_start {
                            push_trimmed_cell(input, cell_start, at, escaped, out);
                        }
                        at += 1;
                        if at == len {
                            break;
                        }
                        paragraph_offset = at;
                        out.clear();
                        at += scan_cell_end(input, at);
                        cell_start = at;
                        escaped = false;
                        continue;
                    }
                }
                continue;
            }

            let word_end = at + 8;
            let mut word_pos = at;
            while stops != 0 {
                let lane = (stops.trailing_zeros() / 8) as usize;
                let stop_pos = at + lane;
                let from_lane = word_pos - at;
                let mask_hi = if lane == 0 {
                    0
                } else {
                    u64::MAX >> (64 - lane * 8)
                };
                let mask_lo = if from_lane == 0 {
                    u64::MAX
                } else {
                    u64::MAX << (from_lane * 8)
                };
                escaped |= (escaped_pipes & mask_hi & mask_lo) != 0;

                if input[stop_pos] == b'|' {
                    push_trimmed_cell(input, cell_start, stop_pos, escaped, out);
                    let mut next = stop_pos + 1;
                    while next < len && is_scanner_space_byte(input[next]) {
                        next += 1;
                    }
                    cell_start = next;
                    escaped = false;
                    if next >= word_end {
                        at = next;
                        prev_bs = 0;
                        break;
                    }
                    word_pos = next;
                    let keep_shift = (next - at) * 8;
                    stops &= u64::MAX << keep_shift;
                    if stops == 0 {
                        escaped = (escaped_pipes & (u64::MAX << keep_shift)) != 0;
                        prev_bs = bs >> 56;
                        at = word_end;
                        break;
                    }
                } else {
                    // input[stop_pos] == b'\n'
                    if stop_pos > cell_start {
                        push_trimmed_cell(input, cell_start, stop_pos, escaped, out);
                    }
                    let next = stop_pos + 1;
                    if next == len {
                        at = len;
                        cell_start = len;
                        break;
                    }
                    paragraph_offset = next;
                    out.clear();
                    at = next + scan_cell_end(input, next);
                    cell_start = at;
                    prev_bs = 0;
                    escaped = false;
                    break;
                }
            }
            if at == len {
                if at > cell_start {
                    push_trimmed_cell(input, cell_start, at, escaped, out);
                }
                break;
            }
            continue;
        }

        // Scalar tail (< 8 bytes remaining).
        let mut prev_was_bs = prev_bs != 0;
        while at < len {
            let byte = input[at];
            if byte == b'\n' {
                if at > cell_start {
                    push_trimmed_cell(input, cell_start, at, escaped, out);
                }
                at += 1;
                if at == len {
                    cell_start = len;
                    break;
                }
                paragraph_offset = at;
                out.clear();
                at += scan_cell_end(input, at);
                cell_start = at;
                prev_was_bs = false;
                escaped = false;
                continue;
            }
            if byte == b'|' {
                if prev_was_bs {
                    escaped = true;
                    prev_was_bs = false;
                    at += 1;
                    continue;
                }
                push_trimmed_cell(input, cell_start, at, escaped, out);
                at += scan_cell_end(input, at);
                cell_start = at;
                prev_was_bs = false;
                escaped = false;
                continue;
            }
            prev_was_bs = byte == b'\\';
            at += 1;
        }
        if at == len && at > cell_start {
            push_trimmed_cell(input, cell_start, at, escaped, out);
        }
        break;
    }

    if out.is_empty() {
        return None;
    }
    Some(paragraph_offset)
}

// ---------------------------------------------------------------------------
// Native GFM autolink bigram prefilter & matchers
// ---------------------------------------------------------------------------

/// Finds the first index `i >= from` where `bytes[i..]` starts with
/// `b"ww"` or `b":/"`, or `bytes.len()` when none does.
///
/// Dispatches to `zmark_simd::find_gfm_autolink_bigram` when vector
/// scans are enabled and `bytes` meets the vector threshold, falling
/// back to borrow-free 8-byte SWAR on short slices and scalar targets.
#[inline]
pub(crate) fn find_gfm_autolink_bigram(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if len < 2 || from >= len - 1 {
        return len;
    }
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && (len >= 17 || (cfg!(target_arch = "aarch64") && len >= 16)) {
        return zmark_simd::find_gfm_autolink_bigram(bytes, from);
    }
    let mut at = from;
    while at + 9 <= len {
        let w0 = u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"));
        let w1 = u64::from_le_bytes(bytes[at + 1..at + 9].try_into().expect("8 bytes"));
        let hits =
            (eq_exact(w0, b'w') & eq_exact(w1, b'w')) | (eq_exact(w0, b':') & eq_exact(w1, b'/'));
        if hits != 0 {
            return at + (hits.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    while at + 1 < len {
        let a = bytes[at];
        let b = bytes[at + 1];
        if (a == b'w' && b == b'w') || (a == b':' && b == b'/') {
            return at;
        }
        at += 1;
    }
    len
}

#[inline]
fn is_space_byte(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

fn decode_char(data: &[u8]) -> Option<(char, usize)> {
    let first = *data.first()?;
    let len = match first {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    if data.len() < len {
        return None;
    }
    let text = std::str::from_utf8(&data[..len]).ok()?;
    let ch = text.chars().next()?;
    Some((ch, len))
}

fn valid_hostchar_len(data: &[u8]) -> Option<usize> {
    let (ch, len) = decode_char(data)?;
    (!is_space(ch) && !is_punct_or_symbol(ch)).then_some(len)
}

fn is_valid_hostchar(data: &[u8]) -> bool {
    valid_hostchar_len(data).is_some()
}

#[inline]
fn is_safe_scheme(scheme: &[u8]) -> bool {
    matches!(scheme.len(), 3..=5)
        && (scheme.eq_ignore_ascii_case(b"http")
            || scheme.eq_ignore_ascii_case(b"https")
            || scheme.eq_ignore_ascii_case(b"ftp"))
}

fn check_domain(data: &[u8], size: usize, allow_short: bool) -> usize {
    let mut np = 0usize;
    let mut uscore1 = 0usize;
    let mut uscore2 = 0usize;
    let mut i = decode_char(data).map_or(1, |(_, len)| len);
    while i < size.saturating_sub(1) {
        if data.get(i) == Some(&b'\\') && i < size.saturating_sub(2) {
            i += 1;
        }
        let Some(&byte) = data.get(i) else {
            break;
        };
        if byte == b'_' {
            uscore2 += 1;
            i += 1;
        } else if byte == b'.' {
            uscore1 = uscore2;
            uscore2 = 0;
            np += 1;
            i += 1;
        } else if byte == b'-' {
            i += 1;
        } else if let Some(len) = valid_hostchar_len(&data[i..]) {
            i += len;
        } else {
            break;
        }
    }

    if (uscore1 > 0 || uscore2 > 0) && np <= 10 {
        return 0;
    }
    if allow_short {
        return i.min(size);
    }
    if np > 0 { i } else { 0 }
}

fn autolink_delim(data: &[u8], mut link_end: usize, in_extension_bracket: bool) -> usize {
    let mut closing = 0usize;
    let mut opening = 0usize;
    let mut square = 0usize;

    for (i, byte) in data.iter().enumerate().take(link_end) {
        match byte {
            b'(' => opening += 1,
            b')' => closing += 1,
            b'[' if in_extension_bracket => square += 1,
            b']' if in_extension_bracket => {
                if square == 0 {
                    link_end = i;
                    break;
                }
                square -= 1;
            }
            _ => {}
        }
    }

    while link_end > 0 {
        match data[link_end - 1] {
            b')' => {
                if closing <= opening {
                    return link_end;
                }
                closing -= 1;
                link_end -= 1;
            }
            b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"' => {
                link_end -= 1;
            }
            b';' => {
                if link_end >= 2 {
                    let mut new_end = link_end - 2;
                    while new_end > 0 && data[new_end].is_ascii_alphabetic() {
                        new_end -= 1;
                    }
                    if new_end < link_end - 2 && data[new_end] == b'&' {
                        link_end = new_end;
                    } else {
                        link_end -= 1;
                    }
                } else {
                    link_end -= 1;
                }
            }
            _ => return link_end,
        }
    }

    link_end
}

/// Attempts a `www.` autolink match at the current position. Returns
/// the matched byte length `link_end` on match.
pub(crate) fn match_www(
    preceding: Option<u8>,
    data: &[u8],
    line_break_follows: bool,
) -> Option<usize> {
    match preceding {
        None | Some(b'*' | b'_' | b'~' | b'(') => {}
        Some(byte) if is_space_byte(byte) => {}
        _ => return None,
    }
    if !data.starts_with(b"www.") {
        return None;
    }
    let size = data.len().saturating_add(usize::from(line_break_follows));
    let mut link_end = check_domain(data, size, false);
    if link_end == 0 {
        return None;
    }
    while link_end < data.len() && !is_space_byte(data[link_end]) && data[link_end] != b'<' {
        link_end += 1;
    }
    Some(autolink_delim(data, link_end, false))
}

/// Attempts a scheme URL (`http://`, `https://`, `ftp://`) autolink
/// match at the current position. Returns `(rewind, link_end)` on match.
pub(crate) fn match_url(
    before: &[u8],
    data: &[u8],
    line_break_follows: bool,
) -> Option<(usize, usize)> {
    if !data.starts_with(b"://") {
        return None;
    }
    let max_rewind = before.len();
    let mut rewind = 0usize;
    while rewind < max_rewind && before[max_rewind - rewind - 1].is_ascii_alphabetic() {
        rewind += 1;
    }
    let rewound = &before[max_rewind - rewind..];
    if !is_safe_scheme(rewound) || !is_valid_hostchar(&data[3..]) {
        return None;
    }
    let mut link_end = 3;
    let size = data.len().saturating_add(usize::from(line_break_follows));
    let domain_len = check_domain(&data[link_end..], size.saturating_sub(link_end), true);
    if domain_len == 0 {
        return None;
    }
    link_end += domain_len;
    while link_end < data.len() && !is_space_byte(data[link_end]) && data[link_end] != b'<' {
        link_end += 1;
    }
    let link_end = autolink_delim(data, link_end, false);
    Some((rewind, link_end))
}

/// Finds the first `@` at or after `from`, or `bytes.len()` when none is.
#[inline]
fn find_at(bytes: &[u8], from: usize) -> usize {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && bytes.len() >= 16 {
        static AT_SET: zmark_simd::ByteSet = {
            let mut table = [false; 256];
            table[b'@' as usize] = true;
            zmark_simd::ByteSet::new(&table)
        };
        return AT_SET.find(bytes, from);
    }
    let len = bytes.len();
    let mut at = from;
    while at + 8 <= len {
        let lanes =
            u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes")) ^ (LO * 0x40);
        let hits = lanes.wrapping_sub(LO) & !lanes & HI;
        if hits != 0 {
            return at + (hits.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    while at < len {
        if bytes[at] == b'@' {
            return at;
        }
        at += 1;
    }
    len
}

#[inline]
fn validate_protocol(protocol: &[u8], before: &[u8]) -> bool {
    before
        .strip_suffix(protocol)
        .is_some_and(|rest| !rest.last().is_some_and(u8::is_ascii_alphanumeric))
}

/// Streams a decoded text run into `sink`, turning GFM email addresses
/// into links in place with zero heap allocation.
pub(crate) fn emit_text_with_emails(text: &str, sink: &mut impl crate::inline::InlineSink) {
    emit_text_with_emails_opt::<false>(text, sink);
}

/// Like [`emit_text_with_emails`], but when `HTML_CLEAN` is `true` the
/// caller has already proven `text` contains no `&`, `<`, `>`, or `"`,
/// so surrounding literal runs write directly via `sink.plain_text`.
pub(crate) fn emit_text_with_emails_opt<const HTML_CLEAN: bool>(
    text: &str,
    sink: &mut impl crate::inline::InlineSink,
) {
    let content = text.as_bytes();
    let total = content.len();
    let mut next_at = find_at(content, 0);
    if next_at == total {
        if HTML_CLEAN {
            sink.plain_text(text);
        } else {
            sink.text(text);
        }
        return;
    }
    let mut emitted = 0usize;
    let mut start = 0usize;
    let mut offset = 0usize;

    while next_at < total {
        let mut max_rewind = next_at - (start + offset);
        'found_at: loop {
            let window = start + offset;
            let at = window + max_rewind;
            let mut rewind = 0usize;
            let mut auto_mailto = true;
            let mut is_xmpp = false;
            while rewind < max_rewind {
                let byte = content[at - rewind - 1];
                if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'-' | b'_') {
                    rewind += 1;
                    continue;
                }
                if byte == b':' {
                    let before = &content[window..at - rewind];
                    if validate_protocol(b"mailto:", before) {
                        auto_mailto = false;
                        rewind += 1;
                        continue;
                    }
                    if validate_protocol(b"xmpp:", before) {
                        auto_mailto = false;
                        is_xmpp = true;
                        rewind += 1;
                        continue;
                    }
                }
                break;
            }

            if rewind == 0 {
                offset += max_rewind + 1;
                break 'found_at;
            }

            let mut link_end = 1usize;
            let mut np = 0usize;
            let mut retry = false;
            while link_end < total - at {
                let byte = content[at + link_end];
                if byte.is_ascii_alphanumeric() {
                    link_end += 1;
                    continue;
                }
                if byte == b'@' {
                    offset += max_rewind + 1;
                    max_rewind = link_end - 1;
                    retry = true;
                    break;
                } else if byte == b'.'
                    && link_end < total - at - 1
                    && content[at + link_end + 1].is_ascii_alphanumeric()
                {
                    np += 1;
                    link_end += 1;
                } else if byte == b'/' && is_xmpp {
                    link_end += 1;
                } else if byte != b'-' && byte != b'_' {
                    break;
                } else {
                    link_end += 1;
                }
            }

            if retry {
                continue 'found_at;
            }

            let last = content[at + link_end - 1];
            if np == 0 || (!last.is_ascii_alphabetic() && last != b'.') {
                offset += max_rewind + link_end;
                break 'found_at;
            }

            let trimmed = autolink_delim(&content[at..], link_end, false);
            let begin = at - rewind;
            let end = at + trimmed;
            if begin > emitted {
                if HTML_CLEAN {
                    sink.plain_text(&text[emitted..begin]);
                } else {
                    sink.text(&text[emitted..begin]);
                }
            }
            sink.email_link(&text[begin..end], auto_mailto);
            emitted = end;
            start = end;
            offset = 0;
            break 'found_at;
        }
        next_at = find_at(content, start + offset);
    }

    if emitted < total {
        if HTML_CLEAN {
            sink.plain_text(&text[emitted..]);
        } else {
            sink.text(&text[emitted..]);
        }
    }
}

// ---------------------------------------------------------------------------
// Native GFM tasklist scanner
// ---------------------------------------------------------------------------

#[inline]
fn is_task_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | 0x0B | 0x0C)
}

/// Whether `line` (the raw line from byte 0) matches cmark-gfm's
/// `scan_tasklist` pattern.
pub(crate) fn scan_tasklist(line: &[u8]) -> bool {
    let mut i = 0;
    while i < line.len() && is_task_space(line[i]) {
        i += 1;
    }
    match line.get(i) {
        Some(b'-') | Some(b'+') | Some(b'*') => scan_box_after(line, i + 1),
        Some(_) => {
            let digits = line[i..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            (i + 1..=i + digits).any(|at| {
                line.get(at)
                    .is_some_and(|&byte| byte != b'\n' && scan_box_after(line, at + 1))
            })
        }
        None => false,
    }
}

fn scan_box_after(line: &[u8], at: usize) -> bool {
    let mut i = at;
    let start = i;
    while i < line.len() && is_task_space(line[i]) {
        i += 1;
    }
    if i == start {
        return false;
    }
    if line.get(i) != Some(&b'[') {
        return false;
    }
    match line.get(i + 1) {
        Some(b' ') | Some(b'x') | Some(b'X') => {}
        _ => return false,
    }
    if line.get(i + 2) != Some(&b']') {
        return false;
    }
    let after = i + 3;
    let mut j = after;
    while j < line.len() && is_task_space(line[j]) {
        j += 1;
    }
    j > after
}

/// Whether the raw line holds `[x]` or `[X]` anywhere (preserving
/// cmark-gfm's whole-line checked-state rule).
#[inline]
pub(crate) fn tasklist_checked(line: &[u8]) -> bool {
    let mut at = crate::scan::find_any(line, 0, *b"[");
    while at + 2 < line.len() {
        if matches!(line[at + 1], b'x' | b'X') && line[at + 2] == b']' {
            return true;
        }
        at = crate::scan::find_any(line, at + 1, *b"[");
    }
    false
}

// ---------------------------------------------------------------------------
// Native GFM tagfilter (first-byte dispatch under RawHtml::Allow)
// ---------------------------------------------------------------------------

#[inline]
fn is_tagfilter_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

#[inline]
fn match_disallowed_tag(rest: &[u8], tag: &[u8]) -> bool {
    let Some((name, after)) = rest.split_at_checked(tag.len()) else {
        return false;
    };
    name.eq_ignore_ascii_case(tag)
        && match after {
            [b'/', b'>', ..] => true,
            [byte, ..] => *byte == b'>' || is_tagfilter_space(*byte),
            [] => false,
        }
}

/// Whether a raw HTML slice starting at `<` is allowed by GFM tagfilter
/// (returns `false` when the `<` must be escaped to `&lt;`).
#[inline]
pub(crate) fn tagfilter_allows(literal: &[u8]) -> bool {
    let Some(rest) = literal.strip_prefix(b"<") else {
        return true;
    };
    let rest = rest.strip_prefix(b"/").unwrap_or(rest);
    let Some(&first) = rest.first() else {
        return true;
    };
    match first | 0x20 {
        b't' => !match_disallowed_tag(rest, b"title") && !match_disallowed_tag(rest, b"textarea"),
        b's' => !match_disallowed_tag(rest, b"style") && !match_disallowed_tag(rest, b"script"),
        b'i' => !match_disallowed_tag(rest, b"iframe"),
        b'x' => !match_disallowed_tag(rest, b"xmp"),
        b'n' => !match_disallowed_tag(rest, b"noembed") && !match_disallowed_tag(rest, b"noframes"),
        b'p' => !match_disallowed_tag(rest, b"plaintext"),
        _ => true,
    }
}

// ---------------------------------------------------------------------------
// Canonical tree-path Extension implementations (for parse_with / render_with)
// ---------------------------------------------------------------------------

struct CanonicalStrikethrough(u8);

impl Extension for CanonicalStrikethrough {
    fn native_gfm_token(&self) -> Option<NativeGfmToken<'_>> {
        Some(NativeGfmToken::mint(self.0, self))
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        Some(&[])
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "strikethrough"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "strikethrough".to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"~"
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        b"~"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let run: Run = ctx.scan_run();
        if (run.can_open || run.can_close) && run.length <= 2 {
            ctx.push_delim(&run, Name::from_static("strikethrough"));
        }
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec!["strikethrough".to_owned()]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        if node.node().kind == "strikethrough" {
            out.push_str("<del>");
        }
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        if node.node().kind == "strikethrough" {
            out.push_str("</del>");
        }
    }
}

struct CanonicalTagfilter(u8);

impl Extension for CanonicalTagfilter {
    fn native_gfm_token(&self) -> Option<NativeGfmToken<'_>> {
        Some(NativeGfmToken::mint(self.0, self))
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        Some(&[])
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "tagfilter"
    }

    fn filters_html(&self) -> bool {
        true
    }

    fn html_filter(&self, literal: &[u8]) -> bool {
        tagfilter_allows(literal)
    }
}

struct CanonicalTasklist(u8);

impl Extension for CanonicalTasklist {
    fn native_gfm_token(&self) -> Option<NativeGfmToken<'_>> {
        Some(NativeGfmToken::mint(self.0, self))
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        Some(b"[")
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "tasklist"
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if !matches!(ctx.container(), StartContainer::Container) {
            return;
        }
        if ctx.indent() != 0 || !ctx.line().starts_with(b"[") {
            return;
        }
        let Some(item) = ctx.container_node() else {
            return;
        };
        let prefix_len = ctx.raw_line().len() - ctx.line().len();
        let content_start = ctx.line_offset();
        let is_fresh_item = {
            let arena = ctx.arena();
            let item_start = arena.span(item).start;
            matches!(arena.kind(item), Node::Item(_))
                && arena.children(item).is_empty()
                && arena.extension_of(item).is_none()
                && content_start
                    .checked_sub(item_start)
                    .is_some_and(|delta| delta <= prefix_len)
        };
        if !is_fresh_item {
            return;
        }
        let line = ctx.raw_line();
        if !scan_tasklist(line) {
            return;
        }
        let checked = tasklist_checked(line);
        let index = ctx.extension();
        let arena = ctx.arena();
        arena.set_extension(item, index);
        arena.set_attr(item, Name::from_static("checked"), AttrValue::Bool(checked));
        ctx.consume(3);
    }

    fn render_override(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) {
        if node.kind != "item" {
            return;
        }
        let checked = matches!(
            node.attrs.iter().find(|(name, _)| name == "checked"),
            Some((_, AttrValue::Bool(true)))
        );
        out.push_str("<li><input type=\"checkbox\"");
        if checked {
            out.push_str(" checked=\"\"");
        }
        out.push_str(" disabled=\"\" /> ");
        while children.render_next(out) {}
        out.push_str("</li>\n");
    }
}

struct CanonicalAutolink(u8);

struct EmailSpan {
    start: usize,
    end: usize,
    url: String,
}

fn scan_emails_tree(content: &[u8]) -> Vec<EmailSpan> {
    let total = content.len();
    let mut spans = Vec::new();
    let mut start = 0usize;
    let mut offset = 0usize;
    while let Some(at_offset) = content[start + offset..]
        .iter()
        .position(|byte| *byte == b'@')
    {
        let mut max_rewind = at_offset;
        'found_at: loop {
            let window = start + offset;
            let at = window + max_rewind;
            let mut rewind = 0usize;
            let mut auto_mailto = true;
            let mut is_xmpp = false;
            while rewind < max_rewind {
                let byte = content[at - rewind - 1];
                if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'-' | b'_') {
                    rewind += 1;
                    continue;
                }
                if byte == b':' {
                    let before = &content[window..at - rewind];
                    if validate_protocol(b"mailto:", before) {
                        auto_mailto = false;
                        rewind += 1;
                        continue;
                    }
                    if validate_protocol(b"xmpp:", before) {
                        auto_mailto = false;
                        is_xmpp = true;
                        rewind += 1;
                        continue;
                    }
                }
                break;
            }
            if rewind == 0 {
                offset += max_rewind + 1;
                break 'found_at;
            }
            let mut link_end = 1usize;
            let mut np = 0usize;
            let mut retry = false;
            while link_end < total - at {
                let byte = content[at + link_end];
                if byte.is_ascii_alphanumeric() {
                    link_end += 1;
                    continue;
                }
                if byte == b'@' {
                    offset += max_rewind + 1;
                    max_rewind = link_end - 1;
                    retry = true;
                    break;
                } else if byte == b'.'
                    && link_end < total - at - 1
                    && content[at + link_end + 1].is_ascii_alphanumeric()
                {
                    np += 1;
                    link_end += 1;
                } else if byte == b'/' && is_xmpp {
                    link_end += 1;
                } else if byte != b'-' && byte != b'_' {
                    break;
                } else {
                    link_end += 1;
                }
            }
            if retry {
                continue 'found_at;
            }
            let last = content[at + link_end - 1];
            if np == 0 || (!last.is_ascii_alphabetic() && last != b'.') {
                offset += max_rewind + link_end;
                break 'found_at;
            }
            let trimmed = autolink_delim(&content[at..], link_end, false);
            let begin = at - rewind;
            let end = at + trimmed;
            let mut url = String::new();
            if auto_mailto {
                url.push_str("mailto:");
            }
            url.push_str(&String::from_utf8_lossy(&content[begin..end]));
            spans.push(EmailSpan {
                start: begin,
                end,
                url,
            });
            start = end;
            offset = 0;
            break 'found_at;
        }
    }
    spans
}

impl CanonicalAutolink {
    fn scan_tree(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>, root: NodeId) {
        let mut pending = vec![(root, false)];
        while let Some((id, inside_link)) = pending.pop() {
            let in_link = inside_link || matches!(ctx.arena.kind(id), Node::Link(_));
            let children = ctx.arena.children(id);
            let has_at = !in_link
                && children.iter().any(|&child| {
                    matches!(ctx.arena.kind(child), Node::Text(text) if find_at(text.as_bytes(), 0) < text.len())
                });
            if !has_at {
                let before = pending.len();
                pending.extend(
                    children
                        .iter()
                        .filter(|&&child| !ctx.arena.children(child).is_empty())
                        .map(|&child| (child, in_link)),
                );
                pending[before..].reverse();
                continue;
            }
            for child in self.split_children(ctx, id, in_link).into_iter().rev() {
                pending.push((child, in_link));
            }
        }
    }

    fn split_children(
        &self,
        ctx: &mut TreeCtx<'_, '_, '_, '_>,
        id: NodeId,
        in_link: bool,
    ) -> Vec<NodeId> {
        let children: Vec<NodeId> = ctx.arena.children(id).to_vec();
        let is_text = |ctx: &TreeCtx<'_, '_, '_, '_>, child: NodeId| {
            matches!(ctx.arena.kind(child), Node::Text(_))
        };
        let mut visit = Vec::new();
        let mut rebuilt = Vec::with_capacity(children.len());
        let mut split_any = false;
        let mut index = 0usize;
        while index < children.len() {
            let child = children[index];
            if in_link || !is_text(ctx, child) {
                visit.push(child);
                rebuilt.push(child);
                index += 1;
                continue;
            }
            let mut end = index;
            while end < children.len() && is_text(ctx, children[end]) {
                end += 1;
            }
            let run = &children[index..end];
            if let Some(nodes) = self.split_run(ctx, run) {
                split_any = true;
                rebuilt.extend(nodes);
            } else {
                rebuilt.extend_from_slice(run);
            }
            index = end;
        }
        if split_any {
            ctx.arena.set_children(id, rebuilt);
        }
        visit
    }

    fn split_run(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>, run: &[NodeId]) -> Option<Vec<NodeId>> {
        let mut joined = String::new();
        let mut starts = Vec::with_capacity(run.len() + 1);
        for &piece in run {
            starts.push(joined.len());
            if let Node::Text(text) = ctx.arena.kind(piece) {
                joined.push_str(text);
            }
        }
        starts.push(joined.len());
        let emails = scan_emails_tree(joined.as_bytes());
        if emails.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(run.len() + 2 * emails.len());
        let mut piece = 0usize;
        let mut email = 0usize;
        while email < emails.len() {
            while starts[piece + 1] <= emails[email].start {
                out.push(run[piece]);
                piece += 1;
            }
            let first = piece;
            let mut last_email = email;
            let mut stop = first;
            loop {
                while stop < run.len() && starts[stop] < emails[last_email].end {
                    stop += 1;
                }
                if last_email + 1 < emails.len() && emails[last_email + 1].start < starts[stop] {
                    last_email += 1;
                } else {
                    break;
                }
            }
            let offset = starts[first];
            if stop - first > 1 {
                let text = joined[offset..starts[stop]].to_owned();
                ctx.arena.set_kind(run[first], Node::Text(Cow::Owned(text)));
                for &other in &run[first..stop] {
                    let span = ctx.arena.span(other);
                    ctx.arena.extend_span(run[first], span);
                }
            }
            out.extend(self.split_text(
                ctx,
                run[first],
                &emails[email..=last_email],
                offset,
                offset == 0,
            ));
            piece = stop;
            email = last_email + 1;
        }
        out.extend_from_slice(&run[piece..]);
        Some(out)
    }

    fn split_text(
        &self,
        ctx: &mut TreeCtx<'_, '_, '_, '_>,
        id: NodeId,
        emails: &[EmailSpan],
        offset: usize,
        keep_empty: bool,
    ) -> Vec<NodeId> {
        let content = match ctx.arena.kind(id) {
            Node::Text(text) => text.to_string(),
            _ => return Vec::new(),
        };
        let span = ctx.arena.span(id);
        let original = ctx
            .source
            .get(span.start..span.end)
            .unwrap_or("")
            .as_bytes();
        let text = content.as_bytes();
        let front = text
            .iter()
            .zip(original)
            .take_while(|(ours, theirs)| ours == theirs)
            .count();
        let back = text
            .iter()
            .rev()
            .zip(original.iter().rev())
            .take_while(|(ours, theirs)| ours == theirs)
            .count();
        let place = |at: usize| {
            if at <= front {
                Some(span.start + at)
            } else if text.len() - at <= back {
                Some(span.end - (text.len() - at))
            } else {
                None
            }
        };
        let piece = |start: usize, end: usize| match (place(start), place(end)) {
            (Some(from), Some(to)) if from <= to => Span::new(from, to),
            _ => span,
        };
        let first_start = emails[0].start - offset;
        let mut pieces = Vec::with_capacity(2 * emails.len() + 1);
        if first_start > 0 || keep_empty {
            let prefix = content[..first_start].to_owned();
            ctx.arena.set_kind(id, Node::Text(Cow::Owned(prefix)));
            ctx.arena.set_span(id, piece(0, first_start));
            pieces.push(id);
        }
        for (index, email) in emails.iter().enumerate() {
            let (start, end) = (email.start - offset, email.end - offset);
            let link = ctx.arena.alloc(
                Node::Link(Box::new(LinkData {
                    url: Cow::Owned(email.url.clone()),
                    title: None,
                    image: false,
                    reference: None,
                })),
                piece(start, end),
            );
            let text_id = ctx.arena.alloc(
                Node::Text(Cow::Owned(content[start..end].to_owned())),
                piece(start, end),
            );
            ctx.arena.push_child(link, text_id);
            pieces.push(link);
            let next_start = emails
                .get(index + 1)
                .map_or(content.len(), |next| next.start - offset);
            if end < next_start {
                let after = ctx.arena.alloc(
                    Node::Text(Cow::Owned(content[end..next_start].to_owned())),
                    piece(end, next_start),
                );
                pieces.push(after);
            }
        }
        pieces
    }
}

impl Extension for CanonicalAutolink {
    fn native_gfm_token(&self) -> Option<NativeGfmToken<'_>> {
        Some(NativeGfmToken::mint(self.0, self))
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocalPass
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        Some(&[])
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn link_from_scan(&self) -> bool {
        true
    }

    fn text_links(&self, text: &str, links: &mut Vec<TextLink>) {
        for email in scan_emails_tree(text.as_bytes()) {
            links.push(TextLink::new(email.start..email.end, email.url));
        }
    }

    fn name(&self) -> &str {
        "autolink"
    }

    fn inline_triggers(&self) -> &[u8] {
        b"w:"
    }

    fn inline_trigger_follow(&self, byte: u8) -> &[u8] {
        match byte {
            b'w' => b"ww.",
            b':' => b"//",
            _ => &[],
        }
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        &[]
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        if ctx.in_bracket() {
            return;
        }
        let data = ctx.rest_of_line();
        let line_break = ctx.line_break_follows();
        let in_ext = ctx.in_extension_bracket();
        match ctx.byte() {
            b'w' => {
                match ctx.preceding() {
                    None | Some(b'*' | b'_' | b'~' | b'(') => {}
                    Some(byte) if is_space_byte(byte) => {}
                    _ => return,
                }
                if !data.starts_with(b"www.") {
                    return;
                }
                let size = data.len().saturating_add(usize::from(line_break));
                let mut link_end = check_domain(data, size, false);
                if link_end == 0 {
                    return;
                }
                while link_end < data.len()
                    && !is_space_byte(data[link_end])
                    && data[link_end] != b'<'
                {
                    link_end += 1;
                }
                link_end = autolink_delim(data, link_end, in_ext);
                let url = format!("http://{}", String::from_utf8_lossy(&data[..link_end]));
                ctx.emit_link(0, link_end, url);
            }
            b':' => {
                if !data.starts_with(b"://") {
                    return;
                }
                let before = ctx.line_prefix();
                let max_rewind = before.len();
                let mut rewind = 0usize;
                while rewind < max_rewind && before[max_rewind - rewind - 1].is_ascii_alphabetic() {
                    rewind += 1;
                }
                let rewound = &before[max_rewind - rewind..];
                if !is_safe_scheme(rewound) || !is_valid_hostchar(&data[3..]) {
                    return;
                }
                let mut link_end = 3;
                let size = data.len().saturating_add(usize::from(line_break));
                let domain_len =
                    check_domain(&data[link_end..], size.saturating_sub(link_end), true);
                if domain_len == 0 {
                    return;
                }
                link_end += domain_len;
                while link_end < data.len()
                    && !is_space_byte(data[link_end])
                    && data[link_end] != b'<'
                {
                    link_end += 1;
                }
                link_end = autolink_delim(data, link_end, in_ext);
                let mut url = String::with_capacity(rewind + link_end);
                url.push_str(std::str::from_utf8(rewound).expect("ASCII letters are UTF-8"));
                url.push_str(&String::from_utf8_lossy(&data[..link_end]));
                ctx.emit_link(rewind, link_end, url);
            }
            _ => {}
        }
    }

    fn text_marks(&self) -> &[u8] {
        b"@"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        match ctx.marked_leaves() {
            Some(leaves) => {
                for &leaf in leaves {
                    self.scan_tree(ctx, leaf);
                }
            }
            None => self.scan_tree(ctx, ctx.root),
        }
    }
}

struct CanonicalTables(u8);

#[derive(Debug, Default)]
struct TreeTableState {
    columns: usize,
    aligns: Vec<u8>,
    padded: usize,
    bytes: usize,
    scanned: Option<(usize, usize)>,
    cells: Vec<ScannedCell>,
}

fn align_str(code: u8) -> Option<&'static str> {
    match code {
        1 => Some("left"),
        2 => Some("center"),
        3 => Some("right"),
        _ => None,
    }
}

fn line_text(line: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(line) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => String::from_utf8_lossy(line),
    }
}

fn holds_replacement(line: &[u8]) -> bool {
    line.contains(&0xEF) && line.windows(3).any(|bytes| bytes == "\u{FFFD}".as_bytes())
}

fn cell_text_and_offsets<'r>(
    cell: ScannedCell,
    row: &'r str,
) -> (Cow<'r, str>, Option<Vec<usize>>) {
    let raw = &row[cell.start..cell.end];
    if !cell.escaped {
        return (Cow::Borrowed(raw), None);
    }
    let raw_bytes = raw.as_bytes();
    let mut bytes = Vec::with_capacity(raw_bytes.len());
    let mut offsets = Vec::with_capacity(raw_bytes.len());
    let mut i = 0;
    while i < raw_bytes.len() {
        if raw_bytes[i] == b'\\' && raw_bytes.get(i + 1) == Some(&b'|') {
            i += 1;
        }
        bytes.push(raw_bytes[i]);
        offsets.push(cell.start + i);
        i += 1;
    }
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned());
    (Cow::Owned(text), Some(offsets))
}

fn is_head(node: &ExtNode) -> bool {
    node.attrs
        .iter()
        .any(|(name, value)| name == "head" && matches!(value, AttrValue::Str(s) if s == "true"))
}

fn is_head_row(node: &StreamNode<'_>, row: NodeId) -> bool {
    match node.arena().kind(row) {
        Node::Extension(ext) => ext.kind == "table_row" && is_head(ext),
        _ => false,
    }
}

fn cell_tag(node: &ExtNode) -> &'static str {
    if is_head(node) { "th" } else { "td" }
}

impl Extension for CanonicalTables {
    fn native_gfm_token(&self) -> Option<NativeGfmToken<'_>> {
        Some(NativeGfmToken::mint(self.0, self))
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        Some(b"|:-\x0b\x0c")
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "tables"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![
            KindDecl {
                kind: "table".to_owned(),
                container: true,
                inline_text: false,
                attrs: vec!["aligns".to_owned()],
            },
            KindDecl {
                kind: "table_row".to_owned(),
                container: true,
                inline_text: false,
                attrs: vec!["head".to_owned()],
            },
            KindDecl {
                kind: "table_cell".to_owned(),
                container: true,
                inline_text: true,
                attrs: vec!["head".to_owned(), "align".to_owned()],
            },
        ]
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.indented() {
            return;
        }
        match ctx.container() {
            StartContainer::Paragraph => self.try_header(ctx),
            StartContainer::Extension(index) if index == ctx.extension() => self.try_row(ctx),
            _ => {}
        }
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        let line = ctx.line();
        let key = (line.as_ptr() as usize, line.len());
        let Some(state) = ctx.state::<TreeTableState>() else {
            return ContinueOutcome::Close;
        };
        if state.padded > padding_limit(state.bytes) {
            return ContinueOutcome::Close;
        }
        if scan_row_into(line, &mut state.cells).is_some() {
            state.scanned = Some(key);
            ContinueOutcome::Continue
        } else {
            state.scanned = None;
            ContinueOutcome::Close
        }
    }

    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        let Some(state) = state.downcast_ref::<TreeTableState>() else {
            return;
        };
        if state.columns == 0 {
            return;
        }
        let joined: Vec<&str> = (0..state.columns)
            .map(|i| {
                state
                    .aligns
                    .get(i)
                    .copied()
                    .and_then(align_str)
                    .unwrap_or("")
            })
            .collect();
        if let Node::Extension(ext) = ctx.arena.kind_mut(ctx.node) {
            ext.attrs.push((
                Name::from_static("aligns"),
                AttrValue::Str(joined.join(",")),
            ));
        }
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec![
            "table".to_owned(),
            "table_row".to_owned(),
            "table_cell".to_owned(),
        ]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        match node.node().kind.as_str() {
            "table" => out.push_str("<table>\n"),
            "table_row" => {
                if is_head(node.node()) {
                    out.push_str("<thead>\n");
                } else if node.previous().is_none_or(|row| is_head_row(&node, row)) {
                    out.push_str("\n<tbody>\n");
                } else {
                    out.push('\n');
                }
                out.push_str("<tr>\n");
            }
            "table_cell" => {
                if node.previous().is_some() {
                    out.push('\n');
                }
                out.push('<');
                out.push_str(cell_tag(node.node()));
                if let Some((_, AttrValue::Str(align))) =
                    node.node().attrs.iter().find(|(name, _)| name == "align")
                {
                    out.push_str(" align=\"");
                    out.push_str(align);
                    out.push('"');
                }
                out.push('>');
            }
            _ => {}
        }
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        match node.node().kind.as_str() {
            "table" => {
                if node
                    .last_child()
                    .is_some_and(|row| !is_head_row(&node, row))
                {
                    out.push_str("\n</tbody>\n");
                } else {
                    out.push('\n');
                }
                out.push_str("</table>\n");
            }
            "table_row" => {
                out.push_str("\n</tr>");
                if is_head(node.node()) {
                    out.push_str("\n</thead>");
                }
            }
            "table_cell" => {
                out.push_str("</");
                out.push_str(cell_tag(node.node()));
                out.push('>');
            }
            _ => {}
        }
    }
}

impl CanonicalTables {
    fn try_header(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let line = ctx.line();
        if !scan_delimiter_row(line) {
            return;
        }
        let mut delim_cells = Vec::new();
        if scan_row_into(line, &mut delim_cells).is_none() {
            return;
        }
        let Some(text) = ctx.paragraph_text() else {
            return;
        };
        let text = text.to_owned();
        let mut header_cells = Vec::new();
        let Some(pre_len) = scan_row_into(text.as_bytes(), &mut header_cells) else {
            ctx.visit_paragraph();
            return;
        };
        if header_cells.len() != delim_cells.len() {
            ctx.visit_paragraph();
            return;
        }
        let aligns: Vec<u8> = delim_cells
            .iter()
            .map(|c| align_code(&line[c.start..c.end]) as u8)
            .collect();
        let header_end = text.len();
        let row_span = ctx
            .paragraph_span(pre_len, header_end)
            .unwrap_or_else(|| Span::empty(0));
        let cell_spans: Vec<Span> = header_cells
            .iter()
            .map(|cell| {
                ctx.paragraph_span(cell.start, cell.end.min(header_end))
                    .unwrap_or(row_span)
            })
            .collect();
        let header_offsets: Vec<Vec<usize>> = header_cells
            .iter()
            .map(|&cell| {
                let raw_offsets = cell_text_and_offsets(cell, &text)
                    .1
                    .unwrap_or_else(|| (cell.start..cell.end).collect());
                raw_offsets
                    .into_iter()
                    .filter_map(|at| ctx.paragraph_span(at, at + 1).map(|span| span.start))
                    .collect()
            })
            .collect();
        let table = ctx.convert_paragraph(
            Name::from_static("table"),
            pre_len,
            Box::new(TreeTableState {
                columns: delim_cells.len(),
                aligns: aligns.clone(),
                padded: 0,
                bytes: text[pre_len..]
                    .trim_end_matches(['\n', '\r'])
                    .len()
                    .saturating_add(line.len())
                    .saturating_add(2),
                scanned: None,
                cells: Vec::new(),
            }),
        );
        let mut cell_ids = Vec::with_capacity(header_cells.len());
        let arena = ctx.arena();
        let row = arena.alloc_extension(
            Name::from_static("table_row"),
            vec![(Name::from_static("head"), AttrValue::Str("true".to_owned()))],
            row_span,
        );
        arena.push_child(table, row);
        for (index, &cell) in header_cells.iter().enumerate() {
            let span = cell_spans[index];
            let mut attrs = vec![(Name::from_static("head"), AttrValue::Str("true".to_owned()))];
            if let Some(align) = aligns.get(index).copied().and_then(align_str) {
                attrs.push((Name::from_static("align"), AttrValue::Str(align.to_owned())));
            }
            let cell_id = arena.alloc_extension(Name::from_static("table_cell"), attrs, span);
            arena.push_child(row, cell_id);
            let content = cell_text_and_offsets(cell, &text).0.into_owned();
            let text_id = arena.alloc(Node::Text(Cow::Owned(content)), span);
            arena.push_child(cell_id, text_id);
            cell_ids.push(cell_id);
        }
        for ((cell_id, offsets), &cell) in
            cell_ids.into_iter().zip(header_offsets).zip(&header_cells)
        {
            if offsets.len() == cell_text_and_offsets(cell, &text).0.len() {
                ctx.set_text_offsets(cell_id, offsets);
            }
        }
    }

    fn try_row(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let line = ctx.line();
        let key = (line.as_ptr() as usize, line.len());
        let line_len = line.len();
        let Some(table) = ctx.open_node() else {
            return;
        };
        let Some(state) = ctx.state::<TreeTableState>() else {
            return;
        };
        if state.scanned.take() != Some(key) && scan_row_into(line, &mut state.cells).is_none() {
            return;
        }
        let mut cells = std::mem::take(&mut state.cells);
        let aligns = std::mem::take(&mut state.aligns);
        let columns = aligns.len();
        state.padded = state
            .padded
            .saturating_add(columns.saturating_sub(cells.len()));
        state.bytes = state.bytes.saturating_add(line_len).saturating_add(1);
        let source_line = ctx.source_line();
        let copied;
        let row_text: &str = match source_line {
            Some(line) => line,
            None => {
                copied = line_text(ctx.line()).into_owned();
                &copied
            }
        };
        let start = ctx.line_offset();
        let source =
            (source_line.is_none() && holds_replacement(line)).then(|| ctx.line_source_offsets());
        let map = |at: usize| source.as_ref().map_or(start + at, |source| source[at]);
        let row_span = Span::new(map(0), map(line_len));
        let verbatim = row_span.len() == line_len;
        let arena = ctx.arena();
        let row = arena.alloc_extension(Name::from_static("table_row"), Vec::new(), row_span);
        arena.push_child(table, row);
        arena.reserve_children(row, columns);
        let mut cell_offsets = Vec::new();
        let mut row_cells = cells.drain(..);
        for index in 0..columns {
            let cell = row_cells.next();
            let span = match cell {
                Some(cell) => Span::new(map(cell.start), map(cell.end)),
                None => Span::empty(row_span.end),
            };
            let mut attrs = Vec::new();
            if let Some(align) = aligns.get(index).copied().and_then(align_str) {
                attrs.push((Name::from_static("align"), AttrValue::Str(align.to_owned())));
            }
            let cell_id = arena.alloc_extension(Name::from_static("table_cell"), attrs, span);
            arena.push_child(row, cell_id);
            let (content, offsets): (Cow<'_, str>, _) = match cell {
                Some(cell) => match (cell_text_and_offsets(cell, row_text), source_line) {
                    ((Cow::Borrowed(_), None), Some(source)) => {
                        (Cow::Borrowed(&source[cell.start..cell.end]), None)
                    }
                    ((text, None), None) if verbatim => (Cow::Owned(text.into_owned()), None),
                    ((text, escapes), _) => {
                        let offsets = escapes.unwrap_or_else(|| (cell.start..cell.end).collect());
                        (Cow::Owned(text.into_owned()), Some(offsets))
                    }
                },
                None => (Cow::Borrowed(""), None),
            };
            let text_id = arena.alloc(Node::Text(content), span);
            arena.push_child(cell_id, text_id);
            if let Some(mut offsets) = offsets {
                for at in &mut offsets {
                    *at = map(*at);
                }
                cell_offsets.push((cell_id, offsets));
            }
        }
        for (cell_id, offsets) in cell_offsets {
            ctx.set_text_offsets(cell_id, offsets);
        }
        drop(row_cells);
        if let Some(state) = ctx.state::<TreeTableState>() {
            state.aligns = aligns;
            state.cells = cells;
        }
        ctx.absorb_line();
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl TableStore {
    /// Total heap backing capacity retained by this native GFM table store, in
    /// bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        self.tables
            .capacity()
            .saturating_mul(core::mem::size_of::<NativeTable>())
            .saturating_add(
                self.align_words
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u64>()),
            )
            .saturating_add(
                self.rows
                    .capacity()
                    .saturating_mul(core::mem::size_of::<NativeTableRow>()),
            )
            .saturating_add(
                self.cells
                    .capacity()
                    .saturating_mul(core::mem::size_of::<NativeTableCell>()),
            )
            .saturating_add(self.buf.capacity())
            .saturating_add(
                self.table_of
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u32>()),
            )
            .saturating_add(self.task_items.capacity())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn naive_bigram(bytes: &[u8], from: usize) -> usize {
        for i in from..bytes.len().saturating_sub(1) {
            if (bytes[i] == b'w' && bytes[i + 1] == b'w')
                || (bytes[i] == b':' && bytes[i + 1] == b'/')
            {
                return i;
            }
        }
        bytes.len()
    }

    #[test]
    fn autolink_bigram_agrees_with_naive_including_borrow_neighbors() {
        // Includes `'w' ^ 'v' == 1` (`wvw`) and `':' ^ ';'` (`:;`) which
        // would trip a borrow-leaky SWAR equality test.
        for sample in [
            b"".as_slice(),
            b"w",
            b"ww",
            b":/",
            b"wvw",
            b"wvwvwvwvwvwvwvwvw",
            b"wvwvwvwvwvwvwvwvwvw",
            b":;:;:;:;:;:;:;:;:/",
            b"hello world with single w and : colons",
            b"0123456ww890123456",
            b"01234567ww90123456",
            b"0123456:/890123456",
            b"01234567:/90123456",
        ] {
            for from in 0..=sample.len() {
                assert_eq!(
                    find_gfm_autolink_bigram(sample, from),
                    naive_bigram(sample, from),
                    "{sample:?} from {from}"
                );
            }
        }
    }

    #[test]
    fn swar_table_cell_handles_backslash_chains_across_chunk_boundaries() {
        let mut cells = Vec::new();
        for pad in 0..72 {
            let prefix = "a".repeat(pad);
            for suffix in [
                "|b",
                "\\|b",
                "\\\\|b",
                "\\\\\\|b",
                "\\||b",
                "\\\\||b",
                "x\ny|z",
                " | b | c |",
                "\n",
                "|b\n",
                "|b|\n",
            ] {
                let row = format!("{prefix}{suffix}");
                let bytes = row.as_bytes();
                let got_off = scan_row_into(bytes, &mut cells);
                // Byte-by-byte oracle matching `tables.rs::scan_row`.
                let mut exp_cells = Vec::new();
                let mut offset = scan_cell_end(bytes, 0);
                let mut exp_off = 0usize;
                let mut expect_more = true;
                while offset < bytes.len() && expect_more {
                    let mut end = offset;
                    let mut exp_esc = false;
                    while end < bytes.len() {
                        if bytes[end] == b'|' || bytes[end] == b'\n' {
                            break;
                        }
                        if bytes[end] == b'\\' && bytes.get(end + 1) == Some(&b'|') {
                            exp_esc = true;
                            end += 2;
                        } else {
                            end += 1;
                        }
                    }
                    let cell_matched = end - offset;
                    let pipe_matched = scan_cell_end(bytes, end);
                    if cell_matched > 0 || pipe_matched > 0 {
                        push_trimmed_cell(bytes, offset, end, exp_esc, &mut exp_cells);
                    }
                    offset += cell_matched + pipe_matched;
                    if pipe_matched > 0 {
                        expect_more = true;
                    } else if bytes.get(offset) == Some(&b'\n') {
                        offset += 1;
                        if offset != bytes.len() {
                            exp_off = offset;
                            exp_cells.clear();
                            offset += scan_cell_end(bytes, offset);
                        } else {
                            expect_more = false;
                        }
                    } else {
                        expect_more = false;
                    }
                }
                let expected = if offset == bytes.len() && !exp_cells.is_empty() {
                    Some(exp_off)
                } else {
                    exp_cells.clear();
                    None
                };
                assert_eq!(got_off, expected, "offset mismatch for {row:?}");
                assert_eq!(cells.len(), exp_cells.len(), "cell count for {row:?}");
                for (got, exp) in cells.iter().zip(&exp_cells) {
                    assert_eq!(
                        (got.start, got.end, got.escaped),
                        (exp.start, exp.end, exp.escaped),
                        "cell mismatch for {row:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn checked_u32_range_rejects_nul_expansion_overflow() {
        assert_eq!(checked_u32_range(0, 0), Some((0, 0)));
        assert_eq!(checked_u32_range(0, u32::MAX as usize), Some((0, u32::MAX)));
        // Reproduces 1,366 rows x 1 MiB of NULs expanding past u32::MAX
        // without allocating gigabytes.
        #[cfg(target_pointer_width = "64")]
        assert_eq!(checked_u32_range(4_293_918_720, 4_297_064_448), None);
        assert_eq!(checked_u32_range(10, 9), None);

        let mut store = TableStore {
            overflow: true,
            ..TableStore::default()
        };
        store.push_cell(
            "abc",
            None,
            ScannedCell {
                start: 0,
                end: 3,
                escaped: false,
            },
        );
        assert!(store.cells.is_empty());
        assert!(store.buf.is_empty());
        store.clear();
        assert!(!store.overflow);
    }

    #[test]
    fn autolink_delim_and_domain_handle_short_and_boundary_inputs() {
        assert_eq!(autolink_delim(b";", 1, false), 0);
        assert_eq!(autolink_delim(b"&a;", 3, false), 0);
        assert_eq!(autolink_delim(b"x;", 2, false), 1);
        assert_eq!(check_domain(b"\\", 1, true), 1);
        assert_eq!(check_domain(b"a\\", 2, true), 1);
        assert_eq!(match_www(None, b"www.example.com", true), Some(15));
        assert_eq!(match_url(b"https", b"://example.com", true), Some((5, 14)));
    }
}
