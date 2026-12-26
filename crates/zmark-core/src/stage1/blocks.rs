//! Arena-free Stage-2 block state machine emitting 16-byte POD [`BlockOp`]
//! instructions directly into [`TapeScratch`] while consuming 64-byte
//! Stage-1 SIMD tile masks.

use crate::prepared::GfmMask;

use super::linkdefs::{PackedRawDef, extract_link_defs_into_tape, extract_packed_link_defs};
use super::parallel_seam::TapeLinkDefs;
use super::scan_leaf::{self, LineCursor, ListMarker};
use super::tape::{
    BlockOp, CODE_FENCED, InfoSlice, LEAF_CLEAN, LEAF_HTML_ESC_ONLY, LIST_ORDERED,
    LIST_START_OVERFLOW, LIST_TIGHT, NO_INFO, OP_FRAGMENTED, OpTag, TapeScratch, TileSize,
};
use super::tile::{TileCursor, TileMaskLevel};

#[cfg(feature = "native-gfm")]
use super::tape::{
    CELL_CLEAN, CELL_HTML_ESC_ONLY, CELL_NO_GFM_INLINE, ITEM_TASK_MASK, LEAF_NO_GFM_INLINE,
    TapeTable, TapeTableCell, TapeTableRow,
};

/// One open container or leaf frame on Stage 2's stack (POD, `!needs_drop`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenFrame {
    pub(crate) kind: FrameKind,
    /// Cumulative container count (`BlockQuote` + `Item`) in `open[..=depth]`.
    pub(crate) containers: u32,
    pub(crate) start_line: usize,
    pub(crate) last_line_blank: bool,
}

/// Discriminant and per-frame state for [`OpenFrame`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum FrameKind {
    Document,
    BlockQuote,
    List {
        open_op_idx: u32,
        ordered: bool,
        marker: u8,
        blank_line: bool,
        item_count: u32,
        tight: bool,
        prev_item_ends_blank: bool,
    },
    Item {
        open_op_idx: u32,
        content_offset: usize,
        held: bool,
        child_count: u32,
        last_child_ends_blank: bool,
        loose: bool,
    },
    Paragraph {
        visited: bool,
        empty: bool,
    },
    CodeBlock {
        fenced: bool,
        fence_char: u8,
        fence_len: usize,
        fence_offset: usize,
        info_idx: u32,
    },
    HtmlBlock {
        kind: u8,
    },
    #[cfg(feature = "native-gfm")]
    Table {
        table_idx: u32,
        columns: usize,
        padded: usize,
        bytes: usize,
        scanned_ptr: usize,
        scanned_len: usize,
    },
}

const _: () = assert!(!core::mem::needs_drop::<OpenFrame>());

/// Target of `update_last_line_blank` at the end of a line.
#[derive(Clone, Copy, Debug)]
enum BlankTarget {
    /// The deepest currently open frame on the stack.
    TopOpen,
    /// An atomic block (`Heading` / `ThematicBreak`) or a closed `HtmlBlock`
    /// that is no longer on `open`.
    Closed { can_be_blank: bool },
}

/// Tracks an open list item whose last closed block was a dissolved
/// paragraph of link reference definitions (decision 0071).
#[derive(Clone, Copy, Debug)]
pub(crate) struct DefinitionTail {
    depth: usize,
    item_op_idx: u32,
    children: u32,
    blank: bool,
}

/// Active uncommitted leaf content (`Paragraph`, `CodeBlock`, or `HtmlBlock`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ActiveLeaf {
    contiguous: bool,
    contig_start: u32,
    contig_end: u32,
    slice_start: u32,
    slice_count: u32,
    line_count: u32,
    last_line_end_byte: u8,
    can_be_clean: bool,
    has_html_special: bool,
    #[cfg(feature = "native-gfm")]
    has_gfm_inline: bool,
}

impl ActiveLeaf {
    #[inline]
    fn reset(&mut self) {
        *self = ActiveLeaf {
            contiguous: true,
            contig_start: 0,
            contig_end: 0,
            slice_start: 0,
            slice_count: 0,
            line_count: 0,
            last_line_end_byte: 0,
            can_be_clean: true,
            has_html_special: false,
            #[cfg(feature = "native-gfm")]
            has_gfm_inline: false,
        };
    }
}

enum WalkResult {
    Matched,
    FailedAt(usize),
    FenceClosed,
}

enum SetextOutcome {
    Converted,
    Dissolved,
    NotSetext,
}

#[cfg(feature = "native-gfm")]
enum NativeStart {
    Opened,
    Consumed,
    None,
}

/// Parses `src` directly into `scratch.tape` (and `scratch.tables` when
/// `gfm_mask.contains(GfmMask::TABLES)`) without allocating an `Arena` or `TextMap`.
///
/// Returns `None` ONLY if an internal 32-bit tape index or `rebuilt_buf`
/// length would overflow `u32::MAX`, signaling `Session::to_html` to fall
/// back transparently to the arena parser.
#[inline(never)]
pub(crate) fn parse_to_tape(
    src: &str,
    max_nesting: Option<usize>,
    gfm_mask: GfmMask,
    tile_size: TileSize,
    scratch: &mut TapeScratch,
) -> Option<()> {
    if u32::try_from(src.len()).is_err() {
        return None;
    }
    scratch.clear();
    // Reserve approximate tape capacity to avoid regrowth on warm documents.
    let est_ops = (src.len() / 32).clamp(16, 4096);
    if scratch.tape.capacity() < est_ops {
        scratch.tape.reserve(est_ops);
    }
    scratch.open.push(OpenFrame {
        kind: FrameKind::Document,
        containers: 0,
        start_line: 0,
        last_line_blank: false,
    });

    // Skip one leading UTF-8 BOM, matching `parser/mod.rs`.
    let mut line_start = if src.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };

    let bytes = src.as_bytes();
    let mut tile_buf = std::mem::take(&mut scratch.tile);
    let mut link_defs = std::mem::take(&mut scratch.link_defs);
    let overflowed = {
        let tile = TileCursor::new(
            bytes,
            &mut tile_buf,
            TileMaskLevel::for_mask(gfm_mask),
            tile_size,
            line_start,
        );
        let mut builder = BlockBuilder {
            src,
            bytes,
            scratch,
            tile,
            def_sink: DefSink::Tape(&mut link_defs),
            max_nesting,
            gfm_mask,
            line_number: 0,
            blank_open: None,
            definition_tail: None,
            thematic_dead: (0, 0),
            line_is_src: true,
            leaf: ActiveLeaf::default(),
            overflowed: false,
        };
        builder.run(&mut line_start);
        builder.overflowed
    };
    scratch.tile = tile_buf;
    scratch.link_defs = link_defs;
    if overflowed { None } else { Some(()) }
}

/// Pre-line strict-root synchronization point recorded during speculative
/// chunk parsing when `open == [Document]` and `definition_tail.is_none()`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RootSyncPoint {
    pub(crate) src_offset: u32,
    pub(crate) op_idx: u32,
    pub(crate) def_idx: u32,
}

/// Live pre-EOF state of a chunk's [`BlockBuilder`] preserved across chunk
/// boundaries for strict-root verification and monotonic serial repair.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ChunkExitState {
    pub(crate) blank_open: Option<usize>,
    pub(crate) definition_tail: Option<DefinitionTail>,
    pub(crate) leaf: ActiveLeaf,
    pub(crate) line_number: usize,
}

/// Outcome of reconciling boundary `prev -> next`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryOutcome {
    /// `prev` already ended in strict neutral root state (`open == [Document]`,
    /// `definition_tail.is_none()`): zero repair needed.
    Valid,
    /// `prev` resumed across `next` and synchronized at a strict root renewal
    /// point inside `next`, trimming only the invalid prefix of `next`.
    Synced,
    /// `prev` resumed through all of `next` without hitting a root renewal
    /// point; `next` is completely superseded and `prev` stays active.
    SwallowedNext,
}

/// Detailed result of reconciling a speculative chunk boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundaryResult {
    /// Reconciliation outcome.
    pub outcome: BoundaryOutcome,
    /// Physical bytes of `next` parsed during serial repair (`0` for `Valid`).
    pub repaired_bytes: usize,
    /// Whether an internal 32-bit tape/buffer bound overflowed during repair.
    pub overflowed: bool,
}

/// Parses `src[range]` into `scratch` + append-only `local_defs` +
/// `sync_points`, using a strictly bounded [`TileCursor`].
///
/// When `speculative` is `true`, leaves `scratch.open[1..]` unclosed at
/// `range.end` and returns the live [`ChunkExitState`] for boundary
/// reconciliation. When `false`, seals all open frames (EOF close).
/// Returns `None` on 32-bit tape/buffer overflow.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_chunk_into(
    src: &str,
    range: std::ops::Range<usize>,
    strip_bom: bool,
    speculative: bool,
    max_nesting: Option<usize>,
    gfm_mask: GfmMask,
    tile_size: TileSize,
    scratch: &mut TapeScratch,
    local_defs: &mut Vec<PackedRawDef>,
    def_text_buf: &mut String,
    sync_points: &mut Vec<RootSyncPoint>,
) -> Option<ChunkExitState> {
    if u32::try_from(src.len()).is_err() || range.start > range.end || range.end > src.len() {
        return None;
    }
    scratch.clear();
    local_defs.clear();
    def_text_buf.clear();
    sync_points.clear();
    let chunk_len = range.end - range.start;
    let est_ops = (chunk_len / 32).clamp(16, 4096);
    if scratch.tape.capacity() < est_ops {
        scratch.tape.reserve(est_ops);
    }
    scratch.open.push(OpenFrame {
        kind: FrameKind::Document,
        containers: 0,
        start_line: 0,
        last_line_blank: false,
    });

    let mut line_start = range.start;
    if strip_bom && line_start == 0 && src.starts_with('\u{feff}') {
        line_start = '\u{feff}'.len_utf8().min(range.end);
    }

    let bytes = src.as_bytes();
    let mut tile_buf = std::mem::take(&mut scratch.tile);
    let outcome = {
        let tile = TileCursor::new_bounded(
            bytes,
            &mut tile_buf,
            TileMaskLevel::for_mask(gfm_mask),
            tile_size,
            line_start,
            range.end,
        );
        let mut builder = BlockBuilder {
            src,
            bytes,
            scratch,
            tile,
            def_sink: DefSink::Log {
                defs: local_defs,
                buf: def_text_buf,
            },
            max_nesting,
            gfm_mask,
            line_number: 0,
            blank_open: None,
            definition_tail: None,
            thematic_dead: (0, 0),
            line_is_src: true,
            leaf: ActiveLeaf::default(),
            overflowed: false,
        };
        builder.run_bounded(
            &mut line_start,
            range.end,
            !speculative,
            if speculative { Some(sync_points) } else { None },
        );
        if builder.overflowed {
            None
        } else {
            Some(ChunkExitState {
                blank_open: builder.blank_open,
                definition_tail: builder.definition_tail,
                leaf: builder.leaf,
                line_number: builder.line_number,
            })
        }
    };
    scratch.tile = tile_buf;
    outcome
}

/// Seals any remaining open frames on a speculative chunk at EOF.
/// Returns `false` if a 32-bit tape/buffer bound overflowed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn finish_chunk_open_frames(
    src: &str,
    max_nesting: Option<usize>,
    gfm_mask: GfmMask,
    tile_size: TileSize,
    scratch: &mut TapeScratch,
    local_defs: &mut Vec<PackedRawDef>,
    def_text_buf: &mut String,
    exit: &mut ChunkExitState,
) -> bool {
    if scratch.open.len() <= 1 {
        return true;
    }
    let bytes = src.as_bytes();
    let mut tile_buf = std::mem::take(&mut scratch.tile);
    let overflowed = {
        let tile = TileCursor::new_bounded(
            bytes,
            &mut tile_buf,
            TileMaskLevel::for_mask(gfm_mask),
            tile_size,
            src.len(),
            src.len(),
        );
        let mut builder = BlockBuilder {
            src,
            bytes,
            scratch,
            tile,
            def_sink: DefSink::Log {
                defs: local_defs,
                buf: def_text_buf,
            },
            max_nesting,
            gfm_mask,
            line_number: exit.line_number,
            blank_open: exit.blank_open,
            definition_tail: exit.definition_tail,
            thematic_dead: (0, 0),
            line_is_src: true,
            leaf: exit.leaf,
            overflowed: false,
        };
        while builder.scratch.open.len() > 1 {
            builder.close_last();
            if builder.overflowed {
                break;
            }
        }
        exit.blank_open = builder.blank_open;
        exit.definition_tail = builder.definition_tail;
        exit.leaf = builder.leaf;
        exit.line_number = builder.line_number;
        builder.overflowed
    };
    scratch.tile = tile_buf;
    !overflowed
}

