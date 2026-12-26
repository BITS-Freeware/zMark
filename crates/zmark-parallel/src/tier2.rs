//! Tier 2 (speculative chunked Stage-1/2 block parsing, strict Case A + Case C
//! monotonic boundary reconciliation, duplicate-preserving `LinkDef` merge,
//! and parallel Stage-3 leaf rendering).

use std::ops::Range;
use std::sync::Arc;

use zmark_core::extension::Options;
use zmark_core::stage1::TileSize;
use zmark_core::stage1::parallel_seam::{
    BoundaryOutcome, GfmMask, ParsedChunk, merge_link_defs, reconcile_boundary,
};

use crate::pool::{
    EpochError, EpochJob, ParallelPool, PoolControl, SharedInput, WorkerLocal, WorkerOutput,
    WorkerSlot,
};
use crate::stats::{ExecutionTier, ParallelStats};
use crate::tier1::{self, ShardTask};

/// Target minimum chunk size for automatic Tier 2 chunking (`64 KiB`).
const MIN_CHUNK_BYTES: usize = 64 * 1024;
/// Forward scan window around each ideal split point for preferred blank-line
/// neutral cuts (`4 KiB`).
const CUT_SCAN_WINDOW: usize = 4 * 1024;

/// Immutable speculative Stage-1/2 job shared across `N` workers.
pub(crate) struct ParseChunksJob {
    pub(crate) input: SharedInput,
    pub(crate) ranges: Vec<Range<usize>>,
    pub(crate) max_nesting: Option<usize>,
    pub(crate) gfm_mask: GfmMask,
    pub(crate) tile_size: TileSize,
}

/// Worker entry point for [`EpochJob::ParseChunks`].
pub(crate) fn worker_parse_chunk(
    job: &ParseChunksJob,
    tid: usize,
    local: &mut WorkerLocal,
    slot: Option<&WorkerSlot>,
) {
    if tid >= job.ranges.len() {
        return;
    }
    let range = job.ranges[tid].clone();
    let mut chunk = if let Some(s) = slot {
        s.seed_chunk
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_default()
    } else {
        local.chunk_pool.pop().unwrap_or_default()
    };
    let ok = chunk.parse(
        job.input.as_str(),
        range,
        tid == 0,
        true,
        job.max_nesting,
        job.gfm_mask,
        job.tile_size,
    );
    local.store_output(
        slot,
        WorkerOutput::ParsedChunk {
            chunk_idx: tid,
            chunk: Box::new(chunk),
            ok,
        },
    );
}

/// Selects whole-line, UTF-8-safe, CRLF-safe chunk ranges for `src`.
///
/// Never strips an interior BOM (only chunk 0 strips a leading BOM at byte 0),
/// and never splits inside a `\r\n` sequence.
fn select_candidate_ranges(src: &str, max_chunks: usize) -> Vec<Range<usize>> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let target_chunks = max_chunks.min(len / MIN_CHUNK_BYTES).max(1);
    if target_chunks <= 1 {
        return std::iter::once(0..len).collect();
    }

    let doc_start = if src.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let usable = len.saturating_sub(doc_start);
    if usable < MIN_CHUNK_BYTES * 2 {
        return std::iter::once(0..len).collect();
    }

    let mut cuts = Vec::with_capacity(target_chunks + 1);
    cuts.push(0usize);
    for k in 1..target_chunks {
        let ideal = doc_start + (usable * k) / target_chunks;
        if let Some(cut) = find_preferred_cut(bytes, ideal, len) {
            if cut > *cuts.last().unwrap_or(&0) && cut < len {
                cuts.push(cut);
            }
        }
    }
    cuts.push(len);

    cuts.windows(2)
        .filter(|w| w[0] < w[1])
        .map(|w| w[0]..w[1])
        .collect()
}

