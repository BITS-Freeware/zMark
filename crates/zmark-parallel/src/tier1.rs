//! Tier 1 (Phase-2 parallel leaf rendering, zero speculation) and shared
//! Stage-3 parallel shard emission + exact reference-budget transaction.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::extension::Options;
use zmark_core::stage1::TileSize;
use zmark_core::stage1::parallel_seam::{
    EmitOutcome, EmitScratch, GfmMask, ParsedChunk, TapeLinkDefs, TapeShard, merge_link_defs,
    reference_budget_for,
};

use crate::budget::AtomicReferenceBudget;
use crate::pool::{
    EpochJob, PaddedAtomicUsize, PanicPayloads, ParallelPool, PoolControl, SharedInput,
    WorkerLocal, WorkerOutput, WorkerSlot,
};
use crate::stats::{ExecutionTier, ParallelStats};

/// One depth-0 Stage-3 shard referencing `chunks[chunk_idx]`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShardTask {
    pub(crate) chunk_idx: usize,
    pub(crate) shard: TapeShard,
}

/// Immutable finalized document job shared across all workers during Stage 3.
pub(crate) struct EmitShardsJob {
    pub(crate) input: SharedInput,
    pub(crate) options: Options,
    pub(crate) gfm_mask: GfmMask,
    pub(crate) chunks: Vec<ParsedChunk>,
    pub(crate) link_defs: TapeLinkDefs,
    pub(crate) tasks: Vec<ShardTask>,
    pub(crate) doc_ref_limit: usize,
    pub(crate) budget: AtomicReferenceBudget,
    pub(crate) next_task: PaddedAtomicUsize,
}

/// Worker entry point for [`EpochJob::EmitShards`].
pub(crate) fn worker_emit_shards(
    job: &EmitShardsJob,
    local: &mut WorkerLocal,
    slot: Option<&WorkerSlot>,
) {
    let src = job.input.as_str();
    let total_tasks = job.tasks.len();
    let mut seed = if let Some(s) = slot {
        s.seed_out.lock().unwrap_or_else(|e| e.into_inner()).take()
    } else {
        local.out_pool.pop()
    };
    let lease = job.budget.lease();
    let mut produced: Vec<(usize, String, EmitOutcome)> = Vec::new();
    loop {
        let idx = job.next_task.0.fetch_add(1, Ordering::Relaxed);
        if idx >= total_tasks {
            break;
        }
        let task = job.tasks[idx];
        let mut out = seed.take().unwrap_or_default();
        out.clear();
        let outcome = job.chunks[task.chunk_idx].emit_shard(
            src,
            &job.options,
            job.gfm_mask,
            task.shard,
            &job.link_defs,
            job.doc_ref_limit,
            Some(&lease),
            &mut local.emit_scratch,
            &mut out,
        );
        produced.push((idx, out, outcome));
    }
    if let Some(unused) = seed {
        if let Some(s) = slot {
            *s.seed_out.lock().unwrap_or_else(|e| e.into_inner()) = Some(unused);
        } else {
            local.out_pool.push(unused);
        }
    }
    local.store_output(slot, WorkerOutput::Shards(produced));
}

/// Executes Tier 1 (serial Stage-1/2 block tape -> balanced depth-0 parallel
/// Stage-3 leaf rendering).
pub(crate) fn render_tier1(
    pool: &ParallelPool,
    control: &mut PoolControl,
    input: SharedInput,
    options: &Options,
    gfm_mask: GfmMask,
    _keep_chunks: bool,
) -> Result<Option<(Vec<String>, ParallelStats)>, PanicPayloads> {
    let src = input.as_str();
    let mut chunk = control.take_chunk();
    let parsed = chunk.parse(
        src,
        0..src.len(),
        true,
        false,
        options.nesting_limit(),
        gfm_mask,
        TileSize::default_for_target(),
    );
    if !parsed {
        control.return_chunk(chunk, pool.thread_count());
        return Ok(None);
    }

    let mut link_defs = std::mem::take(&mut control.reusable_defs);
    if !merge_link_defs(src, std::slice::from_ref(&chunk), &mut link_defs) {
        control.reusable_defs = link_defs;
        control.return_chunk(chunk, pool.thread_count());
        return Ok(None);
    }

    let shards = chunk.partition_root_ops(pool.thread_count());
    if shards.len() <= 1 {
        // Single root block (e.g., one giant blockquote or code fence): emit
        // directly on main thread without waking background workers.
        let doc_ref_limit = reference_budget_for(src.len());
        let mut out = String::new();
        if let Some(&sh) = shards.first() {
            let _ = chunk.emit_shard(
                src,
                options,
                gfm_mask,
                sh,
                &link_defs,
                doc_ref_limit,
                None,
                &mut control.main_local.emit_scratch,
                &mut out,
            );
        }
        control.reusable_defs = link_defs;
        control.return_chunk(chunk, pool.thread_count());
        return Ok(Some((
            vec![out],
            ParallelStats {
                tier: ExecutionTier::Serial,
                threads_used: 1,
                chunks_created: 1,
                shards_emitted: 1,
                ..ParallelStats::default()
            },
        )));
    }

    let tasks: Vec<ShardTask> = shards
        .into_iter()
        .map(|shard| ShardTask {
            chunk_idx: 0,
            shard,
        })
        .collect();

    let (outputs, replayed) = execute_stage3_shards(
        pool,
        control,
        input,
        options,
        gfm_mask,
        vec![chunk],
        link_defs,
        tasks,
    )?;

    let shards_emitted = outputs.len();
    Ok(Some((
        outputs,
        ParallelStats {
            tier: ExecutionTier::Tier1LeafParallel,
            threads_used: pool.thread_count(),
            chunks_created: 1,
            shards_emitted,
            budget_replayed_shards: replayed,
            ..ParallelStats::default()
        },
    )))
}

