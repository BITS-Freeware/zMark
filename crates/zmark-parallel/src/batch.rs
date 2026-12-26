//! Batch LPT execution with intra-document splitting (`>= 64 KiB`) so a
//! large document (such as `spec.txt` in a 41-document corpus) never stalls
//! a multi-document batch.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::Session;
use zmark_core::extension::Options;
use zmark_core::parser::{InputTooLarge, check_input};
use zmark_core::stage1::TileSize;
use zmark_core::stage1::parallel_seam::{
    EmitOutcome, GfmMask, ParsedChunk, TapeLinkDefs, TapeShard, merge_link_defs,
    reference_budget_for, stage1_mode,
};

use crate::budget::AtomicReferenceBudget;
use crate::pool::{
    EpochError, EpochJob, MAX_RETAINED_INPUT_BYTES, PaddedAtomicUsize, ParallelPool, PoolControl,
    WorkerLocal, WorkerOutput, WorkerSlot, concat_shards,
};
use crate::stats::{ExecutionTier, ParallelStats};
use crate::tier1::{ShardTask, replay_suffix_serially};

/// Packed batch input arena (1 contiguous `Arc<String>` + per-doc slices).
pub(crate) struct BatchDocsJob {
    pub(crate) arena: Arc<String>,
    /// `(original_doc_idx, start_byte, end_byte)` sorted descending by byte length (LPT).
    pub(crate) items: Vec<(usize, usize, usize)>,
    pub(crate) options: Options,
    pub(crate) next_item: PaddedAtomicUsize,
}

/// Epoch A when a batch contains both small docs and large (`>= 64 KiB`) docs:
/// parses large docs via Stage-1/2 concurrently with small-doc LPT rendering!
pub(crate) struct BatchOverlapJob {
    pub(crate) arena: Arc<String>,
    pub(crate) small_items: Vec<(usize, usize, usize)>,
    pub(crate) large_items: Vec<(usize, usize, usize)>,
    pub(crate) options: Options,
    pub(crate) gfm_mask: GfmMask,
    pub(crate) tile_size: TileSize,
    pub(crate) next_large: PaddedAtomicUsize,
    pub(crate) next_small: PaddedAtomicUsize,
}

/// One parsed large document inside a batch ready for parallel Stage-3 shard
/// fan-out.
pub(crate) struct ParsedLargeDoc {
    pub(crate) doc_idx: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) chunk: ParsedChunk,
    pub(crate) link_defs: TapeLinkDefs,
    pub(crate) doc_ref_limit: usize,
    pub(crate) budget: AtomicReferenceBudget,
}

/// One Stage-3 shard belonging to `docs[large_slot]`.
#[derive(Clone, Copy)]
pub(crate) struct BatchShardTask {
    pub(crate) large_slot: usize,
    pub(crate) shard_idx: usize,
    pub(crate) shard: TapeShard,
}

/// Epoch B: fans out Stage-3 shards across all parsed large docs in parallel!
pub(crate) struct BatchLargeEmitJob {
    pub(crate) arena: Arc<String>,
    pub(crate) options: Options,
    pub(crate) gfm_mask: GfmMask,
    pub(crate) docs: Vec<ParsedLargeDoc>,
    pub(crate) tasks: Vec<BatchShardTask>,
    pub(crate) next_task: PaddedAtomicUsize,
}

pub(crate) fn worker_batch_docs(
    job: &BatchDocsJob,
    local: &mut WorkerLocal,
    slot: Option<&WorkerSlot>,
) {
    let arena = job.arena.as_str();
    let total = job.items.len();
    let mut done = Vec::new();
    loop {
        let idx = job.next_item.0.fetch_add(1, Ordering::Relaxed);
        if idx >= total {
            break;
        }
        let (doc_idx, s, e) = job.items[idx];
        let html = local
            .session
            .to_html(&arena[s..e], &job.options)
            .expect("pre-checked input limit")
            .to_owned();
        done.push((doc_idx, html));
    }
    local.store_output(slot, WorkerOutput::BatchDocs(done));
}

