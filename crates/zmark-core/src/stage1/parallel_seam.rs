//! Thread-independent Stage-1 block-tape seams for external parallel
//! drivers (such as `zmark-parallel`, decision 0101).
//!
//! Contains ZERO threading primitives, ZERO `std::sync`, and ZERO `unsafe`,
//! and is compiled only under `#[cfg(all(feature = "stage1", not(target_family = "wasm")))]`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use crate::extension::Options;
use crate::inline::{InlineSession, REFERENCE_EXPANSION_FLOOR};

pub use super::blocks::{BoundaryOutcome, BoundaryResult};
use super::blocks::{
    ChunkExitState, RootSyncPoint, finish_chunk_open_frames, parse_chunk_into,
    reconcile_chunk_boundary,
};
use super::emit::emit_tape_slice;
use super::linkdefs::{
    PackedRawDef, RAW_DEF_DEST_IN_BUF, RAW_DEF_HAS_TITLE, RAW_DEF_TITLE_IN_BUF, push_checked_u32,
};
use super::tape::{
    LIST_TIGHT, OP_FRAGMENTED, OpTag, TapeScratch, TileSize, recycle_string, take_recycled_string,
};
pub use crate::inline::ReferenceBudget;
pub use crate::prepared::GfmMask;

/// Canonical Stage-1 mode eligible for parallel execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage1Mode {
    /// Plain CommonMark (0 extensions, no highlighter).
    Plain,
    /// Canonical native GFM subset (`1..=5` distinct GFM extensions, no highlighter).
    Gfm(GfmMask),
}

impl Stage1Mode {
    /// Returns the runtime [`GfmMask`] corresponding to this mode (`NONE` for `Plain`).
    #[inline]
    #[must_use]
    pub const fn gfm_mask(self) -> GfmMask {
        match self {
            Self::Plain => GfmMask::NONE,
            Self::Gfm(mask) => mask,
        }
    }
}

/// Checks whether `options` is eligible for parallel Stage-1 execution.
///
/// Strictly excludes ALL registered [`CodeHighlighter`](crate::extension::CodeHighlighter)s,
/// `reference_code_span_memo`, and any non-canonical / arbitrary extensions
/// without invoking any user callback (`instance()`, etc.).
#[must_use]
pub fn stage1_mode(options: &Options) -> Option<Stage1Mode> {
    if options.code_highlighter().is_some() || options.uses_reference_code_span_memo() {
        return None;
    }
    let mask = options.prepared().gfm_mask?;
    if mask.is_empty() {
        return Some(Stage1Mode::Plain);
    }
    #[cfg(feature = "native-gfm")]
    {
        Some(Stage1Mode::Gfm(mask))
    }
    #[cfg(not(feature = "native-gfm"))]
    {
        None
    }
}

/// Computes the exact document reference-expansion budget for a document of
/// `src_len` bytes (matching `InlineSession::begin_parse`).
#[must_use]
pub const fn reference_budget_for(src_len: usize) -> usize {
    if src_len > REFERENCE_EXPANSION_FLOOR {
        src_len
    } else {
        REFERENCE_EXPANSION_FLOOR
    }
}

/// Outcome of emitting one depth-0 slice of a finalized tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmitOutcome {
    /// Exact reference-expansion bytes spent by this slice.
    pub spent: usize,
    /// `true` if any reference inside this slice was denied by the budget.
    pub capped: bool,
}

/// One balanced depth-0 (or depth-1 root-list) shard of a finalized chunk's
/// block tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapeShard {
    /// Start index into `chunk.tape`.
    pub op_start: usize,
    /// Exclusive end index into `chunk.tape`.
    pub op_end: usize,
    /// Estimated HTML output bytes for proportional worker output reservation.
    pub reserve_bytes: usize,
    /// Tightness seed for interior-starting depth-1 shards of a single
    /// root-level list (`None` for depth-0 shards and shard `0`; `Some(tight)`
    /// for shards `1..S`, including the final shard ending with `CloseList`).
    pub initial_tight: Option<bool>,
}

/// Worker-local mutable scratch for Stage-3 tape emission (`info_buf`,
/// `tight_overflow`, `InlineSession`, and `join`), completely decoupled
/// from shared immutable [`ParsedChunk`] tapes.
#[derive(Default)]
pub struct EmitScratch {
    pub(crate) info_buf: String,
    pub(crate) tight_overflow: Vec<bool>,
    pub(crate) inline: InlineSession,
    pub(crate) join: String,
}

impl EmitScratch {
    /// Creates an empty reusable emitter scratch.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// Decoded link definition stored by index against `src` or
/// `TapeLinkDefs::owned_pool` (`'static + Send + Sync`, 20 bytes).
#[derive(Clone, Copy, Debug)]
struct IndexedLinkDef {
    dest_start: u32,
    dest_end: u32,
    title_start: u32,
    title_end: u32,
    /// bit 0: destination in `owned_pool` (else `src`);
    /// bit 1: title present;
    /// bit 2: title in `owned_pool` (else `src`).
    flags: u8,
}

const DEF_DEST_OWNED: u8 = 1 << 0;
const DEF_HAS_TITLE: u8 = 1 << 1;
const DEF_TITLE_OWNED: u8 = 1 << 2;

/// `'static + Send + Sync` finalized global link reference definition table
/// built once in strict document order after speculative prefix trimming.
#[derive(Default)]
pub struct TapeLinkDefs {
    map: HashMap<String, IndexedLinkDef>,
    owned_pool: String,
    recycled_keys: Vec<String>,
}

impl TapeLinkDefs {
    /// Creates an empty reusable link-definition table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all entries while retaining backing capacities and recycling
    /// key `String` allocations into `recycled_keys` (bounded).
    pub fn clear(&mut self) {
        if !self.map.is_empty() {
            let pool = &mut self.recycled_keys;
            for (key, _) in self.map.drain() {
                recycle_string(pool, key);
            }
        }
        self.owned_pool.clear();
    }