/// Reconciles boundary `prev -> next` using strict Case A + Case C rules:
/// - **Case A (`Valid`):** `prev` ended with `open == [Document]` and
///   `definition_tail.is_none()` (zero bytes repaired).
/// - **Case C (`Synced` / `SwallowedNext`):** resumes `prev` monotonically
///   across `next_range` with a strictly bounded `TileCursor` and O(1)
///   amortized two-pointer checks against `next_sync_points`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn reconcile_chunk_boundary(
    src: &str,
    prev_scratch: &mut TapeScratch,
    prev_defs: &mut Vec<PackedRawDef>,
    prev_def_buf: &mut String,
    prev_exit: &mut ChunkExitState,
    next_range: std::ops::Range<usize>,
    next_sync_points: &[RootSyncPoint],
    next_valid_op_start: &mut usize,
    next_valid_def_start: &mut usize,
    max_nesting: Option<usize>,
    gfm_mask: GfmMask,
    tile_size: TileSize,
) -> BoundaryResult {
    // Case A: strictly neutral root state at end of `prev`.
    if prev_scratch.open.len() == 1 && prev_exit.definition_tail.is_none() {
        return BoundaryResult {
            outcome: BoundaryOutcome::Valid,
            repaired_bytes: 0,
            overflowed: false,
        };
    }

    if next_range.start >= next_range.end {
        return BoundaryResult {
            outcome: BoundaryOutcome::SwallowedNext,
            repaired_bytes: 0,
            overflowed: false,
        };
    }

    // Case C: resume `prev`'s live BlockBuilder monotonically across `next_range`.
    let bytes = src.as_bytes();
    let mut tile_buf = std::mem::take(&mut prev_scratch.tile);
    let mut line_start = next_range.start;
    let mut sync_idx = 0usize;
    let mut synced: Option<RootSyncPoint> = None;

    let overflowed = {
        let tile = TileCursor::new_bounded(
            bytes,
            &mut tile_buf,
            TileMaskLevel::for_mask(gfm_mask),
            tile_size,
            next_range.start,
            next_range.end,
        );
        let mut builder = BlockBuilder {
            src,
            bytes,
            scratch: prev_scratch,
            tile,
            def_sink: DefSink::Log {
                defs: prev_defs,
                buf: prev_def_buf,
            },
            max_nesting,
            gfm_mask,
            line_number: prev_exit.line_number,
            blank_open: prev_exit.blank_open,
            definition_tail: prev_exit.definition_tail,
            thematic_dead: (0, 0),
            line_is_src: true,
            leaf: prev_exit.leaf,
            overflowed: false,
        };
        while line_start < next_range.end {
            // Advance two-pointer sync cursor monotonically (O(1) amortized).
            while sync_idx < next_sync_points.len()
                && (next_sync_points[sync_idx].src_offset as usize) < line_start
            {
                sync_idx += 1;
            }
            if builder.scratch.open.len() == 1
                && builder.definition_tail.is_none()
                && sync_idx < next_sync_points.len()
                && (next_sync_points[sync_idx].src_offset as usize) == line_start
            {
                synced = Some(next_sync_points[sync_idx]);
                break;
            }
            let start = line_start;
            let (line_end, has_nul) = builder.tile.next_line_end(start);
            let mut next_start = line_end;
            if line_end < next_range.end {
                next_start += 1;
                if bytes[line_end] == b'\r'
                    && next_start < next_range.end
                    && bytes[next_start] == b'\n'
                {
                    next_start += 1;
                }
            }
            builder.line_number += 1;
            builder.line_is_src = !has_nul;
            if !has_nul {
                builder.process_line_src(start, line_end, next_start);
            } else {
                builder.build_nul_line(start, line_end);
                builder.process_line_nul(start, line_end, next_start);
            }
            if builder.overflowed {
                break;
            }
            line_start = next_start;
        }
        prev_exit.blank_open = builder.blank_open;
        prev_exit.definition_tail = builder.definition_tail;
        prev_exit.leaf = builder.leaf;
        prev_exit.line_number = builder.line_number;
        builder.overflowed
    };
    prev_scratch.tile = tile_buf;

    if overflowed {
        return BoundaryResult {
            outcome: BoundaryOutcome::SwallowedNext,
            repaired_bytes: line_start.saturating_sub(next_range.start),
            overflowed: true,
        };
    }

    if let Some(sp) = synced {
        *next_valid_op_start = sp.op_idx as usize;
        *next_valid_def_start = sp.def_idx as usize;
        BoundaryResult {
            outcome: BoundaryOutcome::Synced,
            repaired_bytes: (sp.src_offset as usize).saturating_sub(next_range.start),
            overflowed: false,
        }
    } else {
        BoundaryResult {
            outcome: BoundaryOutcome::SwallowedNext,
            repaired_bytes: next_range.end.saturating_sub(next_range.start),
            overflowed: false,
        }
    }
}

enum DefSink<'d> {
    Tape(&'d mut TapeLinkDefs),
    Log {
        defs: &'d mut Vec<PackedRawDef>,
        buf: &'d mut String,
    },
}

struct BlockBuilder<'a, 's, 'd> {
    src: &'a str,
    bytes: &'a [u8],
    scratch: &'s mut TapeScratch,
    tile: TileCursor<'a, 's>,
    def_sink: DefSink<'d>,
    max_nesting: Option<usize>,
    gfm_mask: GfmMask,
    line_number: usize,
    blank_open: Option<usize>,
    definition_tail: Option<DefinitionTail>,
    thematic_dead: (usize, usize),
    line_is_src: bool,
    leaf: ActiveLeaf,
    overflowed: bool,
}

impl<'a, 's, 'd> BlockBuilder<'a, 's, 'd> {
    fn run(&mut self, line_start: &mut usize) {
        self.run_bounded(line_start, self.bytes.len(), true, None);
    }