/// Scans forward from `ideal` up to `CUT_SCAN_WINDOW` for:
/// 1. a line start after `\n\n` (or `\r\n\r\n`) beginning with `#` (ATX heading);
/// 2. a line start after `\n\n` (or `\r\n\r\n`) beginning with ASCII alpha or `[`;
/// 3. the next line start after `\n` or lone `\r`.
fn find_preferred_cut(bytes: &[u8], ideal: usize, len: usize) -> Option<usize> {
    let window_end = ideal.saturating_add(CUT_SCAN_WINDOW).min(len);
    let mut first_line_start: Option<usize> = None;
    let mut second_choice: Option<usize> = None;

    let mut i = ideal;
    while i < window_end {
        let b = bytes[i];
        if b == b'\n' || b == b'\r' {
            let line_start = if b == b'\r' && i + 1 < len && bytes[i + 1] == b'\n' {
                i + 2
            } else {
                i + 1
            };
            if line_start >= len {
                break;
            }
            if first_line_start.is_none() {
                first_line_start = Some(line_start);
            }
            // Check whether the line just ended was preceded by an immediately
            // blank line (`\n\n` or `\r\n\r\n`).
            let after_blank = (b == b'\n' && i > 0 && bytes[i - 1] == b'\n')
                || (b == b'\n' && i >= 2 && bytes[i - 1] == b'\r' && bytes[i - 2] == b'\n')
                || (b == b'\r' && i >= 2 && bytes[i - 1] == b'\n' && bytes[i - 2] == b'\r');
            if after_blank {
                let next_b = bytes[line_start];
                if next_b == b'#' {
                    return Some(line_start);
                }
                if second_choice.is_none() && (next_b.is_ascii_alphabetic() || next_b == b'[') {
                    second_choice = Some(line_start);
                }
            }
            i = line_start;
            continue;
        }
        i += 1;
    }

    second_choice.or(first_line_start).or_else(|| {
        // Fallback past window: scan to next newline so we never drop a cut on
        // very long lines.
        let mut j = window_end;
        while j < len {
            let b = bytes[j];
            if b == b'\n' || b == b'\r' {
                let next = if b == b'\r' && j + 1 < len && bytes[j + 1] == b'\n' {
                    j + 2
                } else {
                    j + 1
                };
                return (next < len).then_some(next);
            }
            j += 1;
        }
        None
    })
}

/// Validates and converts explicit caller-supplied `forced_cuts` into whole-line
/// non-empty chunk ranges.
fn ranges_from_forced_cuts(src: &str, cuts: &[usize], max_chunks: usize) -> Vec<Range<usize>> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut sorted: Vec<usize> = cuts
        .iter()
        .copied()
        .filter(|&c| c > 0 && c < len && src.is_char_boundary(c))
        .filter(|&c| !(bytes[c - 1] == b'\r' && bytes[c] == b'\n'))
        .collect();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() + 1 > max_chunks {
        sorted.truncate(max_chunks.saturating_sub(1));
    }
    let mut bounds = Vec::with_capacity(sorted.len() + 2);
    bounds.push(0);
    bounds.extend(sorted);
    bounds.push(len);
    bounds
        .windows(2)
        .filter(|w| w[0] < w[1])
        .map(|w| w[0]..w[1])
        .collect()
}