    /// Whether the table holds zero link definitions.
    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Whether `key` is already registered in this table.
    #[inline]
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    /// Inserts one serial first-wins definition directly into `self`,
    /// borrowing clean `src` spans as `(u32, u32)` or storing decoded
    /// payloads in `self.owned_pool` and recycling key `String`s from
    /// `self.recycled_keys` (0 warm allocs). Returns `false` on `u32`
    /// offset overflow.
    #[inline]
    pub(crate) fn insert_serial_first_wins(
        &mut self,
        key_str: &str,
        dest_cow: Cow<'_, str>,
        title_cow: Option<Cow<'_, str>>,
        src: &str,
        reserve_hint: usize,
    ) -> bool {
        if self.map.is_empty() && self.map.capacity() < reserve_hint {
            self.map.reserve(reserve_hint);
        }
        let src_base = src.as_ptr() as usize;
        let src_end = src_base + src.len();
        let mut flags = 0u8;

        let (dest_start, dest_end) = match dest_cow {
            Cow::Borrowed(s) => {
                let p = s.as_ptr() as usize;
                let end = p + s.len();
                if p >= src_base && end <= src_end {
                    let (Ok(rs), Ok(re)) =
                        (u32::try_from(p - src_base), u32::try_from(end - src_base))
                    else {
                        return false;
                    };
                    (rs, re)
                } else {
                    flags |= DEF_DEST_OWNED;
                    let Some(range) = push_checked_u32(&mut self.owned_pool, s) else {
                        return false;
                    };
                    range
                }
            }
            Cow::Owned(s) => {
                flags |= DEF_DEST_OWNED;
                let Some(range) = push_checked_u32(&mut self.owned_pool, &s) else {
                    return false;
                };
                range
            }
        };

        let (title_start, title_end) = match title_cow {
            Some(tc) => {
                flags |= DEF_HAS_TITLE;
                match tc {
                    Cow::Borrowed(s) => {
                        let p = s.as_ptr() as usize;
                        let end = p + s.len();
                        if p >= src_base && end <= src_end {
                            let (Ok(rs), Ok(re)) =
                                (u32::try_from(p - src_base), u32::try_from(end - src_base))
                            else {
                                return false;
                            };
                            (rs, re)
                        } else {
                            flags |= DEF_TITLE_OWNED;
                            let Some(range) = push_checked_u32(&mut self.owned_pool, s) else {
                                return false;
                            };
                            range
                        }
                    }
                    Cow::Owned(s) => {
                        flags |= DEF_TITLE_OWNED;
                        let Some(range) = push_checked_u32(&mut self.owned_pool, &s) else {
                            return false;
                        };
                        range
                    }
                }
            }
            None => (u32::MAX, 0),
        };

        let mut key = take_recycled_string(&mut self.recycled_keys);
        key.push_str(key_str);
        self.map.insert(
            key,
            IndexedLinkDef {
                dest_start,
                dest_end,
                title_start,
                title_end,
                flags,
            },
        );
        true
    }

    /// Returns the reference-expansion byte cost (`dest.len() + title.len()`)
    /// for `key` without cloning any owned destination/title payload.
    #[inline]
    pub(crate) fn get_cost(&self, key: &str) -> Option<usize> {
        let def = self.map.get(key)?;
        let dest_len = (def.dest_end - def.dest_start) as usize;
        let title_len = if (def.flags & DEF_HAS_TITLE) != 0 {
            (def.title_end - def.title_start) as usize
        } else {
            0
        };
        Some(dest_len + title_len)
    }

    /// Resolves `key` to `(destination, title)`, borrowing zero-copy from
    /// `src` for unmodified definitions and cloning only rare decoded
    /// definitions stored in `owned_pool`.
    #[inline]
    pub(crate) fn get_cow<'a>(
        &self,
        key: &str,
        src: &'a str,
    ) -> Option<(Cow<'a, str>, Option<Cow<'a, str>>)> {
        let def = self.map.get(key)?;
        let dest = if (def.flags & DEF_DEST_OWNED) != 0 {
            Cow::Owned(self.owned_pool[def.dest_start as usize..def.dest_end as usize].to_owned())
        } else {
            Cow::Borrowed(&src[def.dest_start as usize..def.dest_end as usize])
        };
        let title = if (def.flags & DEF_HAS_TITLE) != 0 {
            Some(if (def.flags & DEF_TITLE_OWNED) != 0 {
                Cow::Owned(
                    self.owned_pool[def.title_start as usize..def.title_end as usize].to_owned(),
                )
            } else {
                Cow::Borrowed(&src[def.title_start as usize..def.title_end as usize])
            })
        } else {
            None
        };
        Some((dest, title))
    }