    fn run_bounded(
        &mut self,
        line_start: &mut usize,
        end_limit: usize,
        close_at_end: bool,
        mut sync_points: Option<&mut Vec<RootSyncPoint>>,
    ) {
        let len = end_limit.min(self.bytes.len());
        while *line_start < len {
            let start = *line_start;
            if let Some(points) = sync_points.as_deref_mut() {
                if self.scratch.open.len() == 1 && self.definition_tail.is_none() {
                    let def_idx = match &self.def_sink {
                        DefSink::Log { defs, .. } => defs.len(),
                        DefSink::Tape(_) => 0,
                    };
                    if let (Ok(src_offset), Ok(op_idx), Ok(def_idx)) = (
                        u32::try_from(start),
                        u32::try_from(self.scratch.tape.len()),
                        u32::try_from(def_idx),
                    ) {
                        points.push(RootSyncPoint {
                            src_offset,
                            op_idx,
                            def_idx,
                        });
                    } else {
                        self.overflowed = true;
                        return;
                    }
                }
            }
            let (line_end, has_nul) = self.tile.next_line_end(start);
            let mut next_start = line_end;
            if line_end < len {
                next_start += 1;
                if self.bytes[line_end] == b'\r'
                    && next_start < len
                    && self.bytes[next_start] == b'\n'
                {
                    next_start += 1;
                }
            }
            self.line_number += 1;
            self.line_is_src = !has_nul;
            if !has_nul {
                self.process_line_src(start, line_end, next_start);
            } else {
                self.build_nul_line(start, line_end);
                self.process_line_nul(start, line_end, next_start);
            }
            if self.overflowed {
                return;
            }
            *line_start = next_start;
        }
        if close_at_end {
            while self.scratch.open.len() > 1 {
                self.close_last();
                if self.overflowed {
                    return;
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn build_nul_line(&mut self, start: usize, end: usize) {
        let line = &self.bytes[start..end];
        self.scratch.nul_line.clear();
        self.scratch.nul_line.reserve(line.len() + 16);
        let mut run = 0usize;
        for (i, &b) in line.iter().enumerate() {
            if b == 0 {
                self.scratch.nul_line.extend_from_slice(&line[run..i]);
                self.scratch.nul_line.extend_from_slice(&[0xEF, 0xBF, 0xBD]);
                run = i + 1;
            }
        }
        self.scratch.nul_line.extend_from_slice(&line[run..]);
    }

    /// Hot path for lines without NUL bytes (`line_is_src == true`).
    #[inline]
    fn process_line_src(&mut self, line_offset: usize, line_end: usize, next_start: usize) {
        let line = &self.bytes[line_offset..line_end];

        // Ultra-fast paths for top-level prose/headings/fences/tables and
        // common container prefixes (lists & quotes) without `LineCursor`.
        if self.fast_top_line(line, line_offset, line_end)
            || self.fast_container_line(line, line_offset, line_end)
        {
            return;
        }

        let mut cursor = LineCursor::new(line);
        self.process_line_cursor(&mut cursor, line_offset, line_end, next_start);
    }

    #[cold]
    #[inline(never)]
    fn process_line_nul(&mut self, line_offset: usize, line_end: usize, next_start: usize) {
        let nul_copy = std::mem::take(&mut self.scratch.nul_line);
        let mut cursor = LineCursor::new(&nul_copy);
        self.process_line_cursor(&mut cursor, line_offset, line_end, next_start);
        self.scratch.nul_line = nul_copy;
    }

    /// Zero-cursor fast path for the most frequent line shapes at top level:
    /// empty lines, non-indented plain paragraphs, ATX headings, fenced code
    /// lines, and GFM table body rows.
    #[inline(always)]
    fn fast_top_line(&mut self, line: &'a [u8], line_offset: usize, line_end: usize) -> bool {
        match self.scratch.open.as_slice() {
            [_] => {
                if line.is_empty() {
                    self.blank_open = Some(0);
                    self.scratch.open[0].last_line_blank = true;
                    return true;
                }
                let first = line[0];
                if first > b' ' && !scan_leaf::may_start_block(first) {
                    self.open_paragraph_src(line_offset, line_end);
                    if self.blank_open.is_some() {
                        self.clear_blank_open(usize::MAX);
                    }
                    return true;
                }
                if first == b'#' {
                    if let Some((level, content_pos, content_len)) = scan_leaf::atx_heading(line, 0)
                    {
                        self.emit_atx_heading(
                            level,
                            &line[content_pos..content_pos + content_len],
                            content_pos,
                            line_offset,
                        );
                        if self.blank_open.is_some() {
                            self.clear_blank_open(usize::MAX);
                        }
                        return true;
                    }
                }
                false
            }
            [_, frame] => match frame.kind {
                FrameKind::Paragraph { visited, empty } => {
                    if line.is_empty() {
                        self.close_last();
                        self.scratch.open[0].last_line_blank = true;
                        self.blank_open = Some(0);
                        return true;
                    }
                    let first = line[0];
                    if first > b' ' && !scan_leaf::may_start_block(first) {
                        #[cfg(feature = "native-gfm")]
                        if self.gfm_mask.contains(GfmMask::TABLES)
                            && !visited
                            && matches!(first, b'|' | b':' | b'-' | 0x0b | 0x0c)
                        {
                            return false;
                        }
                        let _ = visited;
                        if empty {
                            if let FrameKind::Paragraph { empty: e, .. } =
                                &mut self.scratch.open[1].kind
                            {
                                *e = false;
                            }
                            self.leaf.reset();
                        }
                        self.append_paragraph_src(line_offset, line_end);
                        if self.blank_open.is_some() {
                            self.clear_blank_open(usize::MAX);
                        }
                        return true;
                    }
                    if first == b'#' {
                        if let Some((level, content_pos, content_len)) =
                            scan_leaf::atx_heading(line, 0)
                        {
                            self.close_last();
                            if self.overflowed {
                                return true;
                            }
                            self.emit_atx_heading(
                                level,
                                &line[content_pos..content_pos + content_len],
                                content_pos,
                                line_offset,
                            );
                            if self.blank_open.is_some() {
                                self.clear_blank_open(usize::MAX);
                            }
                            return true;
                        }
                    }
                    false
                }
                #[cfg(feature = "native-gfm")]
                FrameKind::Table {
                    table_idx,
                    columns,
                    padded,
                    bytes,
                    ..
                } if !line.is_empty() && line[0] == b'|' => self.fast_top_table_row(
                    line,
                    line_offset,
                    line_end,
                    table_idx,
                    columns,
                    padded,
                    bytes,
                ),
                FrameKind::CodeBlock {
                    fenced: true,
                    fence_char,
                    fence_len,
                    fence_offset,
                    ..
                } => {
                    // Specialized zero-indentation LF fast path: any line
                    // that cannot be a closing fence accumulates straight
                    // into the contiguous slice without `LineCursor`.
                    if fence_offset == 0
                        && self.bytes.get(line_end) == Some(&b'\n')
                        && (line.is_empty()
                            || (line[0] != fence_char && line[0] != b' ' && line[0] != b'\t'))
                    {
                        if self.leaf.line_count == 0 {
                            self.leaf.contiguous = true;
                            self.leaf.contig_start = line_offset as u32;
                            self.leaf.contig_end = (line_end + 1) as u32;
                            self.leaf.line_count = 1;
                            if self.blank_open.is_some() {
                                self.clear_blank_open(usize::MAX);
                            }
                            return true;
                        }
                        if self.leaf.contiguous && line_offset == self.leaf.contig_end as usize {
                            self.leaf.contig_end = (line_end + 1) as u32;
                            self.leaf.line_count += 1;
                            if self.blank_open.is_some() {
                                self.clear_blank_open(usize::MAX);
                            }
                            return true;
                        }
                    }
                    let mut cursor = LineCursor::new(line);
                    if scan_leaf::fence_close(&mut cursor, fence_char, fence_len) {
                        self.close_last();
                        return true;
                    }
                    cursor.skip_up_to_cols(fence_offset);
                    self.append_code_rest(true, &cursor, line_offset, line_end);
                    let blank = cursor.blank_from_here();
                    self.update_last_line_blank(BlankTarget::TopOpen, blank);
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Guarded fast path for lines inside nested containers (`BlockQuote`,
    /// `List`, `Item`) without tabs or active `definition_tail`:
    /// - plain continuation lines within matched containers;
    /// - same-marker sibling bullet items (`- `, `* `, `+ ` at 0 extra spaces);
    /// - repeated `>` quote prefixes.
    ///
    /// Bails cleanly with zero mutation on any tab, blank line, block-start
    /// ambiguity, or nesting edge case so the general state machine remains
    /// the single source of truth.
    #[inline(never)]
    fn fast_container_line(&mut self, line: &'a [u8], line_offset: usize, line_end: usize) -> bool {
        let open_len = self.scratch.open.len();
        if open_len < 2 || line.is_empty() || self.definition_tail.is_some() {
            return false;
        }
        let len = line.len();
        let mut pos = 0usize;

        for depth in 1..open_len {
            match self.scratch.open[depth].kind {
                FrameKind::BlockQuote => {
                    let mut sp = 0usize;
                    while sp < 3 && pos + sp < len && line[pos + sp] == b' ' {
                        sp += 1;
                    }
                    if pos + sp >= len || line[pos + sp] != b'>' {
                        return false;
                    }
                    pos += sp + 1;
                    if pos < len && line[pos] == b' ' {
                        pos += 1;
                    } else if pos < len && line[pos] == b'\t' {
                        return false;
                    }
                }
                FrameKind::List { .. } => {}
                FrameKind::Item { content_offset, .. } => {
                    // Check if the line has `content_offset` leading spaces
                    // (pure ASCII spaces, no tabs).
                    let mut spaces = 0usize;
                    while pos + spaces < len
                        && spaces < content_offset
                        && line[pos + spaces] == b' '
                    {
                        spaces += 1;
                    }
                    if spaces == content_offset {
                        pos += content_offset;
                        continue;
                    }
                    // Check for a same-marker sibling bullet item at 0 extra
                    // indentation (e.g., `- text` or `  - text`).
                    if spaces == 0 && pos + 2 < len {
                        if let FrameKind::List {
                            ordered: false,
                            marker,
                            ..
                        } = self.scratch.open[depth - 1].kind
                        {
                            let first = line[pos + 2];
                            if line[pos] == marker
                                && line[pos + 1] == b' '
                                && first > b' '
                                && !scan_leaf::may_start_block(first)
                                && (!self.gfm_mask.contains(GfmMask::TASKLIST) || first != b'[')
                            {
                                // Close previous item & everything inside it,
                                // then open the sibling item + paragraph.
                                self.close_from(depth);
                                if self.overflowed {
                                    return true;
                                }
                                // Clear blank_line on ancestor lists up to depth - 1.
                                for anc in &mut self.scratch.open[1..depth] {
                                    if let FrameKind::List { blank_line, .. } = &mut anc.kind {
                                        *blank_line = false;
                                    }
                                }
                                if let FrameKind::List {
                                    item_count,
                                    tight,
                                    prev_item_ends_blank,
                                    ..
                                } = &mut self.scratch.open[depth - 1].kind
                                {
                                    if *item_count > 0 && *prev_item_ends_blank {
                                        *tight = false;
                                    }
                                    *item_count += 1;
                                    *prev_item_ends_blank = false;
                                }
                                let Ok(item_op_idx) = u32::try_from(self.scratch.tape.len()) else {
                                    self.overflowed = true;
                                    return true;
                                };
                                self.scratch.tape.push(BlockOp {
                                    tag: OpTag::OpenItem,
                                    flags: 0,
                                    aux: 0,
                                    start: 0,
                                    end: 0,
                                    extra: 0,
                                });
                                self.push_frame(FrameKind::Item {
                                    open_op_idx: item_op_idx,
                                    content_offset: 2,
                                    held: false,
                                    child_count: 0,
                                    last_child_ends_blank: false,
                                    loose: false,
                                });
                                self.open_paragraph_src(line_offset + pos + 2, line_end);
                                if self.blank_open.is_some() {
                                    self.clear_blank_open(usize::MAX);
                                }
                                return true;
                            }
                        }
                    }
                    return false;
                }
                FrameKind::Paragraph { visited, empty } => {
                    // Only fires when `Paragraph` is the deepest frame.
                    if depth + 1 != open_len {
                        return false;
                    }
                    let mut ns = pos;
                    while ns < len && line[ns] == b' ' {
                        ns += 1;
                    }
                    if ns >= len || line[ns] == b'\t' {
                        return false;
                    }
                    let indent = ns - pos;
                    let first = line[ns];
                    if indent < 4 && scan_leaf::may_start_block(first) {
                        return false;
                    }
                    #[cfg(feature = "native-gfm")]
                    if self.gfm_mask.contains(GfmMask::TABLES)
                        && !visited
                        && matches!(first, b'|' | b':' | b'-' | 0x0b | 0x0c)
                    {
                        return false;
                    }
                    let _ = visited;
                    for anc in &mut self.scratch.open[1..depth] {
                        if let FrameKind::List { blank_line, .. } = &mut anc.kind {
                            *blank_line = false;
                        }
                    }
                    if empty {
                        if let FrameKind::Paragraph { empty: e, .. } =
                            &mut self.scratch.open[depth].kind
                        {
                            *e = false;
                        }
                        self.leaf.reset();
                    }
                    self.append_paragraph_src(line_offset + ns, line_end);
                    if self.blank_open.is_some() {
                        self.clear_blank_open(usize::MAX);
                    }
                    return true;
                }
                _ => return false,
            }
        }

        // Every open container matched (`BlockQuote` or `Item` is deepest):
        // handle a plain new paragraph line directly.
        if matches!(
            self.scratch.open[open_len - 1].kind,
            FrameKind::BlockQuote | FrameKind::Item { .. }
        ) {
            let mut ns = pos;
            while ns < len && line[ns] == b' ' {
                ns += 1;
            }
            if ns >= len || line[ns] == b'\t' {
                return false;
            }
            let indent = ns - pos;
            let first = line[ns];
            if indent >= 4 || scan_leaf::may_start_block(first) {
                return false;
            }
            #[cfg(feature = "native-gfm")]
            if self.gfm_mask.contains(GfmMask::TASKLIST)
                && matches!(self.scratch.open[open_len - 1].kind, FrameKind::Item { .. })
                && first == b'['
            {
                return false;
            }
            for anc in &mut self.scratch.open[1..open_len] {
                if let FrameKind::List { blank_line, .. } = &mut anc.kind {
                    *blank_line = false;
                }
            }
            self.open_paragraph_src(line_offset + ns, line_end);
            if self.blank_open.is_some() {
                self.clear_blank_open(usize::MAX);
            }
            return true;
        }
        false
    }

    /// Direct top-level GFM table body row fast path: skips `LineCursor`,
    /// `walk`, `open_new_blocks`, and `add_text`, scanning both clean and
    /// mixed rows in a single pass straight into `tables.cells` (no
    /// intermediate `scan_cells` buffer!).
    #[cfg(feature = "native-gfm")]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn fast_top_table_row(
        &mut self,
        line: &'a [u8],
        line_offset: usize,
        line_end: usize,
        table_idx: u32,
        columns: usize,
        padded: usize,
        bytes: usize,
    ) -> bool {
        if padded > crate::native_gfm::padding_limit(bytes) {
            return false;
        }
        let Ok(cell_start) = u32::try_from(self.scratch.tables.cells.len()) else {
            self.overflowed = true;
            return true;
        };
        let row_cache = self.tile.cache_row_masks(line_offset, line_end);
        let whole_clean = if let Some(cache) = row_cache {
            cache.is_whole_row_clean(self.bytes, line_offset, line_end)
        } else {
            match self.tile.level() {
                TileMaskLevel::Cm2Mask => {
                    self.tile.cm_range_clean(line_offset, line_end)
                        || matches!(
                            self.tile.cm_classify_nonclean(line_offset, line_end),
                            Some(false)
                        )
                }
                TileMaskLevel::Gfm4Mask => self
                    .tile
                    .gfm_range_flags(line_offset, line_end)
                    .is_some_and(|f| {
                        !f.gfm_extra
                            && !f.html_special
                            && (!f.inline_stop
                                || self
                                    .tile
                                    .gfm_only_intraword_underscore(line_offset, line_end))
                    }),
            }
        };

        let (found, kept) = if whole_clean {
            let mut kept = 0usize;
            let Some(found) = scan_leaf::for_each_table_row_cell(line, |lead, end, _esc| {
                if kept < columns {
                    let flags = if end == lead || !matches!(line[end - 1], b'\x0B' | b'\x0C') {
                        CELL_CLEAN
                    } else {
                        CELL_NO_GFM_INLINE
                    };
                    self.scratch.tables.cells.push(TapeTableCell {
                        start: (line_offset + lead) as u32,
                        end: (line_offset + end) as u32,
                        flags,
                    });
                    kept += 1;
                }
                true
            }) else {
                self.scratch.tables.cells.truncate(cell_start as usize);
                return false;
            };
            (found, kept)
        } else {
            let row_text = &self.src[line_offset..line_end];
            let mut kept = 0usize;
            let mut overflowed = false;
            let tile = &self.tile;
            let src_bytes = self.bytes;
            let tables = &mut self.scratch.tables;
            let Some(found) = scan_leaf::for_each_table_row_cell(line, |lead, end, escaped| {
                if kept < columns {
                    let clean_flags = if !escaped {
                        if let Some(cache) = row_cache {
                            cache.classify_cell(src_bytes, line_offset + lead, line_offset + end)
                        } else {
                            classify_table_cell_flags(
                                tile,
                                src_bytes,
                                line_offset + lead,
                                line_offset + end,
                            )
                        }
                    } else {
                        0
                    };
                    let sc = super::tape::ScannedCell {
                        start: lead,
                        end,
                        escaped,
                    };
                    if tables
                        .push_cell(row_text, Some(line_offset), sc, clean_flags)
                        .is_none()
                    {
                        overflowed = true;
                        return false;
                    }
                    kept += 1;
                }
                true
            }) else {
                self.scratch.tables.cells.truncate(cell_start as usize);
                if overflowed {
                    self.overflowed = true;
                    return true;
                }
                return false;
            };
            (found, kept)
        };

        let Ok(kept_u32) = u32::try_from(kept) else {
            self.overflowed = true;
            return true;
        };
        self.scratch.tables.rows.push(TapeTableRow {
            cell_start,
            cell_len: kept_u32,
        });
        let Some(next_rows) = self.scratch.tables.tables[table_idx as usize]
            .row_len
            .checked_add(1)
        else {
            self.overflowed = true;
            return true;
        };
        self.scratch.tables.tables[table_idx as usize].row_len = next_rows;
        if let FrameKind::Table {
            padded: p,
            bytes: b,
            ..
        } = &mut self.scratch.open[1].kind
        {
            *p = p.saturating_add(columns.saturating_sub(found));
            *b = b.saturating_add(line.len()).saturating_add(1);
        }
        self.scratch.open[1].last_line_blank = true;
        self.clear_blank_open(1);
        self.blank_open = Some(1);
        true
    }

    #[inline(never)]
    fn process_line_cursor(
        &mut self,
        cursor: &mut LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
        _next_start: usize,
    ) {
        self.thematic_dead = (0, 0);

        if self.blank_top_line(cursor) {
            return;
        }

        // Phase A: match open containers.
        match self.walk(cursor) {
            WalkResult::FenceClosed => return,
            WalkResult::FailedAt(depth) => {
                if self.deepest_is_paragraph()
                    && !cursor.blank_from_here()
                    && !self.block_start_matches(cursor, depth)
                {
                    cursor.skip_to_content();
                    self.append_paragraph_cursor(cursor, line_offset, line_end);
                    return;
                }
                self.close_from(depth);
                if self.overflowed {
                    return;
                }
            }
            WalkResult::Matched => {
                if self.take_text_line(cursor, line_offset, line_end) {
                    return;
                }
            }
        }

        // Phase B: open new blocks.
        let opened_target = self.open_new_blocks(cursor, line_offset, line_end);
        if self.overflowed {
            return;
        }

        // Phase C: add remaining text to deepest leaf block.
        let added_target = self.add_text(cursor, line_offset, line_end);
        if self.overflowed {
            return;
        }

        let target = added_target
            .or(opened_target)
            .unwrap_or(BlankTarget::TopOpen);
        let blank = cursor.blank_from_here();
        self.update_last_line_blank(target, blank);
        self.track_definitions(blank);
    }

    #[inline]
    fn blank_top_line(&mut self, cursor: &mut LineCursor<'_>) -> bool {
        match self.scratch.open.as_slice() {
            [_] => {}
            [_, frame] if matches!(frame.kind, FrameKind::Paragraph { .. }) => {}
            _ => return false,
        }
        if !cursor.blank_from_here() {
            return false;
        }
        self.close_from(1);
        self.update_last_line_blank(BlankTarget::TopOpen, true);
        self.track_definitions(true);
        true
    }

    #[inline]
    fn take_text_line(
        &mut self,
        cursor: &mut LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
    ) -> bool {
        let (pos, col) = cursor.find_nonspace();
        let Some(&first) = cursor.line().get(pos) else {
            return false;
        };
        #[cfg(feature = "native-gfm")]
        match self.scratch.open.last().unwrap().kind {
            FrameKind::Paragraph { visited: false, .. }
                if self.gfm_mask.contains(GfmMask::TABLES)
                    && matches!(first, b'|' | b':' | b'-' | 0x0b | 0x0c) =>
            {
                return false;
            }
            FrameKind::Item { .. }
                if self.gfm_mask.contains(GfmMask::TASKLIST) && first == b'[' =>
            {
                return false;
            }
            _ => {}
        }
        let indent = col - cursor.col();
        match self.scratch.open.last().unwrap().kind {
            FrameKind::Paragraph { .. } => {
                if indent < 4 && scan_leaf::may_start_block(first) {
                    return false;
                }
                cursor.skip_to_content();
                self.append_paragraph_cursor(cursor, line_offset, line_end);
            }
            FrameKind::Document | FrameKind::BlockQuote | FrameKind::Item { .. } => {
                if indent >= 4 || scan_leaf::may_start_block(first) {
                    return false;
                }
                cursor.skip_to_content();
                self.open_paragraph_cursor(cursor, line_offset, line_end);
            }
            _ => return false,
        }
        if self.blank_open.is_some() {
            self.update_last_line_blank(BlankTarget::TopOpen, false);
        }
        self.track_definitions(false);
        true
    }

    fn walk(&mut self, cursor: &mut LineCursor<'_>) -> WalkResult {
        let open_len = self.scratch.open.len();
        for depth in 0..open_len {
            #[cfg(feature = "native-gfm")]
            if let FrameKind::Table {
                padded,
                bytes,
                scanned_ptr,
                scanned_len,
                ..
            } = &mut self.scratch.open[depth].kind
            {
                let (pos, _) = cursor.find_nonspace();
                let line = &cursor.line()[pos..];
                if line.is_empty() || *padded > crate::native_gfm::padding_limit(*bytes) {
                    return WalkResult::FailedAt(depth);
                }
                if scan_leaf::scan_table_row_into(line, &mut self.scratch.tables.scan_cells)
                    .is_some()
                {
                    *scanned_ptr = line.as_ptr() as usize;
                    *scanned_len = line.len();
                    continue;
                }
                return WalkResult::FailedAt(depth);
            }
            if let FrameKind::List { blank_line, .. } = &mut self.scratch.open[depth].kind {
                if cursor.blank_from_here() {
                    let repeat = *blank_line && cursor.at_end();
                    *blank_line = true;
                    if repeat {
                        return WalkResult::Matched;
                    }
                } else {
                    *blank_line = false;
                }
                continue;
            }
            let matched = match self.scratch.open[depth].kind {
                FrameKind::Document => true,
                FrameKind::List { .. } => unreachable!("handled above"),
                FrameKind::BlockQuote => {
                    let (pos, col) = cursor.find_nonspace();
                    if col - cursor.col() > 3 {
                        false
                    } else if cursor.line().get(pos) == Some(&b'>') {
                        cursor.set_pos_col(pos, col);
                        cursor.bump();
                        if matches!(cursor.peek(), Some(b' ') | Some(b'\t')) {
                            cursor.advance_cols(1);
                        }
                        true
                    } else {
                        false
                    }
                }
                FrameKind::Item {
                    content_offset,
                    held,
                    child_count,
                    ..
                } => {
                    if cursor.blank_from_here() {
                        // A list item that began blank and holds no child
                        // (including any open child frame below it) cannot
                        // continue across a blank line.
                        if !held && child_count == 0 && depth + 1 == open_len {
                            false
                        } else {
                            let (_, col) = cursor.find_nonspace();
                            if col >= cursor.col() + content_offset {
                                cursor.advance_cols(content_offset);
                            } else {
                                cursor.skip_to_content();
                            }
                            true
                        }
                    } else {
                        let (_, col) = cursor.find_nonspace();
                        if col >= cursor.col() + content_offset {
                            cursor.advance_cols(content_offset);
                            true
                        } else {
                            false
                        }
                    }
                }
                FrameKind::Paragraph { .. } => !cursor.blank_from_here(),
                FrameKind::CodeBlock { fenced: false, .. } => {
                    let (_, col) = cursor.find_nonspace();
                    if col - cursor.col() >= 4 {
                        cursor.advance_cols(4);
                        true
                    } else if cursor.blank_from_here() {
                        cursor.skip_to_content();
                        true
                    } else {
                        false
                    }
                }
                FrameKind::CodeBlock {
                    fenced: true,
                    fence_char,
                    fence_len,
                    fence_offset,
                    ..
                } => {
                    if scan_leaf::fence_close(cursor, fence_char, fence_len) {
                        self.close_last();
                        return WalkResult::FenceClosed;
                    }
                    cursor.skip_up_to_cols(fence_offset);
                    true
                }
                FrameKind::HtmlBlock { kind } => {
                    if kind >= 6 {
                        !cursor.blank_from_here()
                    } else {
                        true
                    }
                }
                #[cfg(feature = "native-gfm")]
                FrameKind::Table { .. } => unreachable!("handled above"),
            };
            if !matched {
                return WalkResult::FailedAt(depth);
            }
        }
        WalkResult::Matched
    }

    #[inline(always)]
    fn deepest_is_paragraph(&self) -> bool {
        matches!(
            self.scratch.open.last().unwrap().kind,
            FrameKind::Paragraph { .. }
        )
    }

    #[inline(always)]
    fn deepest_is_code_or_html(&self) -> bool {
        matches!(
            self.scratch.open.last().unwrap().kind,
            FrameKind::CodeBlock { .. } | FrameKind::HtmlBlock { .. }
        )
    }

    #[inline(always)]
    fn may_open_container(&self, frames: usize) -> bool {
        let count = frames
            .checked_sub(1)
            .map_or(0, |last| self.scratch.open[last].containers as usize);
        self.max_nesting.is_none_or(|limit| count < limit)
    }

    fn block_start_matches(&mut self, cursor: &mut LineCursor<'_>, frames: usize) -> bool {
        let (pos, col) = cursor.find_nonspace();
        let line = cursor.line();
        if pos >= line.len() {
            return false;
        }
        if col - cursor.col() >= 4 || !scan_leaf::may_start_block(line[pos]) {
            return false;
        }
        let container_fits = self.may_open_container(frames);
        (container_fits && line[pos] == b'>')
            || scan_leaf::atx_heading(line, pos).is_some()
            || scan_leaf::fence_start(line, pos).is_some()
            || scan_leaf::html_block_start(line, pos, false).is_some()
            || scan_leaf::thematic_break(line, pos, &mut self.thematic_dead)
            || (container_fits && self.item_start(line, pos, false).is_some())
    }

    #[inline]
    fn item_start(&self, line: &[u8], pos: usize, para_open: bool) -> Option<ListMarker> {
        let marker = scan_leaf::list_marker(line, pos)?;
        if !scan_leaf::marker_followed_by_space(line, pos, marker.width) {
            return None;
        }
        if para_open {
            let after = pos + marker.width;
            let blank_after = line[after..].iter().all(|&b| b == b' ' || b == b'\t');
            if blank_after || (marker.ordered && marker.start != 1) {
                return None;
            }
        }
        Some(marker)
    }

    #[inline(never)]
    fn open_new_blocks(
        &mut self,
        cursor: &mut LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
    ) -> Option<BlankTarget> {
        let mut opened: Option<BlankTarget> = None;
        let mut maybe_lazy = self.deepest_is_paragraph();
        'line: loop {
            if self.deepest_is_code_or_html() || self.overflowed {
                break;
            }
            let (pos, col) = cursor.find_nonspace();
            if pos >= cursor.line().len() {
                break;
            }
            let indent = col - cursor.col();
            'starts: {
                let first = cursor.line()[pos];
                if indent >= 4 || !scan_leaf::may_start_block(first) {
                    break 'starts;
                }
                let scan_is_para = self.deepest_is_paragraph();

                // Block quote.
                if first == b'>' && self.may_open_container(self.scratch.open.len()) {
                    self.close_until_can_contain();
                    self.open_block_quote();
                    cursor.set_pos_col(pos, col);
                    cursor.bump();
                    if matches!(cursor.peek(), Some(b' ') | Some(b'\t')) {
                        cursor.advance_cols(1);
                    }
                    opened = Some(BlankTarget::TopOpen);
                    maybe_lazy = false;
                    continue 'line;
                }

                // ATX heading.
                if let Some((level, content_pos, content_len)) =
                    scan_leaf::atx_heading(cursor.line(), pos)
                {
                    self.close_until_can_contain();
                    self.emit_atx_heading(
                        level,
                        &cursor.line()[content_pos..content_pos + content_len],
                        content_pos,
                        line_offset,
                    );
                    cursor.bump_all();
                    return Some(BlankTarget::Closed {
                        can_be_blank: false,
                    });
                }

                // Fenced code block.
                if let Some(fence) = scan_leaf::fence_start(cursor.line(), pos) {
                    self.close_until_can_contain();
                    cursor.set_pos_col(pos, col);
                    cursor.bump_n(fence.len);
                    self.open_fenced_code(fence, indent, cursor, line_offset, line_end);
                    cursor.bump_all();
                    return Some(BlankTarget::TopOpen);
                }

                // HTML block.
                if let Some(kind) = scan_leaf::html_block_start(cursor.line(), pos, !scan_is_para) {
                    self.close_until_can_contain();
                    self.open_html_block(kind);
                    return Some(BlankTarget::TopOpen);
                }

                // Setext heading.
                if scan_is_para {
                    if let Some(level) = scan_leaf::setext_underline(cursor.line(), pos) {
                        match self.setext_heading_or_defs(level) {
                            SetextOutcome::Converted => {
                                cursor.bump_all();
                                return Some(BlankTarget::Closed {
                                    can_be_blank: false,
                                });
                            }
                            SetextOutcome::Dissolved | SetextOutcome::NotSetext => {}
                        }
                    }
                }

                // Thematic break.
                if scan_leaf::thematic_break(cursor.line(), pos, &mut self.thematic_dead) {
                    self.close_until_can_contain();
                    self.record_child_added_to_item();
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::ThematicBreak,
                        flags: 0,
                        aux: 0,
                        start: 0,
                        end: 0,
                        extra: 0,
                    });
                    cursor.bump_all();
                    return Some(BlankTarget::Closed {
                        can_be_blank: false,
                    });
                }

                // List item.
                if self.may_open_container(self.scratch.open.len()) {
                    if let Some(marker) = self.item_start(cursor.line(), pos, scan_is_para) {
                        cursor.set_pos_col(pos, col);
                        self.open_list_item(marker, cursor, indent);
                        opened = Some(BlankTarget::TopOpen);
                        maybe_lazy = false;
                        continue 'line;
                    }
                }
            }

            // Indented code block.
            if !maybe_lazy && !cursor.blank_from_here() && indent >= 4 {
                self.close_until_can_contain();
                self.open_indented_code();
                cursor.advance_cols(4);
                return Some(BlankTarget::TopOpen);
            }

            // Native GFM tables & tasklists.
            #[cfg(feature = "native-gfm")]
            if self
                .gfm_mask
                .intersects(GfmMask::TABLES.union(GfmMask::TASKLIST))
                && indent < 4
            {
                match self.native_gfm_starts(cursor, line_offset, indent, pos) {
                    NativeStart::Opened => {
                        opened = Some(BlankTarget::TopOpen);
                        maybe_lazy = false;
                        continue 'line;
                    }
                    NativeStart::Consumed => break,
                    NativeStart::None => {}
                }
            }

            break;
        }
        opened
    }

    #[cfg(feature = "native-gfm")]
    fn native_gfm_starts(
        &mut self,
        cursor: &mut LineCursor<'_>,
        line_offset: usize,
        indent: usize,
        pos: usize,
    ) -> NativeStart {
        let line = &cursor.line()[pos..];
        match self.scratch.open.last().unwrap().kind {
            FrameKind::Paragraph { visited: false, .. }
                if self.gfm_mask.contains(GfmMask::TABLES)
                    && matches!(line[0], b'|' | b':' | b'-' | 0x0b | 0x0c) =>
            {
                if self.try_native_table_header(cursor, line) {
                    return NativeStart::Opened;
                }
            }
            FrameKind::Table { .. } => {
                if self.try_native_table_row(cursor, line, line_offset, pos) {
                    return NativeStart::Opened;
                }
            }
            FrameKind::Item {
                open_op_idx,
                held: false,
                child_count: 0,
                ..
            } if self.gfm_mask.contains(GfmMask::TASKLIST) && indent == 0 && line[0] == b'[' => {
                let start_line = self.scratch.open.last().unwrap().start_line;
                if start_line == self.line_number
                    && (self.scratch.tape[open_op_idx as usize].flags & ITEM_TASK_MASK) == 0
                    && crate::native_gfm::scan_tasklist(cursor.line())
                {
                    let checked = crate::native_gfm::tasklist_checked(cursor.line());
                    self.scratch.tape[open_op_idx as usize].flags |= if checked { 2 } else { 1 };
                    cursor.bump_n(3);
                    return NativeStart::Consumed;
                }
            }
            _ => {}
        }
        NativeStart::None
    }

    /// Computes `CELL_CLEAN` / `CELL_HTML_ESC_ONLY` / `CELL_NO_GFM_INLINE` for
    /// a borrowed table cell `[abs_start, abs_end)` using Stage-1 tile masks.
    #[cfg(feature = "native-gfm")]
    #[inline]
    fn table_cell_clean_flags(&self, abs_start: usize, abs_end: usize) -> u8 {
        classify_table_cell_flags(&self.tile, self.bytes, abs_start, abs_end)
    }

    #[cfg(feature = "native-gfm")]
    #[inline(never)]
    fn try_native_table_header(&mut self, cursor: &mut LineCursor<'_>, line: &[u8]) -> bool {
        if !crate::native_gfm::scan_delimiter_row(line) {
            return false;
        }
        if scan_leaf::scan_table_row_into(line, &mut self.scratch.tables.delim_cells).is_none() {
            return false;
        }
        if let FrameKind::Paragraph {
            visited,
            empty: true,
        } = &mut self.scratch.open.last_mut().unwrap().kind
        {
            // A paragraph dissolved by leading link reference definitions has
            // empty text, so header scanning fails and marks the paragraph
            // visited, preventing later lines from starting a table
            // (matching `parser/mod.rs` and `CanonicalTables::try_header`).
            *visited = true;
            return false;
        }
        let delim_cols = self.scratch.tables.delim_cells.len();

        // Gather the open paragraph text (zero-copy when contiguous).
        let (para_src_base, para_len) = if self.leaf.contiguous {
            let s = self.leaf.contig_start as usize;
            let e = self.leaf.contig_end as usize;
            let para_bytes = &self.bytes[s..e];
            let Some(pre_len) =
                scan_leaf::scan_table_row_into(para_bytes, &mut self.scratch.tables.scan_cells)
            else {
                if let FrameKind::Paragraph { visited, .. } =
                    &mut self.scratch.open.last_mut().unwrap().kind
                {
                    *visited = true;
                }
                return false;
            };
            if self.scratch.tables.scan_cells.len() != delim_cols {
                if let FrameKind::Paragraph { visited, .. } =
                    &mut self.scratch.open.last_mut().unwrap().kind
                {
                    *visited = true;
                }
                return false;
            }
            (Some(s), (pre_len, e - s))
        } else {
            self.join_active_leaf_into_def_join();
            let para_bytes = self.scratch.def_join.as_bytes();
            let Some(pre_len) =
                scan_leaf::scan_table_row_into(para_bytes, &mut self.scratch.tables.scan_cells)
            else {
                if let FrameKind::Paragraph { visited, .. } =
                    &mut self.scratch.open.last_mut().unwrap().kind
                {
                    *visited = true;
                }
                return false;
            };
            if self.scratch.tables.scan_cells.len() != delim_cols {
                if let FrameKind::Paragraph { visited, .. } =
                    &mut self.scratch.open.last_mut().unwrap().kind
                {
                    *visited = true;
                }
                return false;
            }
            (None, (pre_len, para_bytes.len()))
        };

        let (mut pre_len, total_para_len) = para_len;
        let para_text: &str = match para_src_base {
            Some(s) => &self.src[s..s + total_para_len],
            None => &self.scratch.def_join,
        };
        while pre_len < para_text.len() && !para_text.is_char_boundary(pre_len) {
            pre_len += 1;
        }
        if pre_len > para_text.len() {
            pre_len = 0;
        }
        let header_bytes_len = para_text[pre_len..]
            .trim_end_matches(['\n', '\r'])
            .len()
            .saturating_add(line.len())
            .saturating_add(2);

        // Pop the paragraph frame; we replace it with `FrameKind::Table`.
        let para_frame = self.scratch.open.pop().expect("paragraph frame open");
        let _ = para_frame;

        // Emit any preceding paragraph before the table, with `\|` unescaped
        // and trimmed (reusing `label_buf` with zero temp allocation).
        if pre_len > 0 {
            let mut tmp = std::mem::take(&mut self.scratch.label_buf);
            tmp.clear();
            {
                let pre_raw = match para_src_base {
                    Some(s) => &self.src[s..s + pre_len],
                    None => &self.scratch.def_join[..pre_len],
                };
                crate::native_gfm::unescape_pipes_into(pre_raw, &mut tmp);
            }
            let trimmed = tmp.trim();
            if !trimmed.is_empty() {
                let Some((rstart, rend)) = self.scratch.push_rebuilt(trimmed) else {
                    self.scratch.label_buf = tmp;
                    self.overflowed = true;
                    return false;
                };
                let Some(sl_idx) = self.scratch.push_line_slice(rstart, rend, true) else {
                    self.scratch.label_buf = tmp;
                    self.overflowed = true;
                    return false;
                };
                self.record_child_added_to_item();
                self.scratch.tape.push(BlockOp {
                    tag: OpTag::Paragraph,
                    flags: OP_FRAGMENTED,
                    aux: 0,
                    start: sl_idx,
                    end: 1,
                    extra: 0,
                });
            }
            self.scratch.label_buf = tmp;
        }

        let Some(align_start) = self.scratch.tables.push_aligns_from_delim(line) else {
            self.overflowed = true;
            return false;
        };
        let Ok(cell_start) = u32::try_from(self.scratch.tables.cells.len()) else {
            self.overflowed = true;
            return false;
        };
        let header_count = self.scratch.tables.scan_cells.len();
        for idx in 0..header_count {
            let cell = self.scratch.tables.scan_cells[idx];
            let clean_flags = match para_src_base {
                Some(base) if !cell.escaped => {
                    self.table_cell_clean_flags(base + cell.start, base + cell.end)
                }
                _ => 0,
            };
            let ok = match para_src_base {
                Some(base) => {
                    let row_str = &self.src[base..base + total_para_len];
                    self.scratch
                        .tables
                        .push_cell(row_str, Some(base), cell, clean_flags)
                }
                None => {
                    let slice = &self.scratch.def_join[cell.start..cell.end];
                    let cell_local = super::tape::ScannedCell {
                        start: 0,
                        end: slice.len(),
                        escaped: cell.escaped,
                    };
                    self.scratch.tables.push_cell(slice, None, cell_local, 0)
                }
            };
            if ok.is_none() {
                self.overflowed = true;
                return false;
            }
        }
        let Ok(row_start) = u32::try_from(self.scratch.tables.rows.len()) else {
            self.overflowed = true;
            return false;
        };
        let Ok(cell_len_u32) = u32::try_from(header_count) else {
            self.overflowed = true;
            return false;
        };
        self.scratch.tables.rows.push(TapeTableRow {
            cell_start,
            cell_len: cell_len_u32,
        });
        let Ok(table_idx) = u32::try_from(self.scratch.tables.tables.len()) else {
            self.overflowed = true;
            return false;
        };
        let Ok(cols_u32) = u32::try_from(delim_cols) else {
            self.overflowed = true;
            return false;
        };
        self.scratch.tables.tables.push(TapeTable {
            align_start,
            columns: cols_u32,
            row_start,
            row_len: 1,
        });
        self.record_child_added_to_item();
        self.scratch.tape.push(BlockOp {
            tag: OpTag::Table,
            flags: 0,
            aux: 0,
            start: table_idx,
            end: 0,
            extra: 0,
        });
        self.push_frame(FrameKind::Table {
            table_idx,
            columns: delim_cols,
            padded: 0,
            bytes: header_bytes_len,
            scanned_ptr: 0,
            scanned_len: 0,
        });
        cursor.bump_all();
        true
    }

    #[cfg(feature = "native-gfm")]
    #[inline(never)]
    fn try_native_table_row(
        &mut self,
        cursor: &mut LineCursor<'_>,
        line: &[u8],
        line_offset: usize,
        pos: usize,
    ) -> bool {
        let key = (line.as_ptr() as usize, line.len());
        let (table_idx, columns, scanned_matches) = {
            let frame = self.scratch.open.last_mut().unwrap();
            let FrameKind::Table {
                table_idx,
                columns,
                scanned_ptr,
                scanned_len,
                ..
            } = &mut frame.kind
            else {
                return false;
            };
            let matches = (*scanned_ptr, *scanned_len) == key;
            *scanned_ptr = 0;
            *scanned_len = 0;
            (*table_idx, *columns, matches)
        };
        if !scanned_matches
            && scan_leaf::scan_table_row_into(line, &mut self.scratch.tables.scan_cells).is_none()
        {
            return false;
        }
        let found = self.scratch.tables.scan_cells.len();
        let kept = found.min(columns);
        let Ok(cell_start) = u32::try_from(self.scratch.tables.cells.len()) else {
            self.overflowed = true;
            return false;
        };
        let src_base = self.line_is_src.then_some(line_offset + pos);
        let copied;
        let row_text: &str = match src_base {
            Some(base) => &self.src[base..base + line.len()],
            None => {
                copied = match std::str::from_utf8(line) {
                    Ok(s) => std::borrow::Cow::Borrowed(s),
                    Err(_) => String::from_utf8_lossy(line),
                };
                &copied
            }
        };
        for idx in 0..kept {
            let cell = self.scratch.tables.scan_cells[idx];
            let clean_flags = match src_base {
                Some(base) if !cell.escaped => {
                    self.table_cell_clean_flags(base + cell.start, base + cell.end)
                }
                _ => 0,
            };
            if self
                .scratch
                .tables
                .push_cell(row_text, src_base, cell, clean_flags)
                .is_none()
            {
                self.overflowed = true;
                return false;
            }
        }
        let Ok(kept_u32) = u32::try_from(kept) else {
            self.overflowed = true;
            return false;
        };
        self.scratch.tables.rows.push(TapeTableRow {
            cell_start,
            cell_len: kept_u32,
        });
        let Some(next_rows) = self.scratch.tables.tables[table_idx as usize]
            .row_len
            .checked_add(1)
        else {
            self.overflowed = true;
            return false;
        };
        self.scratch.tables.tables[table_idx as usize].row_len = next_rows;
        if let FrameKind::Table { padded, bytes, .. } =
            &mut self.scratch.open.last_mut().unwrap().kind
        {
            *padded = padded.saturating_add(columns.saturating_sub(found));
            *bytes = bytes.saturating_add(line.len()).saturating_add(1);
        }
        cursor.bump_all();
        true
    }

    fn add_text(
        &mut self,
        cursor: &mut LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
    ) -> Option<BlankTarget> {
        match self.scratch.open.last().unwrap().kind {
            FrameKind::Paragraph { .. } => {
                cursor.skip_to_content();
                self.append_paragraph_cursor(cursor, line_offset, line_end);
                Some(BlankTarget::TopOpen)
            }
            #[cfg(feature = "native-gfm")]
            FrameKind::Table { .. } => {
                cursor.bump_all();
                Some(BlankTarget::TopOpen)
            }
            FrameKind::CodeBlock { fenced, .. } => {
                if !fenced || self.scratch.open.last().unwrap().start_line != self.line_number {
                    self.append_code_rest(fenced, cursor, line_offset, line_end);
                }
                Some(BlankTarget::TopOpen)
            }
            FrameKind::HtmlBlock { kind } => {
                self.append_html_rest(cursor, line_offset, line_end);
                if scan_leaf::html_block_end(kind, &cursor.line()[cursor.pos()..]) {
                    self.close_last();
                    Some(BlankTarget::Closed {
                        can_be_blank: kind >= 6,
                    })
                } else {
                    Some(BlankTarget::TopOpen)
                }
            }
            _ => {
                if cursor.blank_from_here() {
                    None
                } else {
                    cursor.skip_to_content();
                    self.close_until_can_contain();
                    self.open_paragraph_cursor(cursor, line_offset, line_end);
                    Some(BlankTarget::TopOpen)
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Block opening helpers
    // -----------------------------------------------------------------------

    #[inline]
    fn push_frame(&mut self, kind: FrameKind) {
        let is_container = matches!(kind, FrameKind::BlockQuote | FrameKind::Item { .. });
        let prev = self.scratch.open.last().map_or(0, |f| f.containers);
        self.scratch.open.push(OpenFrame {
            kind,
            containers: prev + u32::from(is_container),
            start_line: self.line_number,
            last_line_blank: false,
        });
    }

    /// Consumes any pending `DefinitionTail` on the deepest open `Item` as
    /// soon as that item gains its next direct child (including an uncommitted
    /// paragraph that may later dissolve, matching `parser/mod.rs` and
    /// decision 0071).
    #[inline]
    fn consume_definition_gap_for_current_item(&mut self) {
        let Some(tail) = self.definition_tail else {
            return;
        };
        let top = self.scratch.open.len() - 1;
        if tail.depth == top {
            if let FrameKind::Item {
                open_op_idx, loose, ..
            } = &mut self.scratch.open[top].kind
            {
                if *open_op_idx == tail.item_op_idx {
                    self.definition_tail = None;
                    if tail.blank {
                        *loose = true;
                    }
                }
            }
        }
    }

    /// Notes that a non-dissolving child block has been added to the current
    /// parent container. When the parent is an `Item`, if a previous child
    /// ended with a blank line, the item becomes loose.
    #[inline]
    fn record_child_added_to_item(&mut self) {
        self.consume_definition_gap_for_current_item();
        if let Some(OpenFrame {
            kind:
                FrameKind::Item {
                    held,
                    child_count,
                    last_child_ends_blank,
                    loose,
                    ..
                },
            ..
        }) = self.scratch.open.last_mut()
        {
            if *child_count > 0 && *last_child_ends_blank {
                *loose = true;
            }
            *child_count += 1;
            *last_child_ends_blank = false;
            *held = true;
        }
    }

    fn close_until_can_contain(&mut self) {
        while !matches!(
            self.scratch.open.last().unwrap().kind,
            FrameKind::Document | FrameKind::BlockQuote | FrameKind::Item { .. }
        ) {
            self.close_last();
            if self.overflowed {
                return;
            }
        }
    }

    fn close_from(&mut self, depth: usize) {
        while self.scratch.open.len() > depth.max(1) {
            self.close_last();
            if self.overflowed {
                return;
            }
        }
    }

    fn open_block_quote(&mut self) {
        self.record_child_added_to_item();
        self.scratch.tape.push(BlockOp {
            tag: OpTag::OpenQuote,
            flags: 0,
            aux: 0,
            start: 0,
            end: 0,
            extra: 0,
        });
        self.push_frame(FrameKind::BlockQuote);
    }

    fn open_list_item(&mut self, marker: ListMarker, cursor: &mut LineCursor<'_>, indent: usize) {
        cursor.bump_n(marker.width);
        let after_marker = *cursor;
        let save_col = cursor.col();
        let mut padding = 0usize;
        while cursor.col() - save_col <= 5 && matches!(cursor.peek(), Some(b' ') | Some(b'\t')) {
            cursor.advance_cols(1);
            padding += 1;
        }
        if !(1..5).contains(&padding) || cursor.blank_from_here() {
            *cursor = after_marker;
            if padding > 0 {
                cursor.advance_cols(1);
            }
            padding = 1;
        }

        let same_type = match self.scratch.open.last().unwrap().kind {
            FrameKind::List {
                ordered, marker: m, ..
            } => ordered == marker.ordered && m == marker.char,
            _ => false,
        };
        if !same_type {
            self.close_until_can_contain();
            if self.overflowed {
                return;
            }
            self.record_child_added_to_item();
            let Ok(open_op_idx) = u32::try_from(self.scratch.tape.len()) else {
                self.overflowed = true;
                return;
            };
            let mut flags = if marker.ordered { LIST_ORDERED } else { 0 };
            let extra = if let Ok(s32) = u32::try_from(marker.start) {
                s32
            } else {
                let Ok(idx) = u32::try_from(self.scratch.list_starts_u64.len()) else {
                    self.overflowed = true;
                    return;
                };
                self.scratch.list_starts_u64.push(marker.start);
                flags |= LIST_START_OVERFLOW;
                idx
            };
            self.scratch.tape.push(BlockOp {
                tag: OpTag::OpenList,
                flags,
                aux: 0,
                start: 0,
                end: 0,
                extra,
            });
            self.push_frame(FrameKind::List {
                open_op_idx,
                ordered: marker.ordered,
                marker: marker.char,
                blank_line: false,
                item_count: 0,
                tight: true,
                prev_item_ends_blank: false,
            });
        }

        // Update the enclosing list before pushing the new item.
        if let FrameKind::List {
            item_count,
            tight,
            prev_item_ends_blank,
            ..
        } = &mut self.scratch.open.last_mut().unwrap().kind
        {
            if *item_count > 0 && *prev_item_ends_blank {
                *tight = false;
            }
            *item_count += 1;
            *prev_item_ends_blank = false;
        }

        let Ok(item_op_idx) = u32::try_from(self.scratch.tape.len()) else {
            self.overflowed = true;
            return;
        };
        self.scratch.tape.push(BlockOp {
            tag: OpTag::OpenItem,
            flags: 0,
            aux: 0,
            start: 0,
            end: 0,
            extra: 0,
        });
        self.push_frame(FrameKind::Item {
            open_op_idx: item_op_idx,
            content_offset: indent + marker.width + padding,
            held: false,
            child_count: 0,
            last_child_ends_blank: false,
            loose: false,
        });
    }

    fn emit_atx_heading(
        &mut self,
        level: u8,
        content: &[u8],
        content_pos: usize,
        line_offset: usize,
    ) {
        self.record_child_added_to_item();
        if self.line_is_src {
            let start = line_offset + content_pos;
            let end = start + content.len();
            let flags = self.classify_single_line_leaf(start, end);
            self.scratch.tape.push(BlockOp {
                tag: OpTag::Heading,
                flags,
                aux: u16::from(level),
                start: start as u32,
                end: end as u32,
                extra: 0,
            });
        } else {
            let text = String::from_utf8_lossy(content);
            let Some((rstart, rend)) = self.scratch.push_rebuilt(&text) else {
                self.overflowed = true;
                return;
            };
            let Some(sl_idx) = self.scratch.push_line_slice(rstart, rend, true) else {
                self.overflowed = true;
                return;
            };
            self.scratch.tape.push(BlockOp {
                tag: OpTag::Heading,
                flags: OP_FRAGMENTED,
                aux: u16::from(level),
                start: sl_idx,
                end: 1,
                extra: 0,
            });
        }
    }

    #[inline(never)]
    fn open_fenced_code(
        &mut self,
        fence: scan_leaf::FenceStart,
        fence_offset: usize,
        cursor: &LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
    ) {
        self.record_child_added_to_item();
        let info_idx = if cursor.at_end() {
            NO_INFO
        } else {
            let slice = if self.line_is_src && cursor.rest_is_slice() {
                let start = (line_offset + cursor.pos()) as u32;
                let end = line_end as u32;
                InfoSlice {
                    start,
                    end,
                    in_rebuilt: false,
                }
            } else {
                let Some((rstart, rend)) = cursor.push_rest_into(&mut self.scratch.rebuilt_buf)
                else {
                    self.overflowed = true;
                    return;
                };
                InfoSlice {
                    start: rstart,
                    end: rend,
                    in_rebuilt: true,
                }
            };
            let Ok(idx) = u32::try_from(self.scratch.info_slices.len()) else {
                self.overflowed = true;
                return;
            };
            self.scratch.info_slices.push(slice);
            idx
        };
        self.leaf.reset();
        self.push_frame(FrameKind::CodeBlock {
            fenced: true,
            fence_char: fence.ch,
            fence_len: fence.len,
            fence_offset,
            info_idx,
        });
    }

    #[inline(never)]
    fn open_indented_code(&mut self) {
        self.record_child_added_to_item();
        self.leaf.reset();
        // Indented code blocks always use `line_slices` (1 per line) so
        // trailing blank lines trim cleanly in O(trailing blanks).
        self.leaf.contiguous = false;
        let Ok(slice_start) = u32::try_from(self.scratch.line_slices.len()) else {
            self.overflowed = true;
            return;
        };
        self.leaf.slice_start = slice_start;
        self.push_frame(FrameKind::CodeBlock {
            fenced: false,
            fence_char: 0,
            fence_len: 0,
            fence_offset: 0,
            info_idx: NO_INFO,
        });
    }

    #[inline(never)]
    fn open_html_block(&mut self, kind: u8) {
        self.record_child_added_to_item();
        self.leaf.reset();
        self.push_frame(FrameKind::HtmlBlock { kind });
    }

    // -----------------------------------------------------------------------
    // Leaf line accumulation & Stage-1 cleanliness classification
    // -----------------------------------------------------------------------

    /// Classifies a single-line leaf `[start, end)` (already trimmed of
    /// trailing whitespace) using Stage-1 tile masks.
    #[inline]
    fn classify_single_line_leaf(&self, start: usize, end: usize) -> u8 {
        if start == end {
            return LEAF_CLEAN;
        }
        if self.tile.level() == TileMaskLevel::Cm2Mask {
            if self.tile.cm_range_clean(start, end) {
                return LEAF_CLEAN;
            }
            return match self.tile.cm_classify_nonclean(start, end) {
                Some(false) => LEAF_CLEAN,
                Some(true) => LEAF_HTML_ESC_ONLY,
                None => 0,
            };
        }
        let Some(flags) = self.tile.gfm_range_flags(start, end) else {
            return 0;
        };
        if flags.gfm_extra {
            return 0;
        }
        if !flags.inline_stop {
            return if flags.html_special {
                LEAF_HTML_ESC_ONLY
            } else {
                LEAF_CLEAN
            };
        }
        if !flags.html_special && self.tile.gfm_only_intraword_underscore(start, end) {
            return LEAF_CLEAN;
        }
        #[cfg(feature = "native-gfm")]
        if !flags.html_special || !self.bytes[start..end].contains(&b'&') {
            return LEAF_NO_GFM_INLINE;
        }
        0
    }

    /// Updates `self.leaf.can_be_clean` / `has_html_special` / `has_gfm_inline`
    /// for a paragraph line `[from, to)` from `src`.
    #[inline(always)]
    fn accumulate_para_line_masks(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        if self.tile.level() == TileMaskLevel::Cm2Mask {
            if !self.leaf.can_be_clean {
                return;
            }
            if self.tile.cm_range_clean(from, to) {
                return;
            }
            let mut trim_end = to;
            while trim_end > from && matches!(self.bytes[trim_end - 1], b' ' | b'\t') {
                trim_end -= 1;
            }
            match self.tile.cm_classify_nonclean(from, trim_end) {
                Some(saw_html) => self.leaf.has_html_special |= saw_html,
                None => self.leaf.can_be_clean = false,
            }
        } else {
            #[cfg(feature = "native-gfm")]
            {
                if !self.leaf.can_be_clean && self.leaf.has_gfm_inline {
                    return;
                }
                let Some(flags) = self.tile.gfm_range_flags(from, to) else {
                    self.leaf.can_be_clean = false;
                    self.leaf.has_gfm_inline = true;
                    return;
                };
                if flags.gfm_extra {
                    self.leaf.can_be_clean = false;
                    self.leaf.has_gfm_inline = true;
                    return;
                }
                if flags.html_special && self.bytes[from..to].contains(&b'&') {
                    self.leaf.has_gfm_inline = true;
                }
                if !self.leaf.can_be_clean {
                    return;
                }
                if !flags.inline_stop {
                    self.leaf.has_html_special |= flags.html_special;
                    return;
                }
                if flags.html_special {
                    self.leaf.can_be_clean = false;
                    return;
                }
                let mut trim_end = to;
                while trim_end > from && matches!(self.bytes[trim_end - 1], b' ' | b'\t') {
                    trim_end -= 1;
                }
                if !self.tile.gfm_only_intraword_underscore(from, trim_end) {
                    self.leaf.can_be_clean = false;
                }
            }
        }
    }

    #[inline(always)]
    fn open_paragraph_src(&mut self, from: usize, to: usize) {
        self.consume_definition_gap_for_current_item();
        // Note: if parent is an Item and had a blank line after its prior
        // child, opening a paragraph marks the item loose whether the
        // paragraph later commits or dissolves as link definitions!
        if let Some(OpenFrame {
            kind:
                FrameKind::Item {
                    child_count,
                    last_child_ends_blank,
                    loose,
                    ..
                },
            ..
        }) = self.scratch.open.last_mut()
        {
            if *child_count > 0 && *last_child_ends_blank {
                *loose = true;
            }
        }
        self.leaf.reset();
        self.push_frame(FrameKind::Paragraph {
            visited: false,
            empty: false,
        });
        self.append_paragraph_src(from, to);
    }

    #[inline(always)]
    fn append_paragraph_src(&mut self, from: usize, to: usize) {
        if self.leaf.line_count == 0 {
            self.leaf.contiguous = true;
            self.leaf.contig_start = from as u32;
            self.leaf.contig_end = to as u32;
            self.leaf.line_count = 1;
        } else {
            if self.leaf.last_line_end_byte <= b' ' {
                self.leaf.can_be_clean = false;
            }
            if self.leaf.contiguous
                && from == self.leaf.contig_end as usize + 1
                && self.bytes[self.leaf.contig_end as usize] == b'\n'
            {
                self.leaf.contig_end = to as u32;
            } else {
                if self.leaf.contiguous {
                    let Some(idx) = self.scratch.push_line_slice(
                        self.leaf.contig_start,
                        self.leaf.contig_end,
                        false,
                    ) else {
                        self.overflowed = true;
                        return;
                    };
                    self.leaf.contiguous = false;
                    self.leaf.slice_start = idx;
                    self.leaf.slice_count = 1;
                }
                if self
                    .scratch
                    .push_line_slice(from as u32, to as u32, false)
                    .is_none()
                {
                    self.overflowed = true;
                    return;
                }
                self.leaf.slice_count += 1;
            }
            self.leaf.line_count += 1;
        }
        self.leaf.last_line_end_byte = if to > from { self.bytes[to - 1] } else { 0 };
        self.accumulate_para_line_masks(from, to);
    }

    fn open_paragraph_cursor(
        &mut self,
        cursor: &LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
    ) {
        if self.line_is_src {
            let from = line_offset + cursor.pos();
            self.open_paragraph_src(from, line_end);
            return;
        }
        self.consume_definition_gap_for_current_item();
        if let Some(OpenFrame {
            kind:
                FrameKind::Item {
                    child_count,
                    last_child_ends_blank,
                    loose,
                    ..
                },
            ..
        }) = self.scratch.open.last_mut()
        {
            if *child_count > 0 && *last_child_ends_blank {
                *loose = true;
            }
        }
        self.leaf.reset();
        self.push_frame(FrameKind::Paragraph {
            visited: false,
            empty: false,
        });
        self.append_paragraph_cursor(cursor, line_offset, line_end);
    }

    fn append_paragraph_cursor(
        &mut self,
        cursor: &LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
    ) {
        if let FrameKind::Paragraph { empty, .. } = &mut self.scratch.open.last_mut().unwrap().kind
        {
            if *empty {
                *empty = false;
                self.leaf.reset();
            }
        }
        if self.line_is_src {
            let from = line_offset + cursor.pos();
            self.append_paragraph_src(from, line_end);
            return;
        }
        // Rebuilt (NUL-containing) line.
        self.leaf.can_be_clean = false;
        #[cfg(feature = "native-gfm")]
        {
            self.leaf.has_gfm_inline = true;
        }
        let Some((rstart, rend)) = cursor.push_rest_into(&mut self.scratch.rebuilt_buf) else {
            self.overflowed = true;
            return;
        };
        if self.leaf.line_count == 0 {
            let Some(idx) = self.scratch.push_line_slice(rstart, rend, true) else {
                self.overflowed = true;
                return;
            };
            self.leaf.contiguous = false;
            self.leaf.slice_start = idx;
            self.leaf.slice_count = 1;
            self.leaf.line_count = 1;
        } else {
            if self.leaf.contiguous {
                let Some(idx) = self.scratch.push_line_slice(
                    self.leaf.contig_start,
                    self.leaf.contig_end,
                    false,
                ) else {
                    self.overflowed = true;
                    return;
                };
                self.leaf.contiguous = false;
                self.leaf.slice_start = idx;
                self.leaf.slice_count = 1;
            }
            if self.scratch.push_line_slice(rstart, rend, true).is_none() {
                self.overflowed = true;
                return;
            }
            self.leaf.slice_count += 1;
            self.leaf.line_count += 1;
        }
        self.leaf.last_line_end_byte = 0;
    }

    /// Appends the cursor's remaining line to the open `CodeBlock`.
    fn append_code_rest(
        &mut self,
        fenced: bool,
        cursor: &LineCursor<'_>,
        line_offset: usize,
        line_end: usize,
    ) {
        let can_borrow = self.line_is_src && cursor.rest_is_slice();
        if fenced && can_borrow {
            let from = line_offset + cursor.pos();
            let has_lf = self.bytes.get(line_end) == Some(&b'\n');
            if self.leaf.line_count == 0 && has_lf {
                self.leaf.contiguous = true;
                self.leaf.contig_start = from as u32;
                self.leaf.contig_end = (line_end + 1) as u32;
                self.leaf.line_count = 1;
                return;
            }
            if self.leaf.contiguous
                && self.leaf.line_count > 0
                && has_lf
                && from == self.leaf.contig_end as usize
            {
                self.leaf.contig_end = (line_end + 1) as u32;
                self.leaf.line_count += 1;
                return;
            }
            self.spill_lf_terminated_leaf();
            if self.overflowed {
                return;
            }
            let Some(idx) = self
                .scratch
                .push_line_slice(from as u32, line_end as u32, false)
            else {
                self.overflowed = true;
                return;
            };
            if self.leaf.line_count == 0 {
                self.leaf.contiguous = false;
                self.leaf.slice_start = idx;
            }
            self.leaf.slice_count += 1;
            self.leaf.line_count += 1;
            return;
        }

        // Indented code OR non-slice (partial tab / NUL) line.
        if self.leaf.contiguous && self.leaf.line_count > 0 {
            self.spill_lf_terminated_leaf();
            if self.overflowed {
                return;
            }
        }
        let (sl_start, sl_end, in_rebuilt) = if can_borrow {
            ((line_offset + cursor.pos()) as u32, line_end as u32, false)
        } else {
            let Some((rstart, rend)) = cursor.push_rest_into(&mut self.scratch.rebuilt_buf) else {
                self.overflowed = true;
                return;
            };
            (rstart, rend, true)
        };
        let Some(idx) = self.scratch.push_line_slice(sl_start, sl_end, in_rebuilt) else {
            self.overflowed = true;
            return;
        };
        if self.leaf.line_count == 0 {
            self.leaf.contiguous = false;
            self.leaf.slice_start = idx;
        }
        self.leaf.slice_count += 1;
        self.leaf.line_count += 1;
    }

    /// Appends the cursor's remaining line to the open `HtmlBlock`.
    fn append_html_rest(&mut self, cursor: &LineCursor<'_>, line_offset: usize, line_end: usize) {
        self.append_code_rest(true, cursor, line_offset, line_end);
    }

    /// Spills a `\n`-terminated contiguous `CodeBlock`/`HtmlBlock` stretch
    /// into a single `LineSlice` (stripping the final `\n` because Stage 3
    /// appends `\n` after each `LineSlice`).
    #[inline]
    fn spill_lf_terminated_leaf(&mut self) {
        if !self.leaf.contiguous || self.leaf.line_count == 0 {
            return;
        }
        let end_without_lf = self.leaf.contig_end - 1;
        let Some(idx) = self
            .scratch
            .push_line_slice(self.leaf.contig_start, end_without_lf, false)
        else {
            self.overflowed = true;
            return;
        };
        self.leaf.contiguous = false;
        self.leaf.slice_start = idx;
        self.leaf.slice_count = 1;
    }

    /// Joins a fragmented active leaf's `LineSlice`s with `'\n'` into
    /// `scratch.def_join`.
    fn join_active_leaf_into_def_join(&mut self) {
        self.scratch.def_join.clear();
        let start = self.leaf.slice_start as usize;
        let count = self.leaf.slice_count as usize;
        for i in 0..count {
            if i > 0 {
                self.scratch.def_join.push('\n');
            }
            let idx = start + i;
            let sl = self.scratch.line_slices[idx];
            let s = sl.start as usize;
            let e = sl.end as usize;
            if self.scratch.slice_in_rebuilt(idx) {
                // Copy via index range because `rebuilt_buf` and `def_join`
                // are disjoint fields of `TapeScratch`.
                let slice = &self.scratch.rebuilt_buf[s..e];
                self.scratch.def_join.push_str(slice);
            } else {
                self.scratch.def_join.push_str(&self.src[s..e]);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Finalizing leaves & closing frames
    // -----------------------------------------------------------------------

    /// Extracts link definitions from the active paragraph (if it starts with
    /// `'['`) and returns `(dissolved, op)` where `op` is the finalized
    /// `Paragraph` or `Heading` op if non-empty.
    fn finalize_paragraph_leaf(&mut self, tag: OpTag, aux: u16) -> Option<BlockOp> {
        if self.leaf.line_count == 0 {
            return None;
        }
        // Check first byte for `[` (link definition candidate).
        let starts_with_bracket = if self.leaf.contiguous {
            self.bytes.get(self.leaf.contig_start as usize) == Some(&b'[')
        } else {
            let idx = self.leaf.slice_start as usize;
            self.scratch.slice_str(self.src, idx).as_bytes().first() == Some(&b'[')
        };

        if starts_with_bracket {
            if self.leaf.contiguous {
                let s = self.leaf.contig_start as usize;
                let e = self.leaf.contig_end as usize;
                let text = &self.src[s..e];
                let consumed = match &mut self.def_sink {
                    DefSink::Tape(defs) => {
                        let Some(c) = extract_link_defs_into_tape(
                            text,
                            self.src,
                            defs,
                            &mut self.scratch.label_buf,
                        ) else {
                            self.overflowed = true;
                            return None;
                        };
                        c
                    }
                    DefSink::Log { defs, buf } => {
                        let Some(c) = extract_packed_link_defs(
                            text,
                            self.src,
                            defs,
                            buf,
                            &mut self.scratch.label_buf,
                        ) else {
                            self.overflowed = true;
                            return None;
                        };
                        c
                    }
                };
                if consumed == text.len() {
                    return None;
                }
                if consumed > 0 {
                    self.leaf.contig_start = (s + consumed) as u32;
                    self.leaf.can_be_clean = false;
                }
            } else {
                self.join_active_leaf_into_def_join();
                let consumed = match &mut self.def_sink {
                    DefSink::Tape(defs) => {
                        let Some(c) = extract_link_defs_into_tape(
                            &self.scratch.def_join,
                            self.src,
                            defs,
                            &mut self.scratch.label_buf,
                        ) else {
                            self.overflowed = true;
                            return None;
                        };
                        c
                    }
                    DefSink::Log { defs, buf } => {
                        let Some(c) = extract_packed_link_defs(
                            &self.scratch.def_join,
                            self.src,
                            defs,
                            buf,
                            &mut self.scratch.label_buf,
                        ) else {
                            self.overflowed = true;
                            return None;
                        };
                        c
                    }
                };
                if consumed == self.scratch.def_join.len() {
                    return None;
                }
                if consumed > 0 {
                    let rem_start = self.scratch.rebuilt_buf.len();
                    let rem_len = self.scratch.def_join.len() - consumed;
                    let Some(rem_end) = rem_start.checked_add(rem_len) else {
                        self.overflowed = true;
                        return None;
                    };
                    let (Ok(rem_start_u32), Ok(rem_end_u32)) =
                        (u32::try_from(rem_start), u32::try_from(rem_end))
                    else {
                        self.overflowed = true;
                        return None;
                    };
                    self.scratch
                        .rebuilt_buf
                        .push_str(&self.scratch.def_join[consumed..]);
                    let Some(sl_idx) =
                        self.scratch
                            .push_line_slice(rem_start_u32, rem_end_u32, true)
                    else {
                        self.overflowed = true;
                        return None;
                    };
                    return Some(BlockOp {
                        tag,
                        flags: OP_FRAGMENTED,
                        aux,
                        start: sl_idx,
                        end: 1,
                        extra: 0,
                    });
                }
            }
        }

        // Apply final trailing whitespace trim for `LEAF_CLEAN` /
        // `LEAF_HTML_ESC_ONLY`, enforcing the `\x0B`/`\x0C` invariant!
        let mut clean_flag = 0u8;
        if self.leaf.can_be_clean {
            #[cfg(feature = "native-gfm")]
            if clean_flag == 0
                && self.gfm_mask.intersects(GfmMask::INLINE_ANY)
                && !self.leaf.has_gfm_inline
            {
                clean_flag = LEAF_NO_GFM_INLINE;
            }

            if self.leaf.contiguous {
                let s = self.leaf.contig_start as usize;
                let mut e = self.leaf.contig_end as usize;
                while e > s && matches!(self.bytes[e - 1], b' ' | b'\t') {
                    e -= 1;
                }
                if e == s || matches!(self.bytes[e - 1], b'\x0B' | b'\x0C') {
                    self.leaf.can_be_clean = false;
                } else {
                    self.leaf.contig_end = e as u32;
                    clean_flag = if self.leaf.has_html_special {
                        LEAF_HTML_ESC_ONLY
                    } else {
                        LEAF_CLEAN
                    };
                }
            } else {
                let last_idx = (self.leaf.slice_start + self.leaf.slice_count - 1) as usize;
                debug_assert!(!self.scratch.slice_in_rebuilt(last_idx));
                let sl = self.scratch.line_slices[last_idx];
                let s = sl.start as usize;
                let mut e = sl.end as usize;
                while e > s && matches!(self.bytes[e - 1], b' ' | b'\t') {
                    e -= 1;
                }
                if e == s || matches!(self.bytes[e - 1], b'\x0B' | b'\x0C') {
                    self.leaf.can_be_clean = false;
                } else {
                    self.scratch.line_slices[last_idx].end = e as u32;
                    clean_flag = if self.leaf.has_html_special {
                        LEAF_HTML_ESC_ONLY
                    } else {
                        LEAF_CLEAN
                    };
                }
            }
        }

        #[cfg(feature = "native-gfm")]
        if clean_flag == 0
            && self.gfm_mask.intersects(GfmMask::INLINE_ANY)
            && !self.leaf.has_gfm_inline
        {
            clean_flag = LEAF_NO_GFM_INLINE;
        }

        if self.leaf.contiguous {
            Some(BlockOp {
                tag,
                flags: clean_flag,
                aux,
                start: self.leaf.contig_start,
                end: self.leaf.contig_end,
                extra: 0,
            })
        } else {
            Some(BlockOp {
                tag,
                flags: OP_FRAGMENTED | clean_flag,
                aux,
                start: self.leaf.slice_start,
                end: self.leaf.slice_count,
                extra: 0,
            })
        }
    }

    #[inline(never)]
    fn setext_heading_or_defs(&mut self, level: u8) -> SetextOutcome {
        let FrameKind::Paragraph { empty, .. } = self.scratch.open.last().unwrap().kind else {
            return SetextOutcome::NotSetext;
        };
        if empty {
            return SetextOutcome::Dissolved;
        }
        let op = self.finalize_paragraph_leaf(OpTag::Heading, u16::from(level));
        if self.overflowed {
            return SetextOutcome::NotSetext;
        }
        let Some(heading_op) = op else {
            // Paragraph dissolved to definitions only; keep the paragraph
            // frame open as empty so the underline is retried as a thematic
            // break or paragraph text (matching `parser/mod.rs`).
            if let FrameKind::Paragraph { empty, .. } =
                &mut self.scratch.open.last_mut().unwrap().kind
            {
                *empty = true;
            }
            self.leaf.reset();
            return SetextOutcome::Dissolved;
        };
        // Pop the paragraph frame and emit the heading directly.
        let popped_depth = self.scratch.open.len() - 1;
        if self.blank_open == Some(popped_depth) {
            self.blank_open = None;
        }
        self.scratch.open.pop();
        self.record_child_added_to_item();
        self.scratch.tape.push(heading_op);
        SetextOutcome::Converted
    }

    fn close_last(&mut self) {
        let popped_depth = self.scratch.open.len() - 1;
        if self.blank_open == Some(popped_depth) {
            self.blank_open = None;
        }
        if self
            .definition_tail
            .is_some_and(|tail| tail.depth == popped_depth)
        {
            self.definition_tail = None;
        }
        let frame = self.scratch.open.pop().expect("document frame stays open");
        let mut child_ends_blank = frame.last_line_blank;
        let mut child_item_loose = false;
        let mut dissolved_def_para = false;
        let mut emitted_child = true;

        match frame.kind {
            FrameKind::Document => unreachable!("document never closes"),
            FrameKind::BlockQuote => {
                self.scratch.tape.push(BlockOp {
                    tag: OpTag::CloseQuote,
                    flags: 0,
                    aux: 0,
                    start: 0,
                    end: 0,
                    extra: 0,
                });
            }
            FrameKind::List {
                open_op_idx,
                ordered,
                tight,
                item_count,
                prev_item_ends_blank,
                ..
            } => {
                if tight {
                    self.scratch.tape[open_op_idx as usize].flags |= LIST_TIGHT;
                }
                self.scratch.tape.push(BlockOp {
                    tag: OpTag::CloseList,
                    flags: if ordered { LIST_ORDERED } else { 0 },
                    aux: 0,
                    start: 0,
                    end: 0,
                    extra: 0,
                });
                child_ends_blank =
                    frame.last_line_blank || (item_count > 0 && prev_item_ends_blank);
            }
            FrameKind::Item {
                child_count,
                last_child_ends_blank,
                loose,
                ..
            } => {
                self.scratch.tape.push(BlockOp {
                    tag: OpTag::CloseItem,
                    flags: 0,
                    aux: 0,
                    start: 0,
                    end: 0,
                    extra: 0,
                });
                child_item_loose = loose;
                child_ends_blank =
                    frame.last_line_blank || (child_count > 0 && last_child_ends_blank);
            }
            FrameKind::Paragraph { empty, .. } => {
                if empty {
                    dissolved_def_para = true;
                    emitted_child = false;
                } else {
                    match self.finalize_paragraph_leaf(OpTag::Paragraph, 0) {
                        Some(op) => {
                            self.record_child_added_to_item();
                            self.scratch.tape.push(op);
                        }
                        None => {
                            if self.overflowed {
                                return;
                            }
                            dissolved_def_para = true;
                            emitted_child = false;
                        }
                    }
                }
            }
            FrameKind::CodeBlock { fenced: false, .. } => {
                // Trim trailing blank lines (spaces and tabs only).
                let start = self.leaf.slice_start;
                let mut count = self.leaf.slice_count;
                while count > 0 {
                    let idx = (start + count - 1) as usize;
                    if self
                        .scratch
                        .slice_str(self.src, idx)
                        .bytes()
                        .all(|b| b == b' ' || b == b'\t')
                    {
                        count -= 1;
                    } else {
                        break;
                    }
                }
                if count == 0 {
                    // Undo the child_count increment if an empty indented code
                    // block ever dissolved.
                    emitted_child = false;
                    if let Some(OpenFrame {
                        kind: FrameKind::Item { child_count, .. },
                        ..
                    }) = self.scratch.open.last_mut()
                    {
                        *child_count = child_count.saturating_sub(1);
                    }
                } else {
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::CodeBlock,
                        flags: OP_FRAGMENTED,
                        aux: 0,
                        start,
                        end: count,
                        extra: NO_INFO,
                    });
                }
            }
            FrameKind::CodeBlock {
                fenced: true,
                info_idx,
                ..
            } => {
                if self.leaf.line_count == 0 {
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::CodeBlock,
                        flags: CODE_FENCED,
                        aux: 0,
                        start: 0,
                        end: 0,
                        extra: info_idx,
                    });
                } else if self.leaf.contiguous {
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::CodeBlock,
                        flags: CODE_FENCED,
                        aux: 0,
                        start: self.leaf.contig_start,
                        end: self.leaf.contig_end,
                        extra: info_idx,
                    });
                } else {
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::CodeBlock,
                        flags: CODE_FENCED | OP_FRAGMENTED,
                        aux: 0,
                        start: self.leaf.slice_start,
                        end: self.leaf.slice_count,
                        extra: info_idx,
                    });
                }
            }
            FrameKind::HtmlBlock { kind } => {
                if self.leaf.line_count == 0 {
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::HtmlBlock,
                        flags: 0,
                        aux: u16::from(kind),
                        start: 0,
                        end: 0,
                        extra: 0,
                    });
                } else if self.leaf.contiguous {
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::HtmlBlock,
                        flags: 0,
                        aux: u16::from(kind),
                        start: self.leaf.contig_start,
                        end: self.leaf.contig_end,
                        extra: 0,
                    });
                } else {
                    self.scratch.tape.push(BlockOp {
                        tag: OpTag::HtmlBlock,
                        flags: OP_FRAGMENTED,
                        aux: u16::from(kind),
                        start: self.leaf.slice_start,
                        end: self.leaf.slice_count,
                        extra: 0,
                    });
                }
            }
            #[cfg(feature = "native-gfm")]
            FrameKind::Table { .. } => {
                // Table op was already emitted on header conversion; rows were
                // appended directly into `scratch.tables`.
            }
        }