pub(crate) fn worker_batch_overlap(
    job: &BatchOverlapJob,
    local: &mut WorkerLocal,
    slot: Option<&WorkerSlot>,
) {
    let arena = job.arena.as_str();
    let mut large_parsed = Vec::new();
    let mut small_done = Vec::new();

    // First claim at most one large doc to parse Stage-1/2 (while other cores
    // immediately process small docs or other large docs), then help drain
    // remaining large parses and all small docs!
    loop {
        let li = job.next_large.0.fetch_add(1, Ordering::Relaxed);
        if li >= job.large_items.len() {
            break;
        }
        let (doc_idx, s, e) = job.large_items[li];
        let mut chunk = local.chunk_pool.pop().unwrap_or_default();
        let slice = &arena[s..e];
        let mut ok = chunk.parse(
            slice,
            0..slice.len(),
            true,
            false,
            job.options.nesting_limit(),
            job.gfm_mask,
            job.tile_size,
        );
        let mut defs = TapeLinkDefs::new();
        if ok && !merge_link_defs(slice, std::slice::from_ref(&chunk), &mut defs) {
            ok = false;
        }
        large_parsed.push((doc_idx, chunk, defs, ok));
    }

    loop {
        let si = job.next_small.0.fetch_add(1, Ordering::Relaxed);
        if si >= job.small_items.len() {
            break;
        }
        let (doc_idx, s, e) = job.small_items[si];
        let html = local
            .session
            .to_html(&arena[s..e], &job.options)
            .expect("pre-checked input limit")
            .to_owned();
        small_done.push((doc_idx, html));
    }

    local.store_output(
        slot,
        WorkerOutput::BatchOverlap {
            small_done,
            large_parsed,
        },
    );
}

pub(crate) fn worker_batch_large_emit(
    job: &BatchLargeEmitJob,
    local: &mut WorkerLocal,
    slot: Option<&WorkerSlot>,
) {
    let arena = job.arena.as_str();
    let total = job.tasks.len();
    let mut emitted = Vec::new();
    loop {
        let idx = job.next_task.0.fetch_add(1, Ordering::Relaxed);
        if idx >= total {
            break;
        }
        let task = job.tasks[idx];
        let doc = &job.docs[task.large_slot];
        let slice = &arena[doc.start..doc.end];
        let lease = doc.budget.lease();
        let mut out = String::new();
        let outcome = doc.chunk.emit_shard(
            slice,
            &job.options,
            job.gfm_mask,
            task.shard,
            &doc.link_defs,
            doc.doc_ref_limit,
            Some(&lease),
            &mut local.emit_scratch,
            &mut out,
        );
        emitted.push((task.large_slot, task.shard_idx, out, outcome));
    }
    local.store_output(slot, WorkerOutput::BatchLargeShards(emitted));
}

pub(crate) fn render_batch_fail_fast<S: AsRef<str> + Sync>(
    pool: &ParallelPool,
    docs: &[S],
    options: &Options,
) -> Result<(Vec<String>, ParallelStats), InputTooLarge> {
    // Resolve every caller-defined `AsRef<str>` ONCE outside `dispatch_lock`
    // and BEFORE size checks so re-entrant/stateful implementations can never
    // deadlock or return different text between size check and packing.
    let slices: Vec<&str> = docs.iter().map(AsRef::as_ref).collect();
    render_batch_slices_fail_fast(pool, &slices, options)
}

fn render_batch_slices_fail_fast(
    pool: &ParallelPool,
    docs: &[&str],
    options: &Options,
) -> Result<(Vec<String>, ParallelStats), InputTooLarge> {
    if docs.is_empty() {
        return Ok((
            Vec::new(),
            ParallelStats {
                tier: ExecutionTier::Serial,
                threads_used: 1,
                ..ParallelStats::default()
            },
        ));
    }
    for &doc in docs {
        check_input(doc, options)?;
    }
    if docs.len() == 1 {
        let (html, stats) = pool.to_html_with_stats(docs[0], options)?;
        return Ok((vec![html], stats));
    }

    // Strict callback/extension exclusion (decision 0101): exclude highlighters and arbitrary/non-canonical
    // extensions from parallel execution in v1, running serially outside locks.
    let Some(mode) = stage1_mode(options) else {
        return run_batch_serial_unlocked(docs, options, true);
    };
    if !pool.is_healthy_parallel() {
        return run_batch_serial_unlocked(docs, options, false);
    }

    let gfm_mask = mode.gfm_mask();
    let total_bytes: usize = docs.iter().map(|d| d.len()).sum();
    if total_bytes == 0 {
        return Ok((
            vec![String::new(); docs.len()],
            ParallelStats {
                tier: ExecutionTier::Batch,
                threads_used: 1,
                chunks_created: docs.len(),
                shards_emitted: docs.len(),
                ..ParallelStats::default()
            },
        ));
    }

    let split_min = pool.config().batch_split_threshold();
    let oversized = total_bytes > MAX_RETAINED_INPUT_BYTES;
    let result = {
        let mut control = pool.lock_dispatch();
        if !pool.is_healthy_parallel() {
            Err(EpochError::RetiredBeforeDispatch)
        } else {
            control.reset_workers_after_epoch = oversized;
            let res = execute_batch_locked(pool, &mut control, docs, options, gfm_mask, split_min);
            control.reset_workers_after_epoch = false;
            if oversized {
                control.reset_oversized_scratch(&pool.shared);
            } else {
                control.trim_scratch_to_caps(&pool.shared);
            }
            res
        }
    };
    match result {
        Ok(ok) => Ok(ok),
        Err(EpochError::RetiredBeforeDispatch) => run_batch_serial_unlocked(docs, options, false),
        Err(EpochError::Panicked(panics)) => ParallelPool::propagate_panics_outside_lock(panics),
    }
}