    /// Inserts one surviving [`PackedRawDef`] with CommonMark §4.7 first-wins
    /// semantics, checking `!map.contains_key(key_str)` BEFORE recycling or
    /// allocating a key `String`. Returns `false` if `owned_pool` would
    /// overflow `u32::MAX`.
    fn insert_first_wins(&mut self, raw: &PackedRawDef, src: &str, chunk_buf: &str) -> bool {
        let key_str = raw.key_str(src, chunk_buf);
        if self.map.contains_key(key_str) {
            return true;
        }
        let mut flags = 0u8;
        let (dest_start, dest_end) = if (raw.flags & RAW_DEF_DEST_IN_BUF) != 0 {
            flags |= DEF_DEST_OWNED;
            let text = &chunk_buf[raw.dest_start as usize..raw.dest_end as usize];
            let Some(range) = push_checked_u32(&mut self.owned_pool, text) else {
                return false;
            };
            range
        } else {
            (raw.dest_start, raw.dest_end)
        };
        let (title_start, title_end) = if (raw.flags & RAW_DEF_HAS_TITLE) != 0 {
            flags |= DEF_HAS_TITLE;
            if (raw.flags & RAW_DEF_TITLE_IN_BUF) != 0 {
                flags |= DEF_TITLE_OWNED;
                let text = &chunk_buf[raw.title_start as usize..raw.title_end as usize];
                let Some(range) = push_checked_u32(&mut self.owned_pool, text) else {
                    return false;
                };
                range
            } else {
                (raw.title_start, raw.title_end)
            }
        } else {
            (u32::MAX, 0)
        };
        let mut key = take_recycled_string(&mut self.recycled_keys);
        key.push_str(key_str);
        self.map.insert(
            key,
            IndexedLinkDef {
                dest_start,
                dest_end,
                title_start,
                title_end,
                flags,
            },
        );
        true
    }
}

/// Reusable, opaque Stage-1/2 chunk container (`'static + Send + Sync`)
/// holding the POD block tape, live pre-EOF exit state, strict-root
/// sync points, and duplicate-preserving POD link-definition occurrence log
/// with its chunk-local text buffer.
#[derive(Default)]
pub struct ParsedChunk {
    scratch: TapeScratch,
    exit: ChunkExitState,
    range: Range<usize>,
    sync_points: Vec<RootSyncPoint>,
    local_defs: Vec<PackedRawDef>,
    def_text_buf: String,
    valid_op_start: usize,
    valid_def_start: usize,
}

impl ParsedChunk {
    /// Creates an empty reusable chunk container.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all state while retaining backing vector/string capacities.
    pub fn clear(&mut self) {
        self.scratch.clear();
        self.exit = ChunkExitState::default();
        self.range = 0..0;
        self.sync_points.clear();
        self.local_defs.clear();
        self.def_text_buf.clear();
        self.valid_op_start = 0;
        self.valid_def_start = 0;
    }

    /// Byte range of `src` originally assigned to this chunk.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// Surviving op range `valid_op_start..tape.len()` after boundary
    /// reconciliation.
    #[must_use]
    pub fn valid_op_range(&self) -> Range<usize> {
        self.valid_op_start..self.scratch.tape.len()
    }

    /// Marks this chunk completely superseded (swallowed by repair from an
    /// earlier chunk).
    pub fn mark_swallowed(&mut self) {
        self.valid_op_start = self.scratch.tape.len();
        self.valid_def_start = self.local_defs.len();
    }

    /// Parses `src[range]` into `self` with a strictly bounded tile cursor.
    ///
    /// Returns `false` only on 32-bit tape/buffer overflow.
    #[allow(clippy::too_many_arguments)]
    pub fn parse(
        &mut self,
        src: &str,
        range: Range<usize>,
        strip_bom: bool,
        speculative: bool,
        max_nesting: Option<usize>,
        gfm_mask: GfmMask,
        tile_size: TileSize,
    ) -> bool {
        self.range = range.clone();
        self.valid_op_start = 0;
        self.valid_def_start = 0;
        let Some(exit) = parse_chunk_into(
            src,
            range,
            strip_bom,
            speculative,
            max_nesting,
            gfm_mask,
            tile_size,
            &mut self.scratch,
            &mut self.local_defs,
            &mut self.def_text_buf,
            &mut self.sync_points,
        ) else {
            return false;
        };
        self.exit = exit;
        true
    }

    /// Seals any remaining open frames at EOF (returns `false` on overflow).
    pub fn finish(
        &mut self,
        src: &str,
        max_nesting: Option<usize>,
        gfm_mask: GfmMask,
        tile_size: TileSize,
    ) -> bool {
        finish_chunk_open_frames(
            src,
            max_nesting,
            gfm_mask,
            tile_size,
            &mut self.scratch,
            &mut self.local_defs,
            &mut self.def_text_buf,
            &mut self.exit,
        )
    }