        if dissolved_def_para {
            self.definitions_closed();
            return;
        }

        if !emitted_child {
            return;
        }

        // Propagate blank-end / looseness state to the enclosing container.
        if let Some(parent) = self.scratch.open.last_mut() {
            match &mut parent.kind {
                FrameKind::List {
                    tight,
                    prev_item_ends_blank,
                    ..
                } => {
                    if child_item_loose {
                        *tight = false;
                    }
                    *prev_item_ends_blank = child_ends_blank;
                }
                FrameKind::Item {
                    last_child_ends_blank,
                    ..
                } => {
                    *last_child_ends_blank = child_ends_blank;
                }
                _ => {}
            }
        }
    }

    // -----------------------------------------------------------------------
    // Last-line-blank & DefinitionTail tracking (exact parity with parser/mod.rs)
    // -----------------------------------------------------------------------

    #[inline]
    fn clear_blank_open(&mut self, keep_depth: usize) {
        if let Some(at) = self.blank_open {
            if at != keep_depth {
                if let Some(frame) = self.scratch.open.get_mut(at) {
                    frame.last_line_blank = false;
                }
                self.blank_open = None;
            }
        }
    }

    fn update_last_line_blank(&mut self, target: BlankTarget, blank: bool) {
        let top = self.scratch.open.len() - 1;
        match target {
            BlankTarget::TopOpen => {
                if blank {
                    match &mut self.scratch.open[top].kind {
                        FrameKind::List {
                            item_count,
                            prev_item_ends_blank,
                            ..
                        } if *item_count > 0 => {
                            *prev_item_ends_blank = true;
                        }
                        FrameKind::Item {
                            child_count,
                            last_child_ends_blank,
                            ..
                        } if *child_count > 0 => {
                            *last_child_ends_blank = true;
                        }
                        _ => {}
                    }
                }
                let frame = &self.scratch.open[top];
                let can_be_blank = match frame.kind {
                    FrameKind::BlockQuote => false,
                    FrameKind::CodeBlock { fenced, .. } => !fenced,
                    FrameKind::HtmlBlock { kind } => kind >= 6,
                    FrameKind::Item { .. } => frame.start_line != self.line_number,
                    FrameKind::Document | FrameKind::List { .. } | FrameKind::Paragraph { .. } => {
                        true
                    }
                    #[cfg(feature = "native-gfm")]
                    FrameKind::Table { .. } => true,
                };
                let flag = blank && can_be_blank;
                self.scratch.open[top].last_line_blank = flag;
                self.clear_blank_open(top);
                self.blank_open = flag.then_some(top);
            }
            BlankTarget::Closed { can_be_blank } => {
                let flag = blank && can_be_blank;
                // A closed child (e.g., kind-6/7 HTML block or heading/thematic
                // break) updates its parent Item's `last_child_ends_blank` if
                // `flag` is true (always false for headings/thematic breaks and
                // non-blank HTML lines, kept exact for completeness).
                if flag {
                    if let FrameKind::Item {
                        last_child_ends_blank,
                        ..
                    } = &mut self.scratch.open[top].kind
                    {
                        *last_child_ends_blank = true;
                    }
                }
                self.clear_blank_open(usize::MAX);
            }
        }
    }

    fn definitions_closed(&mut self) {
        let depth = self.scratch.open.len() - 1;
        let FrameKind::Item {
            open_op_idx,
            held,
            child_count,
            last_child_ends_blank,
            loose,
            ..
        } = &mut self.scratch.open[depth].kind
        else {
            return;
        };
        *held = true;
        if *child_count > 0 {
            if *last_child_ends_blank {
                *loose = true;
            }
            *last_child_ends_blank = false;
        }
        let item_op_idx = *open_op_idx;
        let children = *child_count;
        self.definition_tail = Some(DefinitionTail {
            depth,
            item_op_idx,
            children,
            blank: false,
        });
    }

    #[inline]
    fn track_definitions(&mut self, blank: bool) {
        let Some(tail) = &mut self.definition_tail else {
            return;
        };
        let (depth, item_op_idx, prev_children, gap) =
            (tail.depth, tail.item_op_idx, tail.children, tail.blank);
        let state = self.scratch.open.get(depth).and_then(|f| match f.kind {
            FrameKind::Item {
                open_op_idx,
                child_count,
                ..
            } if open_op_idx == item_op_idx => Some(child_count),
            _ => None,
        });
        let Some(current_children) = state else {
            self.definition_tail = None;
            return;
        };
        let grew = current_children > prev_children;
        tail.blank |= blank;
        if grew {
            self.definition_tail = None;
            if gap {
                if let FrameKind::Item { loose, .. } = &mut self.scratch.open[depth].kind {
                    *loose = true;
                }
            }
        }
    }
}