/// Shared Stage-3 parallel shard execution + reference-budget
/// transaction (commit longest doc-order valid prefix whose cumulative cost
/// fits; discard and serially replay remaining suffix with exact remaining
/// budget!).
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_stage3_shards(
    pool: &ParallelPool,
    control: &mut PoolControl,
    input: SharedInput,
    options: &Options,
    gfm_mask: GfmMask,
    chunks: Vec<ParsedChunk>,
    link_defs: TapeLinkDefs,
    tasks: Vec<ShardTask>,
) -> Result<(Vec<String>, usize), PanicPayloads> {
    let total_tasks = tasks.len();
    if total_tasks == 0 {
        control.reusable_defs = link_defs;
        for c in chunks {
            control.return_chunk(c, pool.thread_count().max(4));
        }
        return Ok((Vec::new(), 0));
    }

    // Pre-seed each active worker with a warm cleared `String` buffer so warm
    // calls avoid multi-thread `malloc`/`free` contention on shard outputs.
    if control.main_local.out_pool.is_empty() && !control.reusable_outs.is_empty() {
        let buf = control.take_out_buf();
        control.main_local.out_pool.push(buf);
    }
    for slot in pool.shared.slots.iter() {
        if control.reusable_outs.is_empty() {
            break;
        }
        let mut guard = slot.seed_out.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(control.take_out_buf());
        }
    }

    let doc_ref_limit = reference_budget_for(input.as_str().len());
    let emit_job = Arc::new(EmitShardsJob {
        input,
        options: options.clone(),
        gfm_mask,
        chunks,
        link_defs,
        tasks,
        doc_ref_limit,
        budget: AtomicReferenceBudget::new(doc_ref_limit),
        next_task: PaddedAtomicUsize(AtomicUsize::new(0)),
    });

    pool.run_epoch(
        control,
        Arc::new(EpochJob::EmitShards(Arc::clone(&emit_job))),
    )?;

    // Collect shard outputs and per-shard outcomes in deterministic index order.
    let mut outputs: Vec<String> = vec![String::new(); total_tasks];
    let mut outcomes: Vec<EmitOutcome> = vec![
        EmitOutcome {
            spent: 0,
            capped: true,
        };
        total_tasks
    ];

    if let Some(WorkerOutput::Shards(list)) = control.main_local.main_output.take() {
        for (idx, html, outc) in list {
            outputs[idx] = html;
            outcomes[idx] = outc;
        }
    }
    for slot in pool.shared.slots.iter() {
        if let Some(WorkerOutput::Shards(list)) =
            slot.output.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            for (idx, html, outc) in list {
                outputs[idx] = html;
                outcomes[idx] = outc;
            }
        }
    }

    // Reference-budget transaction (decision 0101):
    // Commit longest document-order prefix of completely valid (`!capped`)
    // shards whose cumulative expenditure fits within `doc_ref_limit`.
    let mut commit_end = 0usize;
    let mut committed_spent = 0usize;
    while commit_end < total_tasks {
        let outc = outcomes[commit_end];
        if outc.capped {
            break;
        }
        let Some(next_spent) = committed_spent.checked_add(outc.spent) else {
            break;
        };
        if next_spent > doc_ref_limit {
            break;
        }
        committed_spent = next_spent;
        commit_end += 1;
    }

    let replayed = total_tasks - commit_end;
    if replayed > 0 {
        let src = emit_job.input.as_str();
        let mut rem_budget = doc_ref_limit - committed_spent;
        replay_suffix_serially(
            src,
            &emit_job.options,
            emit_job.gfm_mask,
            &emit_job.chunks,
            &emit_job.link_defs,
            &emit_job.tasks[commit_end..],
            &mut rem_budget,
            &mut control.main_local.emit_scratch,
            &mut outputs[commit_end..],
        );
    }

    // Unwrap `emit_job` to return `ParsedChunk` and `TapeLinkDefs` capacities
    // to `PoolControl` (zero warm allocations!).
    if let Ok(owned) = Arc::try_unwrap(emit_job) {
        control.reusable_defs = owned.link_defs;
        let cap = pool.thread_count().max(4);
        for c in owned.chunks {
            control.return_chunk(c, cap);
        }
    }

    Ok((outputs, replayed))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn replay_suffix_serially(
    src: &str,
    options: &Options,
    gfm_mask: GfmMask,
    chunks: &[ParsedChunk],
    link_defs: &TapeLinkDefs,
    tasks: &[ShardTask],
    rem_budget: &mut usize,
    emit_scratch: &mut EmitScratch,
    outputs: &mut [String],
) {
    for (task, slot) in tasks.iter().zip(outputs.iter_mut()) {
        slot.clear();
        let outcome = chunks[task.chunk_idx].emit_shard(
            src,
            options,
            gfm_mask,
            task.shard,
            link_defs,
            *rem_budget,
            None,
            emit_scratch,
            slot,
        );
        *rem_budget = rem_budget.saturating_sub(outcome.spent);
    }
}