pub(crate) fn try_render_batch_per_doc<S: AsRef<str> + Sync>(
    pool: &ParallelPool,
    docs: &[S],
    options: &Options,
) -> Vec<Result<String, InputTooLarge>> {
    let slices: Vec<&str> = docs.iter().map(AsRef::as_ref).collect();
    let mut results: Vec<Option<Result<String, InputTooLarge>>> =
        (0..slices.len()).map(|_| None).collect();
    let mut valid_indices: Vec<usize> = Vec::with_capacity(slices.len());
    let mut valid_refs: Vec<&str> = Vec::with_capacity(slices.len());

    for (i, &s) in slices.iter().enumerate() {
        match check_input(s, options) {
            Ok(()) => {
                valid_indices.push(i);
                valid_refs.push(s);
            }
            Err(err) => {
                results[i] = Some(Err(err));
            }
        }
    }

    if !valid_refs.is_empty() {
        let rendered = render_batch_slices_fail_fast(pool, &valid_refs, options)
            .expect("all valid_refs already passed check_input")
            .0;
        for (idx, html) in valid_indices.into_iter().zip(rendered) {
            results[idx] = Some(Ok(html));
        }
    }

    results
        .into_iter()
        .map(|slot| slot.expect("every batch index populated"))
        .collect()
}

fn run_batch_serial_unlocked(
    docs: &[&str],
    options: &Options,
    count_fallback: bool,
) -> Result<(Vec<String>, ParallelStats), InputTooLarge> {
    let mut session = Session::new();
    let mut out = Vec::with_capacity(docs.len());
    let mut fallback_bytes = 0usize;
    for &s in docs {
        if count_fallback {
            fallback_bytes = fallback_bytes.saturating_add(s.len());
        }
        out.push(session.to_html(s, options)?.to_owned());
    }
    Ok((
        out,
        ParallelStats {
            tier: ExecutionTier::Serial,
            threads_used: 1,
            chunks_created: docs.len(),
            shards_emitted: docs.len(),
            fallback_bytes,
            ..ParallelStats::default()
        },
    ))
}