/// Computes `CELL_CLEAN` / `CELL_HTML_ESC_ONLY` / `CELL_NO_GFM_INLINE` for
/// a borrowed table cell `[abs_start, abs_end)` directly from Stage-1 tile
/// masks without holding `&BlockBuilder`.
#[cfg(feature = "native-gfm")]
#[inline]
fn classify_table_cell_flags(
    tile: &TileCursor<'_, '_>,
    bytes: &[u8],
    abs_start: usize,
    abs_end: usize,
) -> u8 {
    if abs_start == abs_end {
        return CELL_CLEAN;
    }
    if tile.level() == TileMaskLevel::Cm2Mask {
        if matches!(bytes[abs_end - 1], b'\x0B' | b'\x0C') {
            return CELL_NO_GFM_INLINE;
        }
        if tile.cm_range_clean(abs_start, abs_end) {
            return CELL_CLEAN;
        }
        return match tile.cm_classify_nonclean(abs_start, abs_end) {
            Some(false) => CELL_CLEAN,
            Some(true) => CELL_HTML_ESC_ONLY,
            None => CELL_NO_GFM_INLINE,
        };
    }
    let Some(flags) = tile.gfm_range_flags(abs_start, abs_end) else {
        return 0;
    };
    if flags.gfm_extra {
        return 0;
    }
    if !flags.inline_stop {
        if matches!(bytes[abs_end - 1], b'\x0B' | b'\x0C') {
            return CELL_NO_GFM_INLINE;
        }
        return if flags.html_special {
            CELL_HTML_ESC_ONLY
        } else {
            CELL_CLEAN
        };
    }
    if !flags.html_special
        && !matches!(bytes[abs_end - 1], b'\x0B' | b'\x0C')
        && !matches!(
            bytes[abs_start],
            b'`' | b'*' | b'[' | b'~' | b'!' | b'<' | b'\\' | b'_'
        )
        && tile.gfm_only_intraword_underscore(abs_start, abs_end)
    {
        return CELL_CLEAN;
    }
    if !flags.html_special || !bytes[abs_start..abs_end].contains(&b'&') {
        CELL_NO_GFM_INLINE
    } else {
        0
    }
}