/// Executes Tier 2 (parallel speculative Stage-1/2 -> strict Case A + Case C
/// monotonic reconciliation -> doc-order `LinkDef` merge -> parallel Stage 3).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_tier2(
    pool: &ParallelPool,
    control: &mut PoolControl,
    input: SharedInput,
    options: &Options,
    gfm_mask: GfmMask,
    forced_cuts: Option<&[usize]>,
    keep_chunks: bool,
) -> Result<Option<(Vec<String>, ParallelStats)>, EpochError> {
    let src = input.as_str();
    let max_chunks = pool.thread_count();
    let ranges = match forced_cuts {
        Some(cuts) => ranges_from_forced_cuts(src, cuts, max_chunks),
        None => select_candidate_ranges(src, max_chunks),
    };
    if ranges.len() <= 1 {
        return tier1::render_tier1(pool, control, input, options, gfm_mask, keep_chunks);
    }

    let num_chunks = ranges.len();
    let speculative_bytes: usize = ranges[1..].iter().map(|r| r.end - r.start).sum();
    let active_tile = TileSize::default_for_target();
    let max_nesting = options.nesting_limit();

    // Pre-seed each participating worker with a warm cleared `ParsedChunk`
    // from `control.reusable_chunks` (zero warm `ParsedChunk` malloc/free!).
    if control.main_local.chunk_pool.is_empty() && !control.reusable_chunks.is_empty() {
        let c = control.take_chunk();
        control.main_local.chunk_pool.push(c);
    }
    for slot in pool.shared.slots.iter().take(num_chunks.saturating_sub(1)) {
        if control.reusable_chunks.is_empty() {
            break;
        }
        let mut guard = slot.seed_chunk.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(control.take_chunk());
        }
    }

    // Step 2: parallel bounded speculative Stage-1/2 parsing (zero callbacks!).
    let parse_job = Arc::new(ParseChunksJob {
        input: input.clone(),
        ranges,
        max_nesting,
        gfm_mask,
        tile_size: active_tile,
    });
    pool.run_epoch_subset(
        control,
        Arc::new(EpochJob::ParseChunks(parse_job)),
        num_chunks,
    )?;

    // Collect `num_chunks` parsed chunks in deterministic index order.
    let mut slot_chunks: Vec<Option<ParsedChunk>> = (0..num_chunks).map(|_| None).collect();
    let mut all_ok = true;
    if let Some(WorkerOutput::ParsedChunk {
        chunk_idx,
        chunk,
        ok,
    }) = control.main_local.main_output.take()
    {
        all_ok &= ok;
        slot_chunks[chunk_idx] = Some(*chunk);
    }
    for slot in pool.shared.slots.iter() {
        if let Some(WorkerOutput::ParsedChunk {
            chunk_idx,
            chunk,
            ok,
        }) = slot.output.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            all_ok &= ok;
            slot_chunks[chunk_idx] = Some(*chunk);
        }
    }

    let mut chunks: Vec<ParsedChunk> = Vec::with_capacity(num_chunks);
    for maybe in slot_chunks {
        match maybe {
            Some(c) => chunks.push(c),
            None => {
                all_ok = false;
                break;
            }
        }
    }
    if !all_ok {
        return Ok(None);
    }

    // Step 3: strict Case A + Case C monotonic boundary reconciliation.
    let mut active = 0usize;
    let mut repaired_bytes = 0usize;
    let mut swallowed_chunks = 0usize;

    for k in 1..chunks.len() {
        let (left, right) = chunks.split_at_mut(k);
        let res = reconcile_boundary(
            src,
            &mut left[active],
            &mut right[0],
            max_nesting,
            gfm_mask,
            active_tile,
        );
        repaired_bytes = repaired_bytes.saturating_add(res.repaired_bytes);
        if res.overflowed {
            return Ok(None);
        }
        match res.outcome {
            BoundaryOutcome::Valid | BoundaryOutcome::Synced => {
                active = k;
            }
            BoundaryOutcome::SwallowedNext => {
                right[0].mark_swallowed();
                swallowed_chunks += 1;
            }
        }
    }

    // Seal the final active chunk at EOF.
    if !chunks[active].finish(src, max_nesting, gfm_mask, active_tile) {
        return Ok(None);
    }

    // Merge surviving duplicate-preserving definition logs once in document order.
    let mut link_defs = std::mem::take(&mut control.reusable_defs);
    if !merge_link_defs(src, &chunks, &mut link_defs) {
        control.return_defs(link_defs);
        return Ok(None);
    }

    // Build balanced depth-0 Stage-3 shard tasks across all surviving chunks.
    // If repair swallowed neighboring chunks (so one chunk holds most of the
    // tape), partition that chunk at depth-0 so Stage 3 still uses all cores!
    let mut tasks: Vec<ShardTask> = Vec::new();
    let non_empty_chunks = chunks
        .iter()
        .filter(|c| !c.valid_op_range().is_empty())
        .count();
    let per_chunk_target = if non_empty_chunks <= 1 {
        pool.thread_count()
    } else if swallowed_chunks > 0 {
        (pool.thread_count() / non_empty_chunks.max(1)).clamp(1, pool.thread_count())
    } else {
        1
    };

    for (chunk_idx, chunk) in chunks.iter().enumerate() {
        if chunk.valid_op_range().is_empty() {
            continue;
        }
        let target = if swallowed_chunks > 0 && chunk_idx == active {
            pool.thread_count()
        } else {
            per_chunk_target
        };
        for shard in chunk.partition_root_ops(target) {
            tasks.push(ShardTask { chunk_idx, shard });
        }
    }

    // Step 4: parallel Stage 3 + reference-budget transaction.
    let (outputs, replayed) = tier1::execute_stage3_shards(
        pool, control, input, options, gfm_mask, chunks, link_defs, tasks,
    )?;

    let shards_emitted = outputs.len();
    Ok(Some((
        outputs,
        ParallelStats {
            tier: ExecutionTier::Tier2SpeculativeChunked,
            threads_used: pool.thread_count(),
            chunks_created: num_chunks,
            shards_emitted,
            speculative_bytes,
            repaired_bytes,
            swallowed_chunks,
            budget_replayed_shards: replayed,
            fallback_bytes: 0,
        },
    )))
}