fn execute_batch_locked(
    pool: &ParallelPool,
    control: &mut PoolControl,
    docs: &[&str],
    options: &Options,
    gfm_mask: GfmMask,
    split_min: usize,
) -> Result<(Vec<String>, ParallelStats), EpochError> {
    let total_bytes: usize = docs.iter().map(|d| d.len()).sum();

    // Pack all batch documents into one contiguous `Arc<String>` arena
    // (reusing `control.batch_arena` up to `MAX_RETAINED_INPUT_BYTES`, and
    // allocating a one-shot arena for oversized batches).
    let (arena, offsets) = control.stage_batch_arena(docs, total_bytes);

    // Split into small and large docs, sorting BOTH descending by length (LPT).
    let mut small_items: Vec<(usize, usize, usize)> = Vec::new();
    let mut large_items: Vec<(usize, usize, usize)> = Vec::new();
    for item in offsets {
        if item.2 - item.1 >= split_min {
            large_items.push(item);
        } else {
            small_items.push(item);
        }
    }
    small_items.sort_unstable_by_key(|a| std::cmp::Reverse(a.2 - a.1));
    large_items.sort_unstable_by_key(|a| std::cmp::Reverse(a.2 - a.1));

    let mut outputs: Vec<String> = vec![String::new(); docs.len()];

    // Case 1: Only small docs (or many independent large docs >= 2 * threads where
    // doc-level LPT already saturates every core cleanly without shard overhead).
    if large_items.is_empty() || large_items.len() >= pool.thread_count() * 2 {
        let mut all_items = large_items;
        all_items.extend(small_items);
        all_items.sort_unstable_by_key(|a| std::cmp::Reverse(a.2 - a.1));
        let active_threads = all_items.len().min(pool.thread_count());
        let job = Arc::new(BatchDocsJob {
            arena,
            items: all_items,
            options: options.clone(),
            next_item: PaddedAtomicUsize(AtomicUsize::new(0)),
        });
        pool.run_epoch_subset(control, Arc::new(EpochJob::BatchDocs(job)), active_threads)?;
        collect_batch_docs(pool, control, &mut outputs);
        return Ok((
            outputs,
            ParallelStats {
                tier: ExecutionTier::Batch,
                threads_used: pool.thread_count(),
                chunks_created: docs.len(),
                shards_emitted: docs.len(),
                ..ParallelStats::default()
            },
        ));
    }

    // Case 2: One or more straggler large docs (`>= 64 KiB`, e.g., `spec.txt`
    // in `batch_41_docs`): overlap Stage-1/2 parsing of large docs with small-doc
    // LPT rendering, then fan out Stage-3 shards of all large docs across all N
    // cores!
    let large_ranges: Vec<(usize, usize, usize)> = large_items.clone();
    let overlap_active = (large_items.len() + small_items.len()).min(pool.thread_count());
    let overlap_job = Arc::new(BatchOverlapJob {
        arena: Arc::clone(&arena),
        small_items,
        large_items,
        options: options.clone(),
        gfm_mask,
        tile_size: TileSize::default_for_target(),
        next_large: PaddedAtomicUsize(AtomicUsize::new(0)),
        next_small: PaddedAtomicUsize(AtomicUsize::new(0)),
    });
    pool.run_epoch_subset(
        control,
        Arc::new(EpochJob::BatchOverlap(overlap_job)),
        overlap_active,
    )?;

    let mut parsed_docs: Vec<ParsedLargeDoc> = Vec::with_capacity(large_ranges.len());
    let mut fallback_bytes = 0usize;
    let mut drain_overlap = |out: WorkerOutput| {
        if let WorkerOutput::BatchOverlap {
            small_done,
            large_parsed,
        } = out
        {
            for (doc_idx, html) in small_done {
                outputs[doc_idx] = html;
            }
            for (doc_idx, chunk, link_defs, ok) in large_parsed {
                let &(_, start, end) = large_ranges
                    .iter()
                    .find(|&&(id, _, _)| id == doc_idx)
                    .expect("large doc present");
                if !ok {
                    // Transparent overflow fallback for this single doc.
                    let slice = &arena[start..end];
                    fallback_bytes = fallback_bytes.saturating_add(slice.len());
                    outputs[doc_idx] = control
                        .main_local
                        .session
                        .to_html(slice, options)
                        .expect("pre-checked")
                        .to_owned();
                } else {
                    let doc_ref_limit = reference_budget_for(end - start);
                    parsed_docs.push(ParsedLargeDoc {
                        doc_idx,
                        start,
                        end,
                        chunk,
                        link_defs,
                        doc_ref_limit,
                        budget: AtomicReferenceBudget::new(doc_ref_limit),
                    });
                }
            }
        }
    };

    if let Some(w0) = control.main_local.main_output.take() {
        drain_overlap(w0);
    }
    for slot in pool.shared.slots.iter() {
        if let Some(w) = slot.output.lock().unwrap_or_else(|e| e.into_inner()).take() {
            drain_overlap(w);
        }
    }

    if parsed_docs.is_empty() {
        return Ok((
            outputs,
            ParallelStats {
                tier: ExecutionTier::Batch,
                threads_used: pool.thread_count(),
                chunks_created: docs.len(),
                shards_emitted: docs.len(),
                fallback_bytes,
                ..ParallelStats::default()
            },
        ));
    }

    // Partition every parsed large doc into depth-0 Stage-3 shards.
    let target_per_doc = if parsed_docs.len() == 1 {
        pool.thread_count()
    } else {
        (pool.thread_count() * 2 / parsed_docs.len()).clamp(2, pool.thread_count())
    };
    let mut shard_counts: Vec<usize> = Vec::with_capacity(parsed_docs.len());
    let mut tasks: Vec<BatchShardTask> = Vec::new();
    for (large_slot, doc) in parsed_docs.iter().enumerate() {
        let shards: Vec<TapeShard> = doc.chunk.partition_root_ops(target_per_doc);
        shard_counts.push(shards.len());
        for (shard_idx, shard) in shards.into_iter().enumerate() {
            tasks.push(BatchShardTask {
                large_slot,
                shard_idx,
                shard,
            });
        }
    }
    let total_large_shards = tasks.len();

    let emit_job = Arc::new(BatchLargeEmitJob {
        arena: Arc::clone(&arena),
        options: options.clone(),
        gfm_mask,
        docs: parsed_docs,
        tasks,
        next_task: PaddedAtomicUsize(AtomicUsize::new(0)),
    });
    let emit_active = total_large_shards.min(pool.thread_count());
    pool.run_epoch_subset(
        control,
        Arc::new(EpochJob::BatchLargeEmit(Arc::clone(&emit_job))),
        emit_active,
    )?;

    let mut per_doc_html: Vec<Vec<String>> = shard_counts
        .iter()
        .map(|&n| vec![String::new(); n])
        .collect();
    let mut per_doc_outcomes: Vec<Vec<EmitOutcome>> = shard_counts
        .iter()
        .map(|&n| {
            vec![
                EmitOutcome {
                    spent: 0,
                    capped: true,
                };
                n
            ]
        })
        .collect();

    let mut drain_shards = |out: WorkerOutput| {
        if let WorkerOutput::BatchLargeShards(list) = out {
            for (large_slot, shard_idx, html, outc) in list {
                per_doc_html[large_slot][shard_idx] = html;
                per_doc_outcomes[large_slot][shard_idx] = outc;
            }
        }
    };
    if let Some(w0) = control.main_local.main_output.take() {
        drain_shards(w0);
    }
    for slot in pool.shared.slots.iter() {
        if let Some(w) = slot.output.lock().unwrap_or_else(|e| e.into_inner()).take() {
            drain_shards(w);
        }
    }

    // Per-doc reference-budget transaction + concatenation.
    let mut budget_replayed_shards = 0usize;
    for (large_slot, doc) in emit_job.docs.iter().enumerate() {
        let outcomes = &per_doc_outcomes[large_slot];
        let mut commit_end = 0usize;
        let mut committed_spent = 0usize;
        while commit_end < outcomes.len() {
            let outc = outcomes[commit_end];
            if outc.capped {
                break;
            }
            let Some(next_spent) = committed_spent.checked_add(outc.spent) else {
                break;
            };
            if next_spent > doc.doc_ref_limit {
                break;
            }
            committed_spent = next_spent;
            commit_end += 1;
        }
        let replayed = outcomes.len() - commit_end;
        if replayed > 0 {
            budget_replayed_shards += replayed;
            let replay_tasks: Vec<ShardTask> = emit_job
                .tasks
                .iter()
                .filter(|t| t.large_slot == large_slot && t.shard_idx >= commit_end)
                .map(|t| ShardTask {
                    chunk_idx: 0,
                    shard: t.shard,
                })
                .collect();
            let mut rem_budget = doc.doc_ref_limit - committed_spent;
            let slice = &arena[doc.start..doc.end];
            replay_suffix_serially(
                slice,
                options,
                gfm_mask,
                std::slice::from_ref(&doc.chunk),
                &doc.link_defs,
                &replay_tasks,
                &mut rem_budget,
                &mut control.main_local.emit_scratch,
                &mut per_doc_html[large_slot][commit_end..],
            );
        }
        outputs[doc.doc_idx] = concat_shards(&per_doc_html[large_slot]);
    }

    Ok((
        outputs,
        ParallelStats {
            tier: ExecutionTier::Batch,
            threads_used: pool.thread_count(),
            chunks_created: docs.len(),
            shards_emitted: (docs.len() - emit_job.docs.len()) + total_large_shards,
            budget_replayed_shards,
            fallback_bytes,
            ..ParallelStats::default()
        },
    ))
}

fn collect_batch_docs(pool: &ParallelPool, control: &mut PoolControl, outputs: &mut [String]) {
    if let Some(WorkerOutput::BatchDocs(done)) = control.main_local.main_output.take() {
        for (doc_idx, html) in done {
            outputs[doc_idx] = html;
        }
    }
    for slot in pool.shared.slots.iter() {
        if let Some(WorkerOutput::BatchDocs(done)) =
            slot.output.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            for (doc_idx, html) in done {
                outputs[doc_idx] = html;
            }
        }
    }
}
