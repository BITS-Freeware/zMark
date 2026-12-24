//! Thread-independent Stage-1 block-tape seams for external parallel
//! drivers (such as `zmark-parallel`, decision 0099).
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
use super::linkdefs::{RawDefText, RawLinkDef};
use super::tape::{OP_FRAGMENTED, OpTag, TapeScratch, TileSize};
pub use crate::inline::ReferenceBudget;

/// Canonical Stage-1 mode eligible for parallel execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage1Mode {
    /// Plain CommonMark (0 extensions, no highlighter).
    Plain,
    /// Canonical native GFM (no custom extensions, no highlighter).
    NativeGfm,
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
    if options.is_empty() {
        return Some(Stage1Mode::Plain);
    }
    #[cfg(feature = "native-gfm")]
    if options.prepared().native_gfm {
        return Some(Stage1Mode::NativeGfm);
    }
    None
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

/// One balanced depth-0 shard of a finalized chunk's block tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapeShard {
    /// Start index into `chunk.tape`.
    pub op_start: usize,
    /// Exclusive end index into `chunk.tape`.
    pub op_end: usize,
    /// Estimated HTML output bytes for proportional worker output reservation.
    pub reserve_bytes: usize,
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
}

impl TapeLinkDefs {
    /// Creates an empty reusable link-definition table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all entries while retaining backing capacities.
    pub fn clear(&mut self) {
        self.map.clear();
        self.owned_pool.clear();
    }

    /// Whether the table holds zero link definitions.
    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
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

    /// Inserts one surviving [`RawLinkDef`] with CommonMark §4.7 first-wins
    /// semantics. Returns `false` if `owned_pool` would overflow `u32::MAX`.
    fn insert_first_wins(&mut self, raw: &RawLinkDef) -> bool {
        if self.map.contains_key(raw.key.as_str()) {
            return true;
        }
        let (dest_start, dest_end, mut flags) = match &raw.dest {
            RawDefText::Src(s, e) => (*s, *e, 0u8),
            RawDefText::Owned(text) => {
                let start = self.owned_pool.len();
                let Some(end) = start.checked_add(text.len()) else {
                    return false;
                };
                if end > u32::MAX as usize {
                    return false;
                }
                self.owned_pool.push_str(text);
                (start as u32, end as u32, DEF_DEST_OWNED)
            }
        };
        let (title_start, title_end) = match &raw.title {
            None => (u32::MAX, 0),
            Some(RawDefText::Src(s, e)) => {
                flags |= DEF_HAS_TITLE;
                (*s, *e)
            }
            Some(RawDefText::Owned(text)) => {
                flags |= DEF_HAS_TITLE | DEF_TITLE_OWNED;
                let start = self.owned_pool.len();
                let Some(end) = start.checked_add(text.len()) else {
                    return false;
                };
                if end > u32::MAX as usize {
                    return false;
                }
                self.owned_pool.push_str(text);
                (start as u32, end as u32)
            }
        };
        self.map.insert(
            raw.key.clone(),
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
/// sync points, and duplicate-preserving link-definition occurrence log.
#[derive(Default)]
pub struct ParsedChunk {
    scratch: TapeScratch,
    exit: ChunkExitState,
    range: Range<usize>,
    sync_points: Vec<RootSyncPoint>,
    local_defs: Vec<RawLinkDef>,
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
        gfm: bool,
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
            gfm,
            tile_size,
            &mut self.scratch,
            &mut self.local_defs,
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
        gfm: bool,
        tile_size: TileSize,
    ) -> bool {
        finish_chunk_open_frames(
            src,
            max_nesting,
            gfm,
            tile_size,
            &mut self.scratch,
            &mut self.local_defs,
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
            });
        }
        shards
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
        gfm: bool,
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
            gfm,
            &self.scratch,
            shard.op_start..shard.op_end,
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
    gfm: bool,
    tile_size: TileSize,
) -> BoundaryResult {
    reconcile_chunk_boundary(
        src,
        &mut prev.scratch,
        &mut prev.local_defs,
        &mut prev.exit,
        next.range.clone(),
        &next.sync_points,
        &mut next.valid_op_start,
        &mut next.valid_def_start,
        max_nesting,
        gfm,
        tile_size,
    )
}

/// Merges surviving duplicate-preserving link-definition logs across `chunks`
/// in strict document order, applying CommonMark §4.7 first-wins ONCE.
///
/// Returns `false` if `out_defs.owned_pool` would overflow `u32::MAX`.
#[must_use]
pub fn merge_link_defs(chunks: &[ParsedChunk], out_defs: &mut TapeLinkDefs) -> bool {
    out_defs.clear();
    for chunk in chunks {
        if chunk.valid_def_start >= chunk.local_defs.len() {
            continue;
        }
        for raw in &chunk.local_defs[chunk.valid_def_start..] {
            if !out_defs.insert_first_wins(raw) {
                return false;
            }
        }
    }
    true
}