    /// Partitions `self`'s surviving `valid_op_start..tape.len()` into up to
    /// `target_shards` balanced depth-0 [`TapeShard`]s.
    #[must_use]
    pub fn partition_root_ops(&self, target_shards: usize) -> Vec<TapeShard> {
        let start = self.valid_op_start;
        let end = self.scratch.tape.len();
        if start >= end {
            return Vec::new();
        }
        let target_shards = target_shards.max(1);
        let ops = &self.scratch.tape;

        // First pass: collect `(op_end_after_root_block, block_weight)` for each
        // completed top-level block at depth == 0.
        let mut root_ends: Vec<(usize, usize)> = Vec::new();
        let mut depth: usize = 0;
        let mut block_weight: usize = 0;
        let mut total_weight: usize = 0;

        for (idx, &op) in ops[start..end].iter().enumerate() {
            let abs_idx = start + idx;
            let w = self.op_weight(op);
            block_weight = block_weight.saturating_add(w);
            total_weight = total_weight.saturating_add(w);
            match op.tag {
                OpTag::OpenQuote | OpTag::OpenList | OpTag::OpenItem => {
                    depth += 1;
                }
                OpTag::CloseQuote | OpTag::CloseList | OpTag::CloseItem => {
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            }
            if depth == 0 {
                root_ends.push((abs_idx + 1, block_weight));
                block_weight = 0;
            }
        }
        if root_ends.is_empty() || target_shards == 1 {
            return vec![TapeShard {
                op_start: start,
                op_end: end,
                reserve_bytes: estimate_reserve(total_weight),
                initial_tight: None,
            }];
        }

        if root_ends.len() == 1 {
            if root_ends[0].0 == end
                && ops[start].tag == OpTag::OpenList
                && ops[end - 1].tag == OpTag::CloseList
            {
                if let Some(list_shards) = self.partition_root_list_ops(start, end, target_shards) {
                    return list_shards;
                }
            }
            return vec![TapeShard {
                op_start: start,
                op_end: end,
                reserve_bytes: estimate_reserve(total_weight),
                initial_tight: None,
            }];
        }

        let num_shards = target_shards.min(root_ends.len());
        let mut shards = Vec::with_capacity(num_shards);
        let mut cur_start = start;
        let mut cur_weight = 0usize;
        let mut remaining_weight = total_weight;
        let mut remaining_shards = num_shards;

        for (i, &(block_end, w)) in root_ends.iter().enumerate() {
            cur_weight = cur_weight.saturating_add(w);
            let blocks_left_after = root_ends.len() - 1 - i;
            let ideal = remaining_weight / remaining_shards.max(1);
            let must_close = remaining_shards == 1 && blocks_left_after == 0;
            let should_cut = remaining_shards > 1
                && (cur_weight >= ideal || blocks_left_after == remaining_shards - 1);
            if must_close || should_cut {
                shards.push(TapeShard {
                    op_start: cur_start,
                    op_end: block_end,
                    reserve_bytes: estimate_reserve(cur_weight),
                    initial_tight: None,
                });
                remaining_weight = remaining_weight.saturating_sub(cur_weight);
                remaining_shards -= 1;
                cur_start = block_end;
                cur_weight = 0;
            }
        }
        if cur_start < end {
            shards.push(TapeShard {
                op_start: cur_start,
                op_end: end,
                reserve_bytes: estimate_reserve(cur_weight),
                initial_tight: None,
            });
        }
        shards
    }

    /// Shards a single finalized root-level `OpenList..CloseList` spanning
    /// `start..end` along its direct depth-1 `OpenItem..CloseItem` boundaries
    /// when it holds at least `2 * target_shards` direct items.
    fn partition_root_list_ops(
        &self,
        start: usize,
        end: usize,
        target_shards: usize,
    ) -> Option<Vec<TapeShard>> {
        if end.saturating_sub(start) < 2 {
            return None;
        }
        let ops = &self.scratch.tape;
        let mut item_ends: Vec<(usize, usize)> = Vec::new();
        let mut item_depth: usize = 1;
        let mut item_weight: usize = 0;
        let mut total_weight: usize = 0;

        for (rel, &op) in ops[start + 1..end - 1].iter().enumerate() {
            let abs_idx = start + 1 + rel;
            let w = self.op_weight(op);
            item_weight = item_weight.saturating_add(w);
            total_weight = total_weight.saturating_add(w);
            match op.tag {
                OpTag::OpenQuote | OpTag::OpenList | OpTag::OpenItem => {
                    item_depth += 1;
                }
                OpTag::CloseQuote | OpTag::CloseList | OpTag::CloseItem => {
                    item_depth = item_depth.saturating_sub(1);
                }
                _ => {}
            }
            if item_depth == 1 && op.tag == OpTag::CloseItem {
                item_ends.push((abs_idx + 1, item_weight));
                item_weight = 0;
            }
        }

        if item_depth != 1
            || item_ends.len() < target_shards.saturating_mul(2)
            || item_ends.last().is_none_or(|&(e, _)| e != end - 1)
        {
            return None;
        }

        let list_tight = (ops[start].flags & LIST_TIGHT) != 0;
        let num_shards = target_shards.min(item_ends.len());
        let mut shards = Vec::with_capacity(num_shards);
        let mut cur_start = start;
        let mut cur_weight = 0usize;
        let mut remaining_weight = total_weight;
        let mut remaining_shards = num_shards;

        for (i, &(item_end, w)) in item_ends.iter().enumerate() {
            cur_weight = cur_weight.saturating_add(w);
            let items_left_after = item_ends.len() - 1 - i;
            let ideal = remaining_weight / remaining_shards.max(1);
            let must_close = remaining_shards == 1 && items_left_after == 0;
            let should_cut = remaining_shards > 1
                && (cur_weight >= ideal || items_left_after == remaining_shards - 1);
            if must_close || should_cut {
                let is_first = shards.is_empty();
                let op_end = if must_close { end } else { item_end };
                shards.push(TapeShard {
                    op_start: cur_start,
                    op_end,
                    reserve_bytes: estimate_reserve(cur_weight),
                    initial_tight: if is_first { None } else { Some(list_tight) },
                });
                remaining_weight = remaining_weight.saturating_sub(cur_weight);
                remaining_shards -= 1;
                cur_start = op_end;
                cur_weight = 0;
            }
        }
        debug_assert!(shards.len() >= 2);
        debug_assert_eq!(shards.first().map(|s| s.op_start), Some(start));
        debug_assert_eq!(shards.last().map(|s| s.op_end), Some(end));
        Some(shards)
    }

    #[inline]
    fn op_weight(&self, op: super::tape::BlockOp) -> usize {
        match op.tag {
            OpTag::Paragraph | OpTag::Heading | OpTag::CodeBlock | OpTag::HtmlBlock => {
                if (op.flags & OP_FRAGMENTED) == 0 {
                    (op.end.saturating_sub(op.start) as usize).max(16)
                } else {
                    let s = op.start as usize;
                    let c = op.end as usize;
                    let mut sum = 0usize;
                    for sl in &self.scratch.line_slices[s..s + c] {
                        sum = sum.saturating_add(sl.end.saturating_sub(sl.start) as usize + 1);
                    }
                    sum.max(16)
                }
            }
            #[cfg(feature = "native-gfm")]
            OpTag::Table => {
                let table = self.scratch.tables.tables[op.start as usize];
                let rows = table.row_len as usize;
                let cols = table.columns as usize;
                rows.saturating_mul(cols).saturating_mul(24).max(64)
            }
            _ => 8,
        }
    }

    /// Emits HTML for `shard` of this finalized chunk into `out`.
    #[allow(clippy::too_many_arguments)]
    pub fn emit_shard(
        &self,
        src: &str,
        options: &Options,
        gfm_mask: GfmMask,
        shard: TapeShard,
        link_defs: &TapeLinkDefs,
        exact_budget: usize,
        external_budget: Option<&dyn ReferenceBudget>,
        emit_scratch: &mut EmitScratch,
        out: &mut String,
    ) -> EmitOutcome {
        emit_tape_slice(
            src,
            options,
            gfm_mask,
            &self.scratch,
            shard.op_start..shard.op_end,
            shard.initial_tight,
            link_defs,
            exact_budget,
            external_budget,
            shard.reserve_bytes,
            emit_scratch,
            out,
        )
    }
}

#[inline]
const fn estimate_reserve(weight: usize) -> usize {
    weight.saturating_add(weight / 4).saturating_add(64)
}

/// Reconciles boundary `prev -> next` using strict Case A + Case C rules.
pub fn reconcile_boundary(
    src: &str,
    prev: &mut ParsedChunk,
    next: &mut ParsedChunk,
    max_nesting: Option<usize>,
    gfm_mask: GfmMask,
    tile_size: TileSize,
) -> BoundaryResult {
    reconcile_chunk_boundary(
        src,
        &mut prev.scratch,
        &mut prev.local_defs,
        &mut prev.def_text_buf,
        &mut prev.exit,
        next.range.clone(),
        &next.sync_points,
        &mut next.valid_op_start,
        &mut next.valid_def_start,
        max_nesting,
        gfm_mask,
        tile_size,
    )
}

/// Merges surviving duplicate-preserving link-definition logs across `chunks`
/// in strict document order, applying CommonMark §4.7 first-wins ONCE.
///
/// Returns `false` if `out_defs.owned_pool` would overflow `u32::MAX`.
#[must_use]
pub fn merge_link_defs(src: &str, chunks: &[ParsedChunk], out_defs: &mut TapeLinkDefs) -> bool {
    out_defs.clear();
    for chunk in chunks {
        if chunk.valid_def_start >= chunk.local_defs.len() {
            continue;
        }
        let chunk_buf = chunk.def_text_buf.as_str();
        for raw in &chunk.local_defs[chunk.valid_def_start..] {
            if !out_defs.insert_first_wins(raw, src, chunk_buf) {
                return false;
            }
        }
    }
    true
}

#[cfg(not(target_arch = "wasm32"))]
impl EmitScratch {
    /// Total heap backing capacity retained by this emitter scratch, in bytes.
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        self.info_buf
            .capacity()
            .saturating_add(
                self.tight_overflow
                    .capacity()
                    .saturating_mul(core::mem::size_of::<bool>()),
            )
            .saturating_add(self.join.capacity())
            .saturating_add(self.inline.retained_bytes())
    }
}

/// Conservative physical heap size of a `std::collections::HashMap<K, V>`
/// table (hashbrown 7/8 load factor -> power-of-two bucket count, plus 1
/// control byte per bucket and 16-byte SIMD control group tail).
#[cfg(not(target_arch = "wasm32"))]
#[inline]
fn hashbrown_table_bytes<K, V>(usable_cap: usize) -> usize {
    if usable_cap == 0 {
        return 0;
    }
    let buckets = usable_cap
        .saturating_mul(8)
        .div_ceil(7)
        .max(4)
        .checked_next_power_of_two()
        .unwrap_or(usize::MAX);
    buckets
        .saturating_mul(core::mem::size_of::<(K, V)>() + 1)
        .saturating_add(16)
}

#[cfg(not(target_arch = "wasm32"))]
impl TapeLinkDefs {
    /// Total heap backing capacity retained by this link-definition table
    /// (including physical hashbrown bucket table + SIMD control tail, live
    /// key string capacities, decoded payload pool, and recycled keys), in
    /// bytes.
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        let map_table = hashbrown_table_bytes::<String, IndexedLinkDef>(self.map.capacity());
        let key_bytes = self
            .map
            .keys()
            .fold(0usize, |acc, k| acc.saturating_add(k.capacity()));
        let recycled_table = self
            .recycled_keys
            .capacity()
            .saturating_mul(core::mem::size_of::<String>());
        let recycled_bytes = self
            .recycled_keys
            .iter()
            .fold(0usize, |acc, k| acc.saturating_add(k.capacity()));
        map_table
            .saturating_add(key_bytes)
            .saturating_add(self.owned_pool.capacity())
            .saturating_add(recycled_table)
            .saturating_add(recycled_bytes)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ParsedChunk {
    /// Total heap backing capacity retained by this parsed chunk (tape, line
    /// slices, sync points, link-definition log, and scratch buffers), in
    /// bytes.
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        self.scratch
            .retained_bytes()
            .saturating_add(
                self.sync_points
                    .capacity()
                    .saturating_mul(core::mem::size_of::<RootSyncPoint>()),
            )
            .saturating_add(
                self.local_defs
                    .capacity()
                    .saturating_mul(core::mem::size_of::<PackedRawDef>()),
            )
            .saturating_add(self.def_text_buf.capacity())
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{
        BoundaryOutcome, GfmMask, ParsedChunk, TapeLinkDefs, TileSize, merge_link_defs,
        reconcile_boundary,
    };
    use crate::stage1::linkdefs::{
        PackedRawDef, RAW_DEF_DEST_IN_BUF, RAW_DEF_HAS_TITLE, RAW_DEF_KEY_IN_BUF,
        RAW_DEF_TITLE_IN_BUF,
    };

    #[test]
    fn packed_raw_def_duplicates_and_decoded_payloads_across_chunks() {
        let part0 = "[Dup]: /first&amp;one \"First \\\"Title\\\"\"\n[Only0]: /zero\n\n";
        let part1 = "[dup]: /second \"Ignored\"\n[Esc1]: /two&lt;3 \"T&amp;1\"\n";
        let src = format!("{part0}{part1}");
        let cut = part0.len();

        let mut c0 = ParsedChunk::new();
        let mut c1 = ParsedChunk::new();
        assert!(c0.parse(
            &src,
            0..cut,
            true,
            true,
            None,
            GfmMask::NONE,
            TileSize::Tile4K
        ));
        assert!(c1.parse(
            &src,
            cut..src.len(),
            false,
            true,
            None,
            GfmMask::NONE,
            TileSize::Tile4K
        ));
        let res = reconcile_boundary(
            &src,
            &mut c0,
            &mut c1,
            None,
            GfmMask::NONE,
            TileSize::Tile4K,
        );
        assert_eq!(res.outcome, BoundaryOutcome::Valid);
        assert!(c1.finish(&src, None, GfmMask::NONE, TileSize::Tile4K));

        // Both chunks retain decoded/normalized payloads in their own `def_text_buf`.
        assert!(!c0.def_text_buf.is_empty());
        assert!(!c1.def_text_buf.is_empty());
        assert_eq!(c0.local_defs.len(), 2);
        assert_eq!(c1.local_defs.len(), 2);

        let mut defs = TapeLinkDefs::new();
        assert!(merge_link_defs(&src, &[c0, c1], &mut defs));

        // First-wins across chunks: `dup` resolves to chunk 0's entity-decoded payload.
        let (dest, title) = defs.get_cow("dup", &src).expect("dup present");
        assert_eq!(dest.as_ref(), "/first&one");
        assert_eq!(title.as_deref(), Some("First \"Title\""));
        assert_eq!(
            defs.get_cost("dup"),
            Some("/first&one".len() + "First \"Title\"".len())
        );

        // Borrowed clean dest stays zero-copy `Cow::Borrowed`.
        let (dest0, title0) = defs.get_cow("only0", &src).expect("only0 present");
        assert!(matches!(dest0, Cow::Borrowed("/zero")));
        assert!(title0.is_none());

        // Chunk 1's own entity-decoded def resolves cleanly from `c1.def_text_buf`.
        let (dest1, title1) = defs.get_cow("esc1", &src).expect("esc1 present");
        assert_eq!(dest1.as_ref(), "/two<3");
        assert_eq!(title1.as_deref(), Some("T&1"));
    }

    #[test]
    fn boundary_repair_overwrites_speculative_defs_while_preserving_surviving_next_buf() {
        // Chunk 0 leaves a BlockQuote + Paragraph open.
        // In Chunk 1's speculative parse:
        //   - `[Fake]` dissolves as a def (`c1.local_defs[0]`)
        //   - `>\n> [Repaired]` dissolves as a def (`c1.local_defs[1]`)
        //   - `[Real]` dissolves after a strict-root sync point (`c1.local_defs[2]` in `c1.def_text_buf`)
        // During boundary reconciliation, `c0` continues its paragraph lazily over `[Fake]`
        // (eliminating `[Fake]`), parses `[Repaired]` into `c0.local_defs` + `c0.def_text_buf`,
        // and syncs at `[Real]` so `c1.local_defs[c1.valid_def_start..]` preserves `[Real]`
        // referencing `c1.def_text_buf`.
        let part0 = "> first line\n";
        let part1 = "[Fake]: /bad&amp;1 \"Bad\"\n>\n> [Repaired]: /rep&amp;0 \"Rep\"\n\n[Real]: /good&amp;2 \"Title &amp; 2\"\n\nend\n";
        let src = format!("{part0}{part1}");
        let cut = part0.len();

        let mut c0 = ParsedChunk::new();
        let mut c1 = ParsedChunk::new();
        assert!(c0.parse(
            &src,
            0..cut,
            true,
            true,
            None,
            GfmMask::NONE,
            TileSize::Tile4K
        ));
        assert!(c1.parse(
            &src,
            cut..src.len(),
            false,
            true,
            None,
            GfmMask::NONE,
            TileSize::Tile4K
        ));

        // Speculative chunk 1 saw `[Fake]`, `[Repaired]`, and `[Real]`.
        assert_eq!(c1.local_defs.len(), 3);
        let res = reconcile_boundary(
            &src,
            &mut c0,
            &mut c1,
            None,
            GfmMask::NONE,
            TileSize::Tile4K,
        );
        assert_eq!(res.outcome, BoundaryOutcome::Synced);
        assert!(res.repaired_bytes > 0);
        assert_eq!(
            c0.local_defs.len(),
            1,
            "repaired [Repaired] must append to prev.local_defs"
        );
        assert!(
            !c0.def_text_buf.is_empty(),
            "repaired [Repaired] payload must live in prev.def_text_buf"
        );
        assert_eq!(
            c1.valid_def_start, 2,
            "speculative [Fake] and [Repaired] must be trimmed from next"
        );
        assert!(c1.finish(&src, None, GfmMask::NONE, TileSize::Tile4K));

        let mut defs = TapeLinkDefs::new();
        assert!(merge_link_defs(&src, &[c0, c1], &mut defs));

        // `[Fake]` was a lazy paragraph continuation and MUST NOT exist.
        assert!(defs.get_cow("fake", &src).is_none());
        // `[Repaired]` was parsed during repair into `c0.def_text_buf`.
        let (rep_dest, rep_title) = defs.get_cow("repaired", &src).expect("repaired present");
        assert_eq!(rep_dest.as_ref(), "/rep&0");
        assert_eq!(rep_title.as_deref(), Some("Rep"));
        // `[Real]` survived in `c1.local_defs[c1.valid_def_start..]` referencing `c1.def_text_buf`.
        let (real_dest, real_title) = defs.get_cow("real", &src).expect("real present");
        assert_eq!(real_dest.as_ref(), "/good&2");
        assert_eq!(real_title.as_deref(), Some("Title & 2"));
    }

    #[test]
    fn tape_link_defs_recycles_keys_across_calls_without_allocating_for_duplicates() {
        let src1 = "[alpha]: /a\n[alpha]: /a2\n[beta]: /b\n[beta]: /b2\n[gamma]: /c\n";
        let src2 = "[delta]: /d\n[delta]: /d2\n[epsilon]: /e\n";

        let mut chunk = ParsedChunk::new();
        let mut defs = TapeLinkDefs::new();

        assert!(chunk.parse(
            src1,
            0..src1.len(),
            true,
            false,
            None,
            GfmMask::NONE,
            TileSize::Tile4K
        ));
        assert!(merge_link_defs(
            src1,
            std::slice::from_ref(&chunk),
            &mut defs
        ));
        assert_eq!(defs.map.len(), 3);
        assert_eq!(defs.recycled_keys.len(), 0);

        // Clearing recycles the 3 unique key Strings.
        defs.clear();
        assert!(defs.map.is_empty());
        assert_eq!(defs.recycled_keys.len(), 3);
        let cap_ptrs: Vec<usize> = defs
            .recycled_keys
            .iter()
            .map(|s| s.as_ptr() as usize)
            .collect();

        // Merging `src2` (2 unique keys + 1 duplicate) consumes ONLY 2 recycled keys,
        // leaving 1 in the pool (duplicate `[delta]` did not pop from `recycled_keys`).
        assert!(chunk.parse(
            src2,
            0..src2.len(),
            true,
            false,
            None,
            GfmMask::NONE,
            TileSize::Tile4K
        ));
        assert!(merge_link_defs(
            src2,
            std::slice::from_ref(&chunk),
            &mut defs
        ));
        assert_eq!(defs.map.len(), 2);
        assert_eq!(
            defs.recycled_keys.len(),
            1,
            "duplicate def must not consume a recycled key String"
        );
        // Reused allocations came from `recycled_keys`.
        for key in defs.map.keys() {
            assert!(cap_ptrs.contains(&(key.as_ptr() as usize)));
        }
    }

    #[test]
    fn packed_raw_def_edge_cases_and_empty_dest_title_work() {
        let mut defs = TapeLinkDefs::new();
        let src = "key/dest";
        let buf = "kdesttitle";
        // Synthesize a `PackedRawDef` with all flags set referencing `buf`.
        let raw = PackedRawDef {
            key_start: 0,
            key_end: 1,
            dest_start: 1,
            dest_end: 5,
            title_start: 5,
            title_end: 10,
            flags: RAW_DEF_KEY_IN_BUF
                | RAW_DEF_DEST_IN_BUF
                | RAW_DEF_HAS_TITLE
                | RAW_DEF_TITLE_IN_BUF,
        };
        assert!(defs.insert_first_wins(&raw, src, buf));
        let (dest, title) = defs.get_cow("k", src).expect("inserted");
        assert_eq!(dest.as_ref(), "dest");
        assert_eq!(title.as_deref(), Some("title"));
        // Duplicate key ignores later payload even if it has different offsets.
        let dup = PackedRawDef {
            dest_start: 0,
            dest_end: 0,
            title_start: u32::MAX,
            title_end: 0,
            flags: RAW_DEF_KEY_IN_BUF,
            ..raw
        };
        assert!(defs.insert_first_wins(&dup, src, buf));
        let (dest2, title2) = defs.get_cow("k", src).expect("first wins");
        assert_eq!(dest2.as_ref(), "dest");
        assert_eq!(title2.as_deref(), Some("title"));

        // First insertion with empty destination "" and explicitly present empty title Some("").
        let empty_both = PackedRawDef {
            key_start: 0,
            key_end: 3,
            dest_start: 0,
            dest_end: 0,
            title_start: 0,
            title_end: 0,
            flags: RAW_DEF_HAS_TITLE,
        };
        assert!(defs.insert_first_wins(&empty_both, src, buf));
        let (dest3, title3) = defs.get_cow("key", src).expect("empty dest+title inserted");
        assert_eq!(dest3.as_ref(), "");
        assert_eq!(title3.as_deref(), Some(""));

        // First insertion with empty destination "" and absent title None.
        let empty_no_title = PackedRawDef {
            key_start: 4,
            key_end: 8,
            dest_start: 0,
            dest_end: 0,
            title_start: 0,
            title_end: 0,
            flags: 0,
        };
        assert!(defs.insert_first_wins(&empty_no_title, src, buf));
        let (dest4, title4) = defs.get_cow("dest", src).expect("empty dest without title");
        assert_eq!(dest4.as_ref(), "");
        assert_eq!(title4.as_deref(), None);
    }

    #[test]
    fn partition_root_ops_shards_monolithic_root_lists_with_exact_initial_tight() {
        let mut tight_list = String::new();
        for i in 0..16 {
            tight_list.push_str(&format!("- item {i}\n"));
        }
        let mut loose_ol = String::new();
        for i in 0..16 {
            let n = 7 + i;
            loose_ol.push_str(&format!("{n}. loose item {i}\n\n"));
        }
        let mut short_list = String::new();
        for i in 0..7 {
            short_list.push_str(&format!("- short {i}\n"));
        }

        for (label, src, expect_tight) in [
            ("tight_ul", tight_list.as_str(), true),
            ("loose_ol", loose_ol.as_str(), false),
        ] {
            let mut chunk = ParsedChunk::new();
            assert!(chunk.parse(
                src,
                0..src.len(),
                true,
                false,
                None,
                GfmMask::NONE,
                TileSize::Tile4K
            ));
            let shards = chunk.partition_root_ops(4);
            assert_eq!(
                shards.len(),
                4,
                "{label} should split into 4 depth-1 shards"
            );
            assert_eq!(
                shards[0].initial_tight, None,
                "{label} shard 0 emits OpenList and must have initial_tight = None"
            );
            for (idx, shard) in shards.iter().enumerate().skip(1) {
                assert_eq!(
                    shard.initial_tight,
                    Some(expect_tight),
                    "{label} interior/final shard {idx} must carry exact list tightness"
                );
            }
            // Verify full contiguous op coverage from OpenList through CloseList.
            assert_eq!(shards[0].op_start, chunk.valid_op_range().start);
            assert_eq!(shards.last().unwrap().op_end, chunk.valid_op_range().end);
            for pair in shards.windows(2) {
                assert_eq!(pair[0].op_end, pair[1].op_start);
            }
        }

        // Fewer than 2 * target_shards items stays as a single depth-0 shard.
        let mut short_chunk = ParsedChunk::new();
        assert!(short_chunk.parse(
            &short_list,
            0..short_list.len(),
            true,
            false,
            None,
            GfmMask::NONE,
            TileSize::Tile4K
        ));
        let short_shards = short_chunk.partition_root_ops(4);
        assert_eq!(short_shards.len(), 1);
        assert_eq!(short_shards[0].initial_tight, None);
    }
}
