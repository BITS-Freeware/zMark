//! `Main = Worker 0` hybrid spin-then-park thread pool with strict lifecycle,
//! panic-recovery, re-entrancy, and cache-line isolation guarantees.

use std::any::Any;
use std::cell::Cell;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use zmark_core::Session;
use zmark_core::extension::Options;
use zmark_core::parser::{InputTooLarge, check_input};
use zmark_core::stage1::parallel_seam::{
    EmitOutcome, EmitScratch, ParsedChunk, TapeLinkDefs, stage1_mode,
};

use crate::batch;
use crate::config::PoolConfig;
use crate::stats::{ExecutionTier, ParallelStats};
use crate::tier1::{self, EmitShardsJob};
use crate::tier2::{self, ParseChunksJob};

/// Worker-0 hot spin window in microseconds before sleeping on `done_cv`.
/// Calibrated above typical OS condvar wakeup latency so short straggling does
/// not incur a kernel sleep/wake round trip.
const W0_SPIN_US: u64 = 50;

/// Maximum retained byte capacity for pooled input staging buffers
/// (`PoolControl::input_buf` and `PoolControl::batch_arena`, `4 MiB`).
///
/// Inputs larger than this threshold use one-shot allocations dropped after
/// the call so a single oversized document or batch cannot permanently inflate
/// pool RSS. Clearing and dropping pooled buffers bounds memory retention and
/// does not provide cryptographic secure-erasure guarantees.
pub(crate) const MAX_RETAINED_INPUT_BYTES: usize = 4 * 1024 * 1024;

/// Maximum retained total byte capacity across `PoolControl::reusable_outs`
/// (`8 MiB`).
pub(crate) const MAX_RETAINED_OUT_TOTAL_BYTES: usize = 8 * 1024 * 1024;

/// Maximum retained byte capacity for any single shard buffer in
/// `PoolControl::reusable_outs` (`2 MiB`).
pub(crate) const MAX_RETAINED_SINGLE_OUT_BYTES: usize = 2 * 1024 * 1024;

/// Maximum retained backing capacity for any single reusable `ParsedChunk`
/// (`2 MiB`).
pub(crate) const MAX_RETAINED_SINGLE_CHUNK_BYTES: usize = 2 * 1024 * 1024;

/// Maximum retained total backing capacity across `PoolControl::reusable_chunks`
/// (`8 MiB`).
pub(crate) const MAX_RETAINED_CHUNKS_TOTAL_BYTES: usize = 8 * 1024 * 1024;

/// Maximum retained backing capacity for `PoolControl::reusable_defs` (`2 MiB`).
pub(crate) const MAX_RETAINED_DEFS_BYTES: usize = 2 * 1024 * 1024;

/// Maximum retained backing capacity for each worker's `EmitScratch` (`1 MiB`).
pub(crate) const MAX_RETAINED_EMIT_SCRATCH_BYTES: usize = 1024 * 1024;

/// Maximum retained backing capacity for each worker's persistent `Session`
/// (`4 MiB`).
pub(crate) const MAX_RETAINED_SESSION_BYTES: usize = 4 * 1024 * 1024;

const _: () = assert!(MAX_RETAINED_SINGLE_OUT_BYTES <= MAX_RETAINED_OUT_TOTAL_BYTES);
const _: () = assert!(MAX_RETAINED_SINGLE_CHUNK_BYTES <= MAX_RETAINED_CHUNKS_TOTAL_BYTES);

/// Collected panic payloads from one epoch (propagated outside locks).
pub(crate) type PanicPayloads = Vec<Box<dyn Any + Send>>;

/// Failure mode returned by [`ParallelPool::run_epoch_subset`].
#[derive(Debug)]
pub(crate) enum EpochError {
    /// The pool was already permanently retired before this epoch was admitted;
    /// zero workers were woken and callers degrade to lock-independent serial
    /// execution without panicking.
    RetiredBeforeDispatch,
    /// One or more panics or abnormal worker exits occurred while executing
    /// this epoch; propagated outside locks after draining the generation.
    Panicked(PanicPayloads),
}

/// Cache-line-isolated atomic counter (128 B = 1 line on Apple Silicon M-series
/// and 2 adjacent 64 B lines on x86-64 to defeat spatial-prefetcher sharing).
#[repr(align(128))]
pub(crate) struct PaddedAtomicUsize(pub(crate) AtomicUsize);

#[repr(align(128))]
pub(crate) struct PaddedAtomicBool(pub(crate) AtomicBool);

#[repr(align(128))]
pub(crate) struct PaddedAtomicU64(pub(crate) AtomicU64);

/// Shared read-only input source passed across epochs without `unsafe`.
#[derive(Clone)]
pub(crate) enum SharedInput {
    SharedStr(Arc<str>),
    PooledBuf(Arc<String>),
}

impl SharedInput {
    #[inline]
    pub(crate) fn as_str(&self) -> &str {
        match self {
            SharedInput::SharedStr(s) => s,
            SharedInput::PooledBuf(s) => s.as_str(),
        }
    }
}

/// Typed epoch work items executed by all `N` pool participants (`tid = 0..N`).
pub(crate) enum EpochJob {
    EmitShards(Arc<EmitShardsJob>),
    ParseChunks(Arc<ParseChunksJob>),
    BatchDocs(Arc<batch::BatchDocsJob>),
    BatchOverlap(Arc<batch::BatchOverlapJob>),
    BatchLargeEmit(Arc<batch::BatchLargeEmitJob>),
    #[cfg(test)]
    InjectPanic {
        panic_w0: bool,
        panic_tid: usize,
    },
    #[cfg(test)]
    TestProbe {
        w0_delay_us: u64,
        bg_delay_us: u64,
        ran_mask: Arc<AtomicU64>,
    },
    #[cfg(test)]
    InjectAbnormalExit {
        fail_tid: usize,
        fail_ms: u64,
        slow_tid: usize,
        slow_ms: u64,
        slow_finished: Arc<AtomicBool>,
    },
}

impl EpochJob {
    fn execute(&self, tid: usize, local: &mut WorkerLocal, slot: Option<&WorkerSlot>) {
        match self {
            EpochJob::EmitShards(job) => tier1::worker_emit_shards(job, local, slot),
            EpochJob::ParseChunks(job) => tier2::worker_parse_chunk(job, tid, local, slot),
            EpochJob::BatchDocs(job) => batch::worker_batch_docs(job, local, slot),
            EpochJob::BatchOverlap(job) => batch::worker_batch_overlap(job, local, slot),
            EpochJob::BatchLargeEmit(job) => batch::worker_batch_large_emit(job, local, slot),
            #[cfg(test)]
            EpochJob::InjectPanic {
                panic_w0,
                panic_tid,
            } => {
                if (tid == 0 && *panic_w0) || (tid > 0 && tid == *panic_tid) {
                    panic!("injected epoch worker panic on tid={tid}");
                }
            }
            #[cfg(test)]
            EpochJob::TestProbe {
                w0_delay_us,
                bg_delay_us,
                ran_mask,
            } => {
                let delay = if tid == 0 { *w0_delay_us } else { *bg_delay_us };
                if delay > 0 {
                    thread::sleep(Duration::from_micros(delay));
                }
                if tid < 64 {
                    ran_mask.fetch_or(1u64 << tid, Ordering::SeqCst);
                }
            }
            #[cfg(test)]
            EpochJob::InjectAbnormalExit {
                fail_tid,
                fail_ms,
                slow_tid,
                slow_ms,
                slow_finished,
            } => {
                if tid == *fail_tid && *fail_ms > 0 {
                    thread::sleep(Duration::from_millis(*fail_ms));
                }
                if tid == *slow_tid {
                    thread::sleep(Duration::from_millis(*slow_ms));
                    slow_finished.store(true, Ordering::SeqCst);
                }
            }
        }
    }
}

/// Per-worker 128 B-isolated dispatch, parking, and result handoff slot for
/// background workers `1..N`.
#[repr(align(128))]
pub(crate) struct WorkerSlot {
    /// Monotonic generation assigned to this worker (`0` = initial/idle).
    /// Inactive slots outside `0..active_bg` never have `wake_epoch` bumped.
    wake_epoch: AtomicU64,
    /// Last generation fully completed by this worker (written after dropping
    /// the job `Arc` and before decrementing `remaining`).
    done_epoch: AtomicU64,
    /// `true` while this worker is entering or parked on `park_cv`.
    parked: AtomicBool,
    /// `true` if this worker exited abnormally outside clean shutdown.
    dead: AtomicBool,
    park_mu: Mutex<()>,
    park_cv: Condvar,
    /// Uncontended per-slot generation-tagged job handoff.
    job: Mutex<Option<(u64, Arc<EpochJob>)>>,
    pub(crate) output: Mutex<Option<WorkerOutput>>,
    pub(crate) panic: Mutex<Option<Box<dyn Any + Send>>>,
    pub(crate) seed_chunk: Mutex<Option<ParsedChunk>>,
    #[cfg(test)]
    wakes: AtomicU64,
    #[cfg(test)]
    worker_resets: AtomicU64,
    #[cfg(test)]
    last_emit_scratch_bytes: AtomicUsize,
    #[cfg(test)]
    last_chunk_pool_bytes: AtomicUsize,
    #[cfg(test)]
    last_session_bytes: AtomicUsize,
}

const _: () = assert!(core::mem::align_of::<WorkerSlot>() == 128);

impl WorkerSlot {
    fn new() -> Self {
        Self {
            wake_epoch: AtomicU64::new(0),
            done_epoch: AtomicU64::new(0),
            parked: AtomicBool::new(false),
            dead: AtomicBool::new(false),
            park_mu: Mutex::new(()),
            park_cv: Condvar::new(),
            job: Mutex::new(None),
            output: Mutex::new(None),
            panic: Mutex::new(None),
            seed_chunk: Mutex::new(None),
            #[cfg(test)]
            wakes: AtomicU64::new(0),
            #[cfg(test)]
            worker_resets: AtomicU64::new(0),
            #[cfg(test)]
            last_emit_scratch_bytes: AtomicUsize::new(0),
            #[cfg(test)]
            last_chunk_pool_bytes: AtomicUsize::new(0),
            #[cfg(test)]
            last_session_bytes: AtomicUsize::new(0),
        }
    }
}

/// Typed output handed back by one background worker at the end of an epoch.
pub(crate) enum WorkerOutput {
    Shards(Vec<(usize, String, EmitOutcome)>),
    ParsedChunk {
        chunk_idx: usize,
        chunk: Box<ParsedChunk>,
        ok: bool,
    },
    BatchDocs(Vec<(usize, String)>),
    BatchOverlap {
        small_done: Vec<(usize, String)>,
        large_parsed: Vec<(usize, ParsedChunk, TapeLinkDefs, bool)>,
    },
    BatchLargeShards(Vec<(usize, usize, String, EmitOutcome)>),
}

/// Persistent thread-local reusable scratch owned exclusively by one worker.
pub(crate) struct WorkerLocal {
    pub(crate) session: Session,
    pub(crate) emit_scratch: EmitScratch,
    pub(crate) chunk_pool: Vec<ParsedChunk>,
    pub(crate) main_output: Option<WorkerOutput>,
}

impl WorkerLocal {
    pub(crate) fn new() -> Self {
        Self {
            session: Session::new(),
            emit_scratch: EmitScratch::new(),
            chunk_pool: Vec::new(),
            main_output: None,
        }
    }

    pub(crate) fn reset_after_panic(&mut self) {
        *self = Self::new();
    }

    /// Trims worker-local reusable scratch (`session`, `emit_scratch`, and
    /// `chunk_pool`) to their backing-capacity caps so expansion-heavy
    /// documents (`<= MAX_RETAINED_INPUT_BYTES`) cannot leave oversized
    /// allocations retained on Worker 0 or parked background workers.
    pub(crate) fn trim_to_caps(&mut self) {
        if self.session.retained_bytes() > MAX_RETAINED_SESSION_BYTES {
            self.session = Session::new();
        }
        if self.emit_scratch.retained_bytes() > MAX_RETAINED_EMIT_SCRATCH_BYTES {
            self.emit_scratch = EmitScratch::new();
        }
        if !self.chunk_pool.is_empty() {
            let max_pool_bytes = MAX_RETAINED_SINGLE_CHUNK_BYTES.saturating_mul(2);
            let mut kept_bytes = 0usize;
            self.chunk_pool.retain(|chunk| {
                let bytes = chunk.retained_bytes();
                if bytes <= MAX_RETAINED_SINGLE_CHUNK_BYTES
                    && kept_bytes.saturating_add(bytes) <= max_pool_bytes
                {
                    kept_bytes += bytes;
                    true
                } else {
                    false
                }
            });
            if self.chunk_pool.is_empty() && self.chunk_pool.capacity() > 0 {
                self.chunk_pool.shrink_to_fit();
            }
        }
    }

    #[inline]
    pub(crate) fn store_output(&mut self, slot: Option<&WorkerSlot>, out: WorkerOutput) {
        if let Some(s) = slot {
            *s.output.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
        } else {
            self.main_output = Some(out);
        }
    }
}

/// Shared synchronization block held by [`ParallelPool`] and all `N - 1`
/// background worker threads.
pub(crate) struct PoolShared {
    n_threads: usize,
    max_spin_us: u32,
    remaining: PaddedAtomicUsize,
    main_waiting: PaddedAtomicBool,
    started: PaddedAtomicUsize,
    stop: PaddedAtomicBool,
    worker_failed: PaddedAtomicBool,
    /// Monotonic counter bumped before dispatching an oversized epoch so every
    /// participating background worker replaces its `WorkerLocal` scratch
    /// immediately before parking.
    reset_gen: PaddedAtomicU64,
    done_mu: Mutex<()>,
    done_cv: Condvar,
    start_mu: Mutex<()>,
    start_cv: Condvar,
    pub(crate) slots: Box<[WorkerSlot]>,
}

/// Reusable state guarded by `ParallelPool::dispatch_lock`.
pub(crate) struct PoolControl {
    pub(crate) main_local: WorkerLocal,
    pub(crate) input_buf: Arc<String>,
    pub(crate) batch_arena: Arc<String>,
    pub(crate) reusable_chunks: Vec<ParsedChunk>,
    pub(crate) reusable_outs: Vec<String>,
    pub(crate) reusable_defs: TapeLinkDefs,
    pub(crate) reset_workers_after_epoch: bool,
    next_gen: u64,
}

impl PoolControl {
    fn new() -> Self {
        Self {
            main_local: WorkerLocal::new(),
            input_buf: Arc::new(String::new()),
            batch_arena: Arc::new(String::new()),
            reusable_chunks: Vec::new(),
            reusable_outs: Vec::new(),
            reusable_defs: TapeLinkDefs::new(),
            reset_workers_after_epoch: false,
            next_gen: 1,
        }
    }

    /// Returns a cleared reusable `String` buffer (or allocates an empty one).
    pub(crate) fn take_out_buf(&mut self) -> String {
        let mut s = self.reusable_outs.pop().unwrap_or_default();
        s.clear();
        s
    }

    /// Returns shard `String` capacities to `self.reusable_outs` after single-copy
    /// concatenation so subsequent warm calls perform zero shard `malloc`/`free`,
    /// while enforcing per-shard (`MAX_RETAINED_SINGLE_OUT_BYTES`) and total
    /// (`MAX_RETAINED_OUT_TOTAL_BYTES`) capacity caps.
    ///
    /// Clearing and dropping pooled buffers bounds memory retention and does not
    /// provide cryptographic secure-erasure guarantees.
    pub(crate) fn return_out_bufs(&mut self, bufs: Vec<String>, cap: usize) {
        let mut retained_bytes: usize = self.reusable_outs.iter().map(String::capacity).sum();
        for mut s in bufs.into_iter().rev() {
            if self.reusable_outs.len() >= cap {
                break;
            }
            let c = s.capacity();
            if c > MAX_RETAINED_SINGLE_OUT_BYTES
                || retained_bytes.saturating_add(c) > MAX_RETAINED_OUT_TOTAL_BYTES
            {
                continue;
            }
            s.clear();
            retained_bytes += c;
            self.reusable_outs.push(s);
        }
    }

    /// Recycles a caller's prior shard `String` buffers from `caller_chunks`
    /// into `self.reusable_outs` before dispatch while preserving
    /// `caller_chunks`'s `Vec` allocation and enforcing count, per-shard, and
    /// total retained byte caps. Pushes in reverse order so LIFO pops return
    /// shard `i`'s previous capacity to task `i`.
    pub(crate) fn recycle_caller_chunks(&mut self, caller_chunks: &mut Vec<String>, cap: usize) {
        let limit = cap.max(1);
        if caller_chunks.is_empty() {
            return;
        }
        let mut retained_bytes: usize = self.reusable_outs.iter().map(String::capacity).sum();
        for mut s in caller_chunks.drain(..).rev() {
            let c = s.capacity();
            if c > MAX_RETAINED_SINGLE_OUT_BYTES {
                continue;
            }
            while self.reusable_outs.len() >= limit
                || retained_bytes.saturating_add(c) > MAX_RETAINED_OUT_TOTAL_BYTES
            {
                if self.reusable_outs.is_empty() {
                    break;
                }
                let evicted = self.reusable_outs.remove(0);
                retained_bytes = retained_bytes.saturating_sub(evicted.capacity());
            }
            if self.reusable_outs.len() < limit
                && retained_bytes.saturating_add(c) <= MAX_RETAINED_OUT_TOTAL_BYTES
            {
                s.clear();
                retained_bytes += c;
                self.reusable_outs.push(s);
            }
        }
        if self.reusable_outs.capacity() > limit.saturating_mul(2) {
            self.reusable_outs.shrink_to(limit);
        }
    }

    /// Copies `src` into `self.input_buf` with zero heap allocation on warm
    /// calls whenever `src.len() <= MAX_RETAINED_INPUT_BYTES` and `Arc::get_mut`
    /// succeeds. Inputs larger than `MAX_RETAINED_INPUT_BYTES` use a one-shot
    /// `Arc<String>` without growing `self.input_buf`, and geometric growth past
    /// the cap is prevented so `self.input_buf.capacity()` never exceeds
    /// `MAX_RETAINED_INPUT_BYTES`.
    pub(crate) fn stage_input(&mut self, src: &str) -> SharedInput {
        if self.input_buf.capacity() > MAX_RETAINED_INPUT_BYTES {
            self.input_buf = Arc::new(String::new());
        }
        if src.len() > MAX_RETAINED_INPUT_BYTES {
            return SharedInput::PooledBuf(Arc::new(src.to_owned()));
        }
        if let Some(buf) = Arc::get_mut(&mut self.input_buf) {
            buf.clear();
            if buf.capacity() < src.len() {
                if buf.capacity().saturating_mul(2) > MAX_RETAINED_INPUT_BYTES {
                    buf.reserve_exact(src.len());
                } else {
                    buf.reserve(src.len());
                }
            }
            buf.push_str(src);
        } else {
            let mut fresh = String::with_capacity(src.len());
            fresh.push_str(src);
            self.input_buf = Arc::new(fresh);
        }
        if self.input_buf.capacity() > MAX_RETAINED_INPUT_BYTES {
            let mut exact = String::with_capacity(src.len());
            exact.push_str(src);
            self.input_buf = Arc::new(exact);
        }
        SharedInput::PooledBuf(Arc::clone(&self.input_buf))
    }

    /// Packs `docs` into one contiguous `Arc<String>` arena plus per-doc byte
    /// ranges. Reuses `self.batch_arena` when `total_bytes <= MAX_RETAINED_INPUT_BYTES`;
    /// larger batches allocate a one-shot local `Arc<String>` without touching
    /// `self.batch_arena`.
    pub(crate) fn stage_batch_arena(
        &mut self,
        docs: &[&str],
        total_bytes: usize,
    ) -> (Arc<String>, Vec<(usize, usize, usize)>) {
        if self.batch_arena.capacity() > MAX_RETAINED_INPUT_BYTES {
            self.batch_arena = Arc::new(String::new());
        }
        let mut offsets: Vec<(usize, usize, usize)> = Vec::with_capacity(docs.len());
        if total_bytes > MAX_RETAINED_INPUT_BYTES {
            let mut one_shot = String::with_capacity(total_bytes);
            for (i, &s) in docs.iter().enumerate() {
                let start = one_shot.len();
                one_shot.push_str(s);
                offsets.push((i, start, one_shot.len()));
            }
            return (Arc::new(one_shot), offsets);
        }
        if let Some(buf) = Arc::get_mut(&mut self.batch_arena) {
            buf.clear();
            if buf.capacity() < total_bytes {
                if buf.capacity().saturating_mul(2) > MAX_RETAINED_INPUT_BYTES {
                    buf.reserve_exact(total_bytes);
                } else {
                    buf.reserve(total_bytes);
                }
            }
            for (i, &s) in docs.iter().enumerate() {
                let start = buf.len();
                buf.push_str(s);
                offsets.push((i, start, buf.len()));
            }
        } else {
            let mut fresh = String::with_capacity(total_bytes);
            for (i, &s) in docs.iter().enumerate() {
                let start = fresh.len();
                fresh.push_str(s);
                offsets.push((i, start, fresh.len()));
            }
            self.batch_arena = Arc::new(fresh);
        }
        if self.batch_arena.capacity() > MAX_RETAINED_INPUT_BYTES {
            let mut exact = String::with_capacity(total_bytes);
            exact.push_str(&self.batch_arena);
            self.batch_arena = Arc::new(exact);
        }
        (Arc::clone(&self.batch_arena), offsets)
    }

    /// Releases retained scratch structures (`reusable_chunks`, `reusable_defs`,
    /// `main_local`, and per-slot `seed_chunk`s) after an oversized document or
    /// batch (`> MAX_RETAINED_INPUT_BYTES`).
    ///
    /// Clearing and dropping pooled buffers bounds memory retention and does not
    /// provide cryptographic secure-erasure guarantees.
    pub(crate) fn reset_oversized_scratch(&mut self, shared: &PoolShared) {
        self.reusable_chunks.clear();
        self.reusable_chunks.shrink_to_fit();
        self.reusable_defs = TapeLinkDefs::new();
        self.main_local = WorkerLocal::new();
        for slot in shared.slots.iter() {
            *slot.seed_chunk.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// Takes a cleared reusable [`ParsedChunk`] or allocates a fresh one.
    pub(crate) fn take_chunk(&mut self) -> ParsedChunk {
        let mut c = self.reusable_chunks.pop().unwrap_or_default();
        c.clear();
        c
    }

    /// Returns a [`ParsedChunk`] for capacity reuse on future calls only when
    /// its actual backing capacity fits within `MAX_RETAINED_SINGLE_CHUNK_BYTES`
    /// and total `reusable_chunks` capacity stays within
    /// `MAX_RETAINED_CHUNKS_TOTAL_BYTES` (and count `cap`).
    pub(crate) fn return_chunk(&mut self, mut chunk: ParsedChunk, cap: usize) {
        if self.reusable_chunks.len() >= cap {
            return;
        }
        let chunk_bytes = chunk.retained_bytes();
        if chunk_bytes > MAX_RETAINED_SINGLE_CHUNK_BYTES {
            return;
        }
        let existing_bytes: usize = self
            .reusable_chunks
            .iter()
            .map(ParsedChunk::retained_bytes)
            .sum();
        if existing_bytes.saturating_add(chunk_bytes) > MAX_RETAINED_CHUNKS_TOTAL_BYTES {
            return;
        }
        chunk.clear();
        self.reusable_chunks.push(chunk);
    }

    /// Returns a [`TapeLinkDefs`] table for reuse if its backing capacity fits
    /// within `MAX_RETAINED_DEFS_BYTES`; otherwise drops it and resets
    /// `self.reusable_defs` to an empty table.
    pub(crate) fn return_defs(&mut self, defs: TapeLinkDefs) {
        if defs.retained_bytes() <= MAX_RETAINED_DEFS_BYTES {
            self.reusable_defs = defs;
        } else {
            drop(defs);
            self.reusable_defs = TapeLinkDefs::new();
        }
    }

    /// Drops any oversized `seed_chunk` left in a background worker slot and
    /// trims `main_local` to its backing-capacity caps.
    pub(crate) fn trim_scratch_to_caps(&mut self, shared: &PoolShared) {
        self.main_local.trim_to_caps();
        for slot in shared.slots.iter() {
            let mut seed = slot.seed_chunk.lock().unwrap_or_else(|e| e.into_inner());
            if seed
                .as_ref()
                .is_some_and(|c| c.retained_bytes() > MAX_RETAINED_SINGLE_CHUNK_BYTES)
            {
                *seed = None;
            }
        }
    }
}

// Re-entrancy nesting counter: catches `A -> A`, `A -> B -> A`, and any nested
// pool invocation from inside a user callback/worker so nested calls always
// degrade to lock-independent serial execution instead of deadlocking.
thread_local! {
    static IN_POOL_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct TlsDepthGuard;

impl TlsDepthGuard {
    #[inline]
    fn enter() -> Self {
        IN_POOL_DEPTH.with(|d| d.set(d.get() + 1));
        Self
    }
}

impl Drop for TlsDepthGuard {
    #[inline]
    fn drop(&mut self) {
        IN_POOL_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

#[inline]
fn in_nested_pool_call() -> bool {
    IN_POOL_DEPTH.with(|d| d.get() > 0)
}

/// RAII construction guard that cleanly stops, wakes, and joins all
/// already-spawned worker threads if spawning worker `k` returns `Err`.
struct SpawnGuard<'a> {
    shared: &'a PoolShared,
    handles: Vec<JoinHandle<()>>,
    armed: bool,
}

impl Drop for SpawnGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        shutdown_workers(self.shared, &mut self.handles);
    }
}

/// Worker-lifetime guard: if a background thread ever unwinds out of
/// `worker_main` while `!stop`, marks its slot dead, permanently retires the
/// pool via `worker_failed`, and wakes Worker 0 under `done_mu`.
struct WorkerAliveGuard<'a> {
    shared: &'a PoolShared,
    slot: &'a WorkerSlot,
}

impl Drop for WorkerAliveGuard<'_> {
    fn drop(&mut self) {
        if !self.shared.stop.0.load(Ordering::SeqCst) {
            self.slot.dead.store(true, Ordering::SeqCst);
            self.shared.worker_failed.0.store(true, Ordering::SeqCst);
            let _g = self
                .shared
                .done_mu
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.shared.done_cv.notify_one();
        }
    }
}

/// RAII worker-side guard installed BEFORE taking `slot.job` so every
/// participating background worker unconditionally decrements `remaining` via
/// `SeqCst`, publishes `done_epoch`, and synchronizes both normal last-worker
/// and abnormal failure wakeups under `done_mu`.
struct EpochFinishGuard<'a> {
    shared: &'a PoolShared,
    slot: &'a WorkerSlot,
    epoch_gen: u64,
    completed: bool,
}

impl Drop for EpochFinishGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        let failed = !self.completed;
        if failed {
            self.slot.dead.store(true, Ordering::SeqCst);
            self.shared.worker_failed.0.store(true, Ordering::SeqCst);
        }
        self.slot.done_epoch.store(self.epoch_gen, Ordering::SeqCst);
        let prev = self.shared.remaining.0.fetch_sub(1, Ordering::SeqCst);
        let should_notify =
            prev == 1 || failed || self.shared.worker_failed.0.load(Ordering::SeqCst);
        if should_notify && self.shared.main_waiting.0.load(Ordering::SeqCst) {
            let _g = self
                .shared
                .done_mu
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.shared.done_cv.notify_one();
        }
    }
}

fn shutdown_workers(shared: &PoolShared, handles: &mut Vec<JoinHandle<()>>) {
    shared.stop.0.store(true, Ordering::SeqCst);
    for slot in shared.slots.iter() {
        slot.wake_epoch.fetch_add(1, Ordering::SeqCst);
        let _guard = slot.park_mu.lock().unwrap_or_else(|e| e.into_inner());
        slot.park_cv.notify_one();
    }
    for handle in handles.drain(..) {
        let _ = handle.join();
    }
}

fn worker_main(shared: Arc<PoolShared>, tid: usize) {
    let mut local = WorkerLocal::new();
    let slot = &shared.slots[tid - 1];
    let _alive = WorkerAliveGuard {
        shared: &shared,
        slot,
    };
    // Initialize `seen_epoch` to `0` BEFORE startup acknowledgement so a
    // late-starting worker can never miss generation 1.
    let mut seen_epoch: u64 = 0;
    let mut seen_reset_gen: u64 = 0;

    // Startup acknowledgement (Gate C).
    {
        let _g = shared.start_mu.lock().unwrap_or_else(|e| e.into_inner());
        shared.started.0.fetch_add(1, Ordering::Release);
        shared.start_cv.notify_all();
    }

    let spin_budget = Duration::from_micros(u64::from(shared.max_spin_us));

    loop {
        // 1. Real wall-clock hybrid spin on this worker's isolated cache line.
        let mut cur = slot.wake_epoch.load(Ordering::Acquire);
        if cur == seen_epoch && !shared.stop.0.load(Ordering::Acquire) && shared.max_spin_us > 0 {
            let deadline = Instant::now() + spin_budget;
            let mut batch_spins = 0u32;
            while cur == seen_epoch && !shared.stop.0.load(Ordering::Acquire) {
                core::hint::spin_loop();
                batch_spins += 1;
                if batch_spins >= 256 {
                    batch_spins = 0;
                    if Instant::now() >= deadline {
                        break;
                    }
                }
                cur = slot.wake_epoch.load(Ordering::Acquire);
            }
        }

        // 2. Race-free SeqCst per-slot park (inactive workers stay parked).
        if cur == seen_epoch && !shared.stop.0.load(Ordering::Acquire) {
            let mut guard = slot.park_mu.lock().unwrap_or_else(|e| e.into_inner());
            slot.parked.store(true, Ordering::SeqCst);
            while {
                cur = slot.wake_epoch.load(Ordering::SeqCst);
                cur == seen_epoch && !shared.stop.0.load(Ordering::SeqCst)
            } {
                guard = slot.park_cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            slot.parked.store(false, Ordering::SeqCst);
            drop(guard);
        }

        if shared.stop.0.load(Ordering::Acquire) {
            return;
        }
        seen_epoch = cur;
        #[cfg(test)]
        slot.wakes.fetch_add(1, Ordering::Relaxed);

        // Install completion guard FIRST before touching slot.job or user work.
        let mut finish = EpochFinishGuard {
            shared: &shared,
            slot,
            epoch_gen: seen_epoch,
            completed: false,
        };
        let _tls = TlsDepthGuard::enter();

        #[cfg(test)]
        let mut trigger_abnormal_exit = false;

        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            let taken = slot.job.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some((job_gen, job)) = taken {
                debug_assert_eq!(job_gen, seen_epoch);
                if job_gen == seen_epoch {
                    #[cfg(test)]
                    if let EpochJob::InjectAbnormalExit { fail_tid, .. } = &*job {
                        if tid == *fail_tid {
                            trigger_abnormal_exit = true;
                        }
                    }
                    job.execute(tid, &mut local, Some(slot));
                }
                // Drop `Arc<EpochJob>` explicitly BEFORE `finish` signals completion.
                drop(job);
            }
        }));
        if let Err(payload) = caught {
            local.reset_after_panic();
            *slot.panic.lock().unwrap_or_else(|e| e.into_inner()) = Some(payload);
        }
        let cur_reset = shared.reset_gen.0.load(Ordering::Acquire);
        if cur_reset != seen_reset_gen {
            seen_reset_gen = cur_reset;
            local = WorkerLocal::new();
            #[cfg(test)]
            slot.worker_resets.fetch_add(1, Ordering::Relaxed);
        } else {
            local.trim_to_caps();
        }
        {
            let mut seed = slot.seed_chunk.lock().unwrap_or_else(|e| e.into_inner());
            if seed
                .as_ref()
                .is_some_and(|c| c.retained_bytes() > MAX_RETAINED_SINGLE_CHUNK_BYTES)
            {
                *seed = None;
            }
        }
        #[cfg(test)]
        {
            slot.last_emit_scratch_bytes
                .store(local.emit_scratch.retained_bytes(), Ordering::Relaxed);
            slot.last_chunk_pool_bytes.store(
                local
                    .chunk_pool
                    .iter()
                    .map(ParsedChunk::retained_bytes)
                    .sum(),
                Ordering::Relaxed,
            );
            slot.last_session_bytes
                .store(local.session.retained_bytes(), Ordering::Relaxed);
        }
        #[cfg(test)]
        if trigger_abnormal_exit {
            panic!("injected abnormal worker exit without finish.completed");
        }
        finish.completed = true;
        drop(_tls);
        drop(finish);
    }
}

#[cfg(test)]
struct DispatchLockTestHook {
    mu: Mutex<bool>,
    cv: Condvar,
    occupied_observed: AtomicBool,
}

/// Reusable native thread pool using the calling thread as Worker 0 plus
/// `N - 1` hybrid spin-then-park background workers.
pub struct ParallelPool {
    config: PoolConfig,
    pub(crate) shared: Arc<PoolShared>,
    pub(crate) dispatch_lock: Mutex<PoolControl>,
    #[cfg(test)]
    lock_hook: Mutex<Option<Arc<DispatchLockTestHook>>>,
    handles: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for ParallelPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParallelPool")
            .field("threads", &self.shared.n_threads)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Drop for ParallelPool {
    fn drop(&mut self) {
        shutdown_workers(&self.shared, &mut self.handles);
    }
}

impl ParallelPool {
    /// Constructs a pool with `config`, returning `Err` if any OS worker
    /// thread fails to spawn (cleanly stopping, waking, and joining any
    /// already-created threads on partial failure).
    ///
    /// # Errors
    /// Returns the underlying [`io::Error`] if spawning any background thread
    /// fails.
    pub fn try_new(config: PoolConfig) -> io::Result<Self> {
        let n_threads = config.resolved_threads().max(1);
        let bg = n_threads - 1;
        let slots: Box<[WorkerSlot]> = (0..bg).map(|_| WorkerSlot::new()).collect();
        let shared = Arc::new(PoolShared {
            n_threads,
            max_spin_us: config.spin_us(),
            remaining: PaddedAtomicUsize(AtomicUsize::new(0)),
            main_waiting: PaddedAtomicBool(AtomicBool::new(false)),
            started: PaddedAtomicUsize(AtomicUsize::new(0)),
            stop: PaddedAtomicBool(AtomicBool::new(false)),
            worker_failed: PaddedAtomicBool(AtomicBool::new(false)),
            reset_gen: PaddedAtomicU64(AtomicU64::new(0)),
            done_mu: Mutex::new(()),
            done_cv: Condvar::new(),
            start_mu: Mutex::new(()),
            start_cv: Condvar::new(),
            slots,
        });

        let mut guard = SpawnGuard {
            shared: &shared,
            handles: Vec::with_capacity(bg),
            armed: true,
        };
        for tid in 1..n_threads {
            let shared_clone = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("zmark-par-{tid}"))
                .spawn(move || worker_main(shared_clone, tid))?;
            guard.handles.push(handle);
        }

        // Wait for startup acknowledgement from every spawned worker.
        if bg > 0 {
            let mut start_g = shared.start_mu.lock().unwrap_or_else(|e| e.into_inner());
            while shared.started.0.load(Ordering::Acquire) < bg {
                start_g = shared
                    .start_cv
                    .wait(start_g)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }

        guard.armed = false;
        let handles = std::mem::take(&mut guard.handles);
        drop(guard);

        Ok(Self {
            config,
            shared,
            dispatch_lock: Mutex::new(PoolControl::new()),
            #[cfg(test)]
            lock_hook: Mutex::new(None),
            handles,
        })
    }

    /// Constructs a pool with `config`, panicking if OS thread creation fails.
    ///
    /// Prefer [`try_new`](Self::try_new) when thread-creation failures must be
    /// handled gracefully.
    #[must_use]
    pub fn new(config: PoolConfig) -> Self {
        Self::try_new(config).expect("failed to spawn zmark-parallel worker thread")
    }

    /// Total active threads (`1` calling thread + `N - 1` background workers).
    #[must_use]
    #[inline]
    pub fn thread_count(&self) -> usize {
        self.shared.n_threads
    }

    #[inline]
    pub(crate) fn config(&self) -> &PoolConfig {
        &self.config
    }

    #[inline]
    pub(crate) fn is_healthy_parallel(&self) -> bool {
        self.shared.n_threads > 1
            && !self.shared.worker_failed.0.load(Ordering::Acquire)
            && !in_nested_pool_call()
    }

    #[cfg(not(test))]
    #[inline]
    pub(crate) fn lock_dispatch(&self) -> std::sync::MutexGuard<'_, PoolControl> {
        self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn lock_dispatch(&self) -> std::sync::MutexGuard<'_, PoolControl> {
        let hook = self
            .lock_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(h) = hook {
            match self.dispatch_lock.try_lock() {
                Ok(guard) => {
                    let mut ready = h.mu.lock().unwrap_or_else(|e| e.into_inner());
                    *ready = true;
                    h.cv.notify_all();
                    return guard;
                }
                Err(std::sync::TryLockError::WouldBlock) => {
                    h.occupied_observed.store(true, Ordering::SeqCst);
                    let mut ready = h.mu.lock().unwrap_or_else(|e| e.into_inner());
                    *ready = true;
                    h.cv.notify_all();
                    drop(ready);
                }
                Err(std::sync::TryLockError::Poisoned(e)) => {
                    h.occupied_observed.store(true, Ordering::SeqCst);
                    let mut ready = h.mu.lock().unwrap_or_else(|e| e.into_inner());
                    *ready = true;
                    h.cv.notify_all();
                    return e.into_inner();
                }
            }
        }
        self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Returns `true` when every participating background slot `0..active_bg`
    /// has finished generation `gen` (or exited abnormally on the failure
    /// retirement path), guaranteeing no surviving worker still accesses
    /// `job`, `input_buf`, or its slot buffers.
    #[inline]
    fn generation_drained(&self, active_bg: usize, epoch_gen: u64) -> bool {
        if self.shared.remaining.0.load(Ordering::SeqCst) == 0 {
            return true;
        }
        if !self.shared.worker_failed.0.load(Ordering::SeqCst) {
            return false;
        }
        self.shared.slots[..active_bg].iter().all(|slot| {
            slot.done_epoch.load(Ordering::SeqCst) >= epoch_gen || slot.dead.load(Ordering::SeqCst)
        })
    }

    /// Publishes `job` to all `N - 1` background workers and runs Worker 0.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn run_epoch(
        &self,
        control: &mut PoolControl,
        job: Arc<EpochJob>,
    ) -> Result<(), EpochError> {
        self.run_epoch_subset(control, job, self.shared.n_threads)
    }

    /// Publishes `job` to only `active_threads - 1` background slots
    /// (`0..active_bg`) using a monotonic generation tag, runs Worker 0 on the
    /// calling thread, drains all participating slots via a `50 µs` hot spin
    /// followed by a `SeqCst` `done_cv` handshake, and collects any panic
    /// payloads outside locks.
    ///
    /// Inactive slots `active_bg..bg` never have `wake_epoch` updated and
    /// remain parked. If the pool was already retired before dispatch, returns
    /// [`EpochError::RetiredBeforeDispatch`] without waking any worker. If any
    /// worker exits abnormally (`worker_failed`) during execution, all
    /// surviving participating workers of `epoch_gen` are drained before
    /// returning [`EpochError::Panicked`] and the pool is permanently retired
    /// to serial fallback.
    pub(crate) fn run_epoch_subset(
        &self,
        control: &mut PoolControl,
        job: Arc<EpochJob>,
        active_threads: usize,
    ) -> Result<(), EpochError> {
        let active_bg = active_threads.clamp(1, self.shared.n_threads) - 1;
        let _tls = TlsDepthGuard::enter();

        control.main_local.main_output = None;
        if active_bg == 0 {
            let w0 = panic::catch_unwind(AssertUnwindSafe(|| {
                job.execute(0, &mut control.main_local, None);
            }));
            drop(job);
            if let Err(p) = w0 {
                control.main_local.reset_after_panic();
                control.main_local.main_output = None;
                return Err(EpochError::Panicked(vec![p]));
            }
            control.main_local.trim_to_caps();
            return Ok(());
        }

        if self.shared.worker_failed.0.load(Ordering::Acquire) {
            drop(job);
            return Err(EpochError::RetiredBeforeDispatch);
        }

        let epoch_gen = control.next_gen;
        control.next_gen = control
            .next_gen
            .checked_add(1)
            .expect("epoch generation overflow");

        for slot in &self.shared.slots[..active_bg] {
            *slot.output.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *slot.panic.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }

        if control.reset_workers_after_epoch {
            self.shared.reset_gen.0.fetch_add(1, Ordering::Release);
        }
        self.shared.remaining.0.store(active_bg, Ordering::Release);
        for slot in &self.shared.slots[..active_bg] {
            *slot.job.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((epoch_gen, Arc::clone(&job)));
            slot.wake_epoch.store(epoch_gen, Ordering::SeqCst);
            if slot.parked.load(Ordering::SeqCst) {
                let _g = slot.park_mu.lock().unwrap_or_else(|e| e.into_inner());
                slot.park_cv.notify_one();
            }
        }

        // Execute Worker 0 on the calling thread inside `catch_unwind`.
        let w0 = panic::catch_unwind(AssertUnwindSafe(|| {
            job.execute(0, &mut control.main_local, None);
        }));
        if w0.is_ok() {
            control.main_local.trim_to_caps();
        }

        // Stage 1: calibrated 50 µs hot spin (0 syscalls on normal completion).
        if self.shared.remaining.0.load(Ordering::Acquire) > 0
            && !self.shared.worker_failed.0.load(Ordering::Acquire)
        {
            let deadline = Instant::now() + Duration::from_micros(W0_SPIN_US);
            let mut batch_spins = 0u32;
            while self.shared.remaining.0.load(Ordering::Acquire) > 0
                && !self.shared.worker_failed.0.load(Ordering::Acquire)
            {
                core::hint::spin_loop();
                batch_spins += 1;
                if batch_spins >= 256 {
                    batch_spins = 0;
                    if Instant::now() >= deadline {
                        break;
                    }
                }
            }
        }

        // Stage 2: preemption-safe SeqCst sleep until the entire generation is
        // drained (every participating slot completed `epoch_gen` or died).
        if !self.generation_drained(active_bg, epoch_gen) {
            let mut g = self
                .shared
                .done_mu
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.shared.main_waiting.0.store(true, Ordering::SeqCst);
            while !self.generation_drained(active_bg, epoch_gen) {
                g = self
                    .shared
                    .done_cv
                    .wait(g)
                    .unwrap_or_else(|e| e.into_inner());
            }
            self.shared.main_waiting.0.store(false, Ordering::SeqCst);
            drop(g);
        }

        let failed = self.shared.worker_failed.0.load(Ordering::Acquire);
        if failed {
            for slot in &self.shared.slots[..active_bg] {
                *slot.job.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        drop(job);

        let mut panics: Vec<Box<dyn Any + Send>> = Vec::new();
        if let Err(p) = w0 {
            control.main_local.reset_after_panic();
            panics.push(p);
        }
        for slot in &self.shared.slots[..active_bg] {
            if let Some(p) = slot.panic.lock().unwrap_or_else(|e| e.into_inner()).take() {
                panics.push(p);
            }
        }
        if failed && panics.is_empty() {
            panics.push(Box::new(
                "zmark-parallel background worker exited abnormally",
            ));
        }
        if !panics.is_empty() {
            // Drain any partial outputs before propagating.
            control.main_local.main_output = None;
            for slot in &self.shared.slots[..active_bg] {
                *slot.output.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            return Err(EpochError::Panicked(panics));
        }
        Ok(())
    }

    /// Propagates the first panic payload AFTER releasing `dispatch_lock` and
    /// dropping any secondary panic payloads outside locks.
    #[cold]
    pub(crate) fn propagate_panics_outside_lock(mut panics: PanicPayloads) -> ! {
        let first = panics.remove(0);
        // Drop secondary panic payloads outside locks (their destructors can
        // themselves panic).
        drop(panics);
        panic::resume_unwind(first);
    }

    /// Runs a single document serially on lock-independent scratch (never
    /// holding `dispatch_lock`, safe for arbitrary extensions, highlighters,
    /// and re-entrant calls), writing into `out` while preserving its capacity.
    fn run_serial_unlocked_into(
        src: &str,
        options: &Options,
        fallback_bytes: usize,
        out: &mut String,
    ) -> Result<ParallelStats, InputTooLarge> {
        let mut session = Session::new();
        let html = session.to_html(src, options)?;
        out.clear();
        out.reserve(html.len());
        out.push_str(html);
        Ok(ParallelStats {
            tier: ExecutionTier::Serial,
            threads_used: 1,
            chunks_created: 1,
            shards_emitted: 1,
            fallback_bytes,
            ..ParallelStats::default()
        })
    }

    /// Runs a single document serially on lock-independent scratch (never
    /// holding `dispatch_lock`, safe for arbitrary extensions, highlighters,
    /// and re-entrant calls).
    fn run_serial_unlocked(
        src: &str,
        options: &Options,
        fallback_bytes: usize,
    ) -> Result<(String, ParallelStats), InputTooLarge> {
        let mut out = String::new();
        let stats = Self::run_serial_unlocked_into(src, options, fallback_bytes, &mut out)?;
        Ok((out, stats))
    }

    /// Converts one Markdown document to HTML (`String`), selecting Serial,
    /// Tier 1, or Tier 2 automatically while guaranteeing byte-for-byte parity
    /// with [`zmark_core::Session::to_html`].
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html(&self, src: &str, options: &Options) -> Result<String, InputTooLarge> {
        let (html, _) = self.to_html_with_stats(src, options)?;
        Ok(html)
    }

    /// Converts one Markdown document to HTML (`String`) and returns execution
    /// telemetry ([`ParallelStats`]).
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_with_stats(
        &self,
        src: &str,
        options: &Options,
    ) -> Result<(String, ParallelStats), InputTooLarge> {
        let mut out = String::new();
        let stats = self.to_html_into_with_stats(src, options, &mut out)?;
        Ok((out, stats))
    }

    /// Converts one Markdown document to HTML into the caller-supplied
    /// reusable buffer `out`, clearing previous contents while preserving
    /// allocated capacity to eliminate repeated page faults on warm calls.
    ///
    /// On [`Err(InputTooLarge)`](InputTooLarge), `out` is cleared.
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_into(
        &self,
        src: &str,
        options: &Options,
        out: &mut String,
    ) -> Result<(), InputTooLarge> {
        let _ = self.to_html_into_with_stats(src, options, out)?;
        Ok(())
    }

    /// Converts one Markdown document to HTML into the caller-supplied
    /// reusable buffer `out` and returns execution telemetry
    /// ([`ParallelStats`]).
    ///
    /// Assembles shards into `out` completely outside pool locks and returns
    /// internal shard buffers to the pool afterward.
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_into_with_stats(
        &self,
        src: &str,
        options: &Options,
        out: &mut String,
    ) -> Result<ParallelStats, InputTooLarge> {
        out.clear();
        check_input(src, options)?;
        let Some(mode) = stage1_mode(options) else {
            return Self::run_serial_unlocked_into(src, options, src.len(), out);
        };
        if !self.is_healthy_parallel() || src.len() < self.config.tier1_threshold() {
            return Self::run_serial_unlocked_into(src, options, 0, out);
        }
        let gfm_mask = mode.gfm_mask();
        let oversized = src.len() > MAX_RETAINED_INPUT_BYTES;
        let outcome = {
            let mut control = self.lock_dispatch();
            if !self.is_healthy_parallel() {
                Err(EpochError::RetiredBeforeDispatch)
            } else {
                control.reset_workers_after_epoch = oversized;
                let shared_input = control.stage_input(src);
                let res = if src.len() >= self.config.tier2_threshold() {
                    tier2::render_tier2(
                        self,
                        &mut control,
                        shared_input,
                        options,
                        gfm_mask,
                        None,
                        false,
                    )
                } else {
                    tier1::render_tier1(self, &mut control, shared_input, options, gfm_mask, false)
                };
                control.reset_workers_after_epoch = false;
                if oversized {
                    control.reset_oversized_scratch(&self.shared);
                } else {
                    control.trim_scratch_to_caps(&self.shared);
                }
                res
            }
        };
        match outcome {
            Ok(Some((shards, stats))) => {
                concat_shards_into(&shards, out);
                let mut control = self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                let cap = self.thread_count().max(4) * 2;
                control.return_out_bufs(shards, cap);
                Ok(stats)
            }
            Ok(None) => Self::run_serial_unlocked_into(src, options, src.len(), out),
            Err(EpochError::RetiredBeforeDispatch) => {
                Self::run_serial_unlocked_into(src, options, 0, out)
            }
            Err(EpochError::Panicked(panics)) => Self::propagate_panics_outside_lock(panics),
        }
    }

    /// Zero-input-copy variant of [`to_html`](Self::to_html) when the caller
    /// already holds `Arc<str>`.
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_shared(
        &self,
        src: Arc<str>,
        options: &Options,
    ) -> Result<String, InputTooLarge> {
        check_input(&src, options)?;
        let Some(mode) = stage1_mode(options) else {
            return Ok(Self::run_serial_unlocked(&src, options, src.len())?.0);
        };
        if !self.is_healthy_parallel() || src.len() < self.config.tier1_threshold() {
            return Ok(Self::run_serial_unlocked(&src, options, 0)?.0);
        }
        let gfm_mask = mode.gfm_mask();
        let oversized = src.len() > MAX_RETAINED_INPUT_BYTES;
        let outcome = {
            let mut control = self.lock_dispatch();
            if !self.is_healthy_parallel() {
                Err(EpochError::RetiredBeforeDispatch)
            } else {
                control.reset_workers_after_epoch = oversized;
                let shared_input = SharedInput::SharedStr(Arc::clone(&src));
                let res = if src.len() >= self.config.tier2_threshold() {
                    tier2::render_tier2(
                        self,
                        &mut control,
                        shared_input,
                        options,
                        gfm_mask,
                        None,
                        false,
                    )
                } else {
                    tier1::render_tier1(self, &mut control, shared_input, options, gfm_mask, false)
                };
                control.reset_workers_after_epoch = false;
                if oversized {
                    control.reset_oversized_scratch(&self.shared);
                } else {
                    control.trim_scratch_to_caps(&self.shared);
                }
                res
            }
        };
        match outcome {
            Ok(Some((shards, _))) => {
                let html = concat_shards(&shards);
                let mut control = self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                let cap = self.thread_count().max(4) * 2;
                control.return_out_bufs(shards, cap);
                Ok(html)
            }
            Ok(None) => Ok(Self::run_serial_unlocked(&src, options, src.len())?.0),
            Err(EpochError::RetiredBeforeDispatch) => {
                Ok(Self::run_serial_unlocked(&src, options, 0)?.0)
            }
            Err(EpochError::Panicked(panics)) => Self::propagate_panics_outside_lock(panics),
        }
    }

    /// Zero-concatenation variant returning ordered HTML shard strings whose
    /// concatenation equals [`to_html`](Self::to_html) byte-for-byte.
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_chunks(
        &self,
        src: &str,
        options: &Options,
    ) -> Result<Vec<String>, InputTooLarge> {
        let (chunks, _) = self.to_html_chunks_with_stats(src, options)?;
        Ok(chunks)
    }

    /// Zero-concatenation variant with execution telemetry.
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_chunks_with_stats(
        &self,
        src: &str,
        options: &Options,
    ) -> Result<(Vec<String>, ParallelStats), InputTooLarge> {
        let mut chunks = Vec::new();
        let stats = self.to_html_chunks_into_with_stats(src, options, &mut chunks)?;
        Ok((chunks, stats))
    }

    /// Zero-concatenation reusable-buffer variant writing ordered HTML shards
    /// into `out` whose concatenation equals [`to_html`](Self::to_html)
    /// byte-for-byte.
    ///
    /// Recycles any prior shard capacities from `out` back into the pool
    /// before dispatch so repeated calls avoid warm shard allocations and
    /// concatenation copies. Callers writing to an OS stream or socket can
    /// pass the returned chunks to a vectored `IoSlice` write loop outside
    /// `zmark-parallel`.
    ///
    /// On [`Err(InputTooLarge)`](InputTooLarge), `out` is cleared.
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_chunks_into(
        &self,
        src: &str,
        options: &Options,
        out: &mut Vec<String>,
    ) -> Result<(), InputTooLarge> {
        let _ = self.to_html_chunks_into_with_stats(src, options, out)?;
        Ok(())
    }

    /// Zero-concatenation reusable-buffer variant with execution telemetry.
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    pub fn to_html_chunks_into_with_stats(
        &self,
        src: &str,
        options: &Options,
        out: &mut Vec<String>,
    ) -> Result<ParallelStats, InputTooLarge> {
        if let Err(err) = check_input(src, options) {
            out.clear();
            return Err(err);
        }
        let run_serial_chunk = |fallback_bytes: usize, out: &mut Vec<String>| {
            if out.is_empty() {
                out.push(String::new());
            } else {
                out.truncate(1);
            }
            Self::run_serial_unlocked_into(src, options, fallback_bytes, &mut out[0])
        };
        let Some(mode) = stage1_mode(options) else {
            return run_serial_chunk(src.len(), out);
        };
        if !self.is_healthy_parallel() || src.len() < self.config.tier1_threshold() {
            return run_serial_chunk(0, out);
        }
        let gfm_mask = mode.gfm_mask();
        let cap = self.thread_count().max(4) * 2;
        let oversized = src.len() > MAX_RETAINED_INPUT_BYTES;
        let outcome = {
            let mut control = self.lock_dispatch();
            if !self.is_healthy_parallel() {
                Err(EpochError::RetiredBeforeDispatch)
            } else {
                control.recycle_caller_chunks(out, cap);
                control.reset_workers_after_epoch = oversized;
                let shared_input = control.stage_input(src);
                let res = if src.len() >= self.config.tier2_threshold() {
                    tier2::render_tier2(
                        self,
                        &mut control,
                        shared_input,
                        options,
                        gfm_mask,
                        None,
                        true,
                    )
                } else {
                    tier1::render_tier1(self, &mut control, shared_input, options, gfm_mask, true)
                };
                control.reset_workers_after_epoch = false;
                if oversized {
                    control.reset_oversized_scratch(&self.shared);
                } else {
                    control.trim_scratch_to_caps(&self.shared);
                }
                res
            }
        };
        match outcome {
            Ok(Some((shards, stats))) => {
                out.extend(shards);
                Ok(stats)
            }
            Ok(None) => run_serial_chunk(src.len(), out),
            Err(EpochError::RetiredBeforeDispatch) => run_serial_chunk(0, out),
            Err(EpochError::Panicked(panics)) => Self::propagate_panics_outside_lock(panics),
        }
    }

    /// Converts a batch of documents to HTML in input index order, failing fast
    /// if any document exceeds `options`'s input limit.
    ///
    /// Uses LPT scheduling and intra-document splitting for eligible documents
    /// at or above `batch_split_min_bytes` (default `64 KiB`).
    ///
    /// # Errors
    /// Returns the first [`InputTooLarge`] error encountered in input order.
    pub fn render_batch<S: AsRef<str> + Sync>(
        &self,
        docs: &[S],
        options: &Options,
    ) -> Result<Vec<String>, InputTooLarge> {
        let (out, _) = self.render_batch_with_stats(docs, options)?;
        Ok(out)
    }

    /// Converts a batch of documents to HTML in input index order and returns
    /// aggregated [`ParallelStats`].
    ///
    /// # Errors
    /// Returns the first [`InputTooLarge`] error encountered in input order.
    pub fn render_batch_with_stats<S: AsRef<str> + Sync>(
        &self,
        docs: &[S],
        options: &Options,
    ) -> Result<(Vec<String>, ParallelStats), InputTooLarge> {
        batch::render_batch_fail_fast(self, docs, options)
    }

    /// Converts a batch of documents to HTML in input index order, reporting
    /// [`InputTooLarge`] per document without aborting other documents.
    pub fn try_render_batch<S: AsRef<str> + Sync>(
        &self,
        docs: &[S],
        options: &Options,
    ) -> Vec<Result<String, InputTooLarge>> {
        batch::try_render_batch_per_doc(self, docs, options)
    }

    /// Test-only hook forcing Tier 2 speculative execution with explicit byte
    /// cut offsets (each offset must lie on a line start within `0..src.len()`).
    ///
    /// # Errors
    /// Returns [`InputTooLarge`] if `src` exceeds `options`'s input limit.
    #[doc(hidden)]
    pub fn to_html_with_forced_cuts(
        &self,
        src: &str,
        options: &Options,
        cuts: &[usize],
    ) -> Result<(String, ParallelStats), InputTooLarge> {
        check_input(src, options)?;
        let Some(mode) = stage1_mode(options) else {
            return Self::run_serial_unlocked(src, options, src.len());
        };
        if !self.is_healthy_parallel() {
            return Self::run_serial_unlocked(src, options, 0);
        }
        let gfm_mask = mode.gfm_mask();
        let oversized = src.len() > MAX_RETAINED_INPUT_BYTES;
        let outcome = {
            let mut control = self.lock_dispatch();
            if !self.is_healthy_parallel() {
                Err(EpochError::RetiredBeforeDispatch)
            } else {
                control.reset_workers_after_epoch = oversized;
                let shared_input = control.stage_input(src);
                let res = tier2::render_tier2(
                    self,
                    &mut control,
                    shared_input,
                    options,
                    gfm_mask,
                    Some(cuts),
                    false,
                );
                control.reset_workers_after_epoch = false;
                if oversized {
                    control.reset_oversized_scratch(&self.shared);
                } else {
                    control.trim_scratch_to_caps(&self.shared);
                }
                res
            }
        };
        match outcome {
            Ok(Some((shards, stats))) => {
                let html = concat_shards(&shards);
                let mut control = self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                let cap = self.thread_count().max(4) * 2;
                control.return_out_bufs(shards, cap);
                Ok((html, stats))
            }
            Ok(None) => Self::run_serial_unlocked(src, options, src.len()),
            Err(EpochError::RetiredBeforeDispatch) => Self::run_serial_unlocked(src, options, 0),
            Err(EpochError::Panicked(panics)) => Self::propagate_panics_outside_lock(panics),
        }
    }
}

pub(crate) fn concat_shards_into(shards: &[String], out: &mut String) {
    out.clear();
    if shards.is_empty() {
        return;
    }
    let total: usize = shards.iter().map(String::len).sum();
    out.reserve(total);
    for shard in shards {
        out.push_str(shard);
    }
}

pub(crate) fn concat_shards(shards: &[String]) -> String {
    let mut out = String::new();
    concat_shards_into(shards, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_worker_panic_completes_epoch_and_keeps_pool_healthy() {
        let pool = ParallelPool::new(
            PoolConfig::new()
                .threads(4)
                .max_spin_us(0)
                .tier1_min_bytes(32),
        );

        // Fault-inject a panic on real background worker tid = 2.
        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            let res = {
                let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                pool.run_epoch(
                    &mut control,
                    Arc::new(EpochJob::InjectPanic {
                        panic_w0: false,
                        panic_tid: 2,
                    }),
                )
            };
            if let Err(EpochError::Panicked(panics)) = res {
                ParallelPool::propagate_panics_outside_lock(panics);
            }
        }));
        assert!(caught.is_err(), "background worker panic must propagate");
        assert!(
            !pool.dispatch_lock.is_poisoned(),
            "dispatch_lock must not be poisoned after worker panic"
        );
        assert!(
            !in_nested_pool_call(),
            "TLS depth must return to 0 after unwind"
        );
        assert!(
            pool.is_healthy_parallel(),
            "pool must remain healthy after caught worker panic"
        );

        // Subsequent Tier 1 parallel render MUST succeed cleanly across all 4 workers.
        let doc = "# A\n\nOne *two*.\n\n# B\n\nThree **four**.\n\n# C\n\n`five`\n\n# D\n\nsix\n";
        let opts = Options::new();
        let (got, stats) = pool.to_html_with_stats(doc, &opts).expect("post-panic");
        assert_eq!(got, zmark_core::to_html(doc, &opts).unwrap());
        assert_eq!(stats.tier, ExecutionTier::Tier1LeafParallel);
    }

    #[test]
    fn worker0_and_background_simultaneous_panics_recover_cleanly() {
        let pool = ParallelPool::new(
            PoolConfig::new()
                .threads(4)
                .max_spin_us(10)
                .tier1_min_bytes(32),
        );

        // Inject simultaneous panics on BOTH Worker 0 and background worker tid = 1.
        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            let res = {
                let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                pool.run_epoch(
                    &mut control,
                    Arc::new(EpochJob::InjectPanic {
                        panic_w0: true,
                        panic_tid: 1,
                    }),
                )
            };
            if let Err(EpochError::Panicked(panics)) = res {
                assert_eq!(
                    panics.len(),
                    2,
                    "both Worker 0 and Worker 1 panics captured"
                );
                ParallelPool::propagate_panics_outside_lock(panics);
            }
        }));
        assert!(caught.is_err(), "worker 0 panic must propagate");
        assert!(!pool.dispatch_lock.is_poisoned());
        assert!(!in_nested_pool_call());
        assert!(pool.is_healthy_parallel());

        // Subsequent parallel batch MUST succeed cleanly.
        let docs = ["# 1\n\na\n", "# 2\n\nb\n", "# 3\n\nc\n", "# 4\n\nd\n"];
        let opts = Options::new();
        let out = pool.render_batch(&docs, &opts).expect("post-panic batch");
        for (d, got) in docs.iter().zip(&out) {
            assert_eq!(got, &zmark_core::to_html(d, &opts).unwrap());
        }
    }

    #[test]
    fn subset_wakes_never_wake_inactive_slots_and_advance_generations_cleanly() {
        let pool = ParallelPool::new(PoolConfig::new().threads(6).max_spin_us(0));
        let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());

        // 100 epochs with active_threads = 2 (Worker 0 + slot 0 only).
        for _ in 0..100 {
            let ran = Arc::new(AtomicU64::new(0));
            pool.run_epoch_subset(
                &mut control,
                Arc::new(EpochJob::TestProbe {
                    w0_delay_us: 0,
                    bg_delay_us: 0,
                    ran_mask: Arc::clone(&ran),
                }),
                2,
            )
            .expect("subset 2");
            assert_eq!(ran.load(Ordering::SeqCst), 0b11);
        }
        assert_eq!(pool.shared.slots[0].wakes.load(Ordering::Relaxed), 100);
        for inactive in &pool.shared.slots[1..] {
            assert_eq!(
                inactive.wakes.load(Ordering::Relaxed),
                0,
                "inactive slot must never wake"
            );
        }

        // 50 epochs with active_threads = 4 (Worker 0 + slots 0..3).
        for _ in 0..50 {
            let ran = Arc::new(AtomicU64::new(0));
            pool.run_epoch_subset(
                &mut control,
                Arc::new(EpochJob::TestProbe {
                    w0_delay_us: 0,
                    bg_delay_us: 0,
                    ran_mask: Arc::clone(&ran),
                }),
                4,
            )
            .expect("subset 4");
            assert_eq!(ran.load(Ordering::SeqCst), 0b1111);
        }
        assert_eq!(pool.shared.slots[0].wakes.load(Ordering::Relaxed), 150);
        assert_eq!(pool.shared.slots[1].wakes.load(Ordering::Relaxed), 50);
        assert_eq!(pool.shared.slots[2].wakes.load(Ordering::Relaxed), 50);
        for inactive in &pool.shared.slots[3..] {
            assert_eq!(
                inactive.wakes.load(Ordering::Relaxed),
                0,
                "inactive tail slot must still never wake"
            );
        }

        // Single-thread subset (active_threads = 1) runs only Worker 0.
        let ran1 = Arc::new(AtomicU64::new(0));
        pool.run_epoch_subset(
            &mut control,
            Arc::new(EpochJob::TestProbe {
                w0_delay_us: 0,
                bg_delay_us: 0,
                ran_mask: Arc::clone(&ran1),
            }),
            1,
        )
        .expect("subset 1");
        assert_eq!(ran1.load(Ordering::SeqCst), 0b1);
        assert_eq!(pool.shared.slots[0].wakes.load(Ordering::Relaxed), 150);

        // Full 6-thread wake skips cleanly across 150 generations for previously idle slots.
        let ran_all = Arc::new(AtomicU64::new(0));
        pool.run_epoch_subset(
            &mut control,
            Arc::new(EpochJob::TestProbe {
                w0_delay_us: 0,
                bg_delay_us: 0,
                ran_mask: Arc::clone(&ran_all),
            }),
            6,
        )
        .expect("full 6");
        assert_eq!(ran_all.load(Ordering::SeqCst), 0b11_1111);
        assert_eq!(pool.shared.slots[3].wakes.load(Ordering::Relaxed), 1);
        assert_eq!(pool.shared.slots[4].wakes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn early_completion_and_done_cv_sleep_both_complete_without_lost_wakeups() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());

        // Case A: background workers finish well before Worker 0 (remaining == 0 before W0 finishes).
        for _ in 0..40 {
            let ran = Arc::new(AtomicU64::new(0));
            pool.run_epoch_subset(
                &mut control,
                Arc::new(EpochJob::TestProbe {
                    w0_delay_us: 150,
                    bg_delay_us: 0,
                    ran_mask: Arc::clone(&ran),
                }),
                4,
            )
            .expect("early bg completion");
            assert_eq!(ran.load(Ordering::SeqCst), 0b1111);
        }

        // Case B: background workers exceed W0_SPIN_US (50 us), forcing Main into SeqCst done_cv.wait.
        for _ in 0..40 {
            let ran = Arc::new(AtomicU64::new(0));
            pool.run_epoch_subset(
                &mut control,
                Arc::new(EpochJob::TestProbe {
                    w0_delay_us: 0,
                    bg_delay_us: 200,
                    ran_mask: Arc::clone(&ran),
                }),
                4,
            )
            .expect("done_cv wakeup");
            assert_eq!(ran.load(Ordering::SeqCst), 0b1111);
        }
    }

    #[test]
    fn abnormal_worker_exit_drains_surviving_generation_and_retires_pool_to_serial() {
        for fail_ms in [0u64, 2] {
            let pool = ParallelPool::new(
                PoolConfig::new()
                    .threads(4)
                    .max_spin_us(0)
                    .tier1_min_bytes(32),
            );
            let slow_finished = Arc::new(AtomicBool::new(false));

            let res = {
                let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                pool.run_epoch_subset(
                    &mut control,
                    Arc::new(EpochJob::InjectAbnormalExit {
                        fail_tid: 1,
                        fail_ms,
                        slow_tid: 2,
                        slow_ms: 20,
                        slow_finished: Arc::clone(&slow_finished),
                    }),
                    4,
                )
            };

            assert!(
                slow_finished.load(Ordering::SeqCst),
                "Main must drain surviving workers of the failing generation before returning (fail_ms={fail_ms})"
            );
            assert!(
                matches!(res, Err(EpochError::Panicked(_))),
                "abnormal worker exit must report EpochError::Panicked instead of returning partial output (fail_ms={fail_ms})"
            );
            assert!(!pool.dispatch_lock.is_poisoned());
            assert!(!in_nested_pool_call());
            assert!(
                !pool.is_healthy_parallel(),
                "pool must permanently retire to serial fallback after abnormal worker exit (fail_ms={fail_ms})"
            );
            {
                let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                let post = pool.run_epoch_subset(
                    &mut control,
                    Arc::new(EpochJob::TestProbe {
                        w0_delay_us: 0,
                        bg_delay_us: 0,
                        ran_mask: Arc::new(AtomicU64::new(0)),
                    }),
                    4,
                );
                assert!(
                    matches!(post, Err(EpochError::RetiredBeforeDispatch)),
                    "post-retirement dispatch must return RetiredBeforeDispatch, not Panicked (fail_ms={fail_ms})"
                );
            }

            // Subsequent renders degrade safely to Serial and match zmark_core byte-for-byte.
            let doc =
                "# A\n\nOne *two*.\n\n# B\n\nThree **four**.\n\n# C\n\n`five`\n\n# D\n\nsix\n";
            let opts = Options::new();
            let (got, stats) = pool
                .to_html_with_stats(doc, &opts)
                .expect("serial fallback after retirement");
            assert_eq!(got, zmark_core::to_html(doc, &opts).unwrap());
            assert_eq!(stats.tier, ExecutionTier::Serial);

            // Clean drop must join surviving threads without hanging.
            drop(pool);
        }
    }

    #[test]
    fn ten_thousand_park_wake_transitions_with_mixed_subsets_never_deadlock() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
        let ran = Arc::new(AtomicU64::new(0));
        let job = Arc::new(EpochJob::TestProbe {
            w0_delay_us: 0,
            bg_delay_us: 0,
            ran_mask: Arc::clone(&ran),
        });
        for i in 0..10_000usize {
            let active = (i % 4) + 1;
            ran.store(0, Ordering::Relaxed);
            pool.run_epoch_subset(&mut control, Arc::clone(&job), active)
                .expect("transition ok");
            let expected_mask = (1u64 << active) - 1;
            assert_eq!(ran.load(Ordering::SeqCst), expected_mask);
        }
    }

    #[test]
    fn queued_callers_blocked_on_dispatch_lock_fall_back_serially_when_pool_retires() {
        let doc = "# A\n\nOne *two*.\n\n# B\n\nThree **four**.\n\n# C\n\n`five`\n\n# D\n\nsix\n";
        let docs = [doc, "# E\n\nseven\n", "# F\n\neight\n"];
        let opts = Options::new();
        let expected = zmark_core::to_html(doc, &opts).unwrap();
        let expected_batch: Vec<String> = docs
            .iter()
            .map(|d| zmark_core::to_html(d, &opts).unwrap())
            .collect();
        let cut = doc.find("# B").expect("cut offset");

        #[derive(Clone, Copy, Debug)]
        enum EntryPoint {
            ToHtmlInto,
            ToHtmlShared,
            ToHtmlChunksInto,
            ForcedCuts,
            RenderBatch,
        }

        for entry in [
            EntryPoint::ToHtmlInto,
            EntryPoint::ToHtmlShared,
            EntryPoint::ToHtmlChunksInto,
            EntryPoint::ForcedCuts,
            EntryPoint::RenderBatch,
        ] {
            let pool = Arc::new(ParallelPool::new(
                PoolConfig::new()
                    .threads(4)
                    .max_spin_us(0)
                    .tier1_min_bytes(32)
                    .tier2_min_bytes(64),
            ));
            let lock_hook = Arc::new(DispatchLockTestHook {
                mu: Mutex::new(false),
                cv: Condvar::new(),
                occupied_observed: AtomicBool::new(false),
            });
            let slow_finished = Arc::new(AtomicBool::new(false));

            let wakes_after_retire: Vec<u64>;
            let caller_b;
            {
                // Hold `dispatch_lock` BEFORE spawning Caller B and arm the
                // post-health-check hook so Caller B MUST pass the API's
                // initial `is_healthy_parallel()` check and encounter the
                // occupied `dispatch_lock` before retirement is injected.
                let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
                *pool.lock_hook.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(Arc::clone(&lock_hook));

                let pool_b = Arc::clone(&pool);
                let expected_b = expected.clone();
                let expected_batch_b = expected_batch.clone();
                caller_b = thread::spawn(move || {
                    let opts = Options::new();
                    match entry {
                        EntryPoint::ToHtmlInto => {
                            let mut out = String::with_capacity(expected_b.len() + 32);
                            let cap_ptr = out.as_ptr();
                            let stats = pool_b
                                .to_html_into_with_stats(doc, &opts, &mut out)
                                .expect("queued to_html_into must fall back serially");
                            assert_eq!(out, expected_b);
                            assert_eq!(out.as_ptr(), cap_ptr);
                            assert_eq!(stats.tier, ExecutionTier::Serial);
                        }
                        EntryPoint::ToHtmlShared => {
                            let got = pool_b
                                .to_html_shared(Arc::from(doc), &opts)
                                .expect("queued to_html_shared must fall back serially");
                            assert_eq!(got, expected_b);
                        }
                        EntryPoint::ToHtmlChunksInto => {
                            let mut chunks = vec![String::with_capacity(expected_b.len() + 32)];
                            let first_ptr = chunks[0].as_ptr();
                            let stats = pool_b
                                .to_html_chunks_into_with_stats(doc, &opts, &mut chunks)
                                .expect("queued to_html_chunks_into must fall back serially");
                            assert_eq!(chunks.len(), 1);
                            assert_eq!(chunks[0], expected_b);
                            assert_eq!(
                                chunks[0].as_ptr(),
                                first_ptr,
                                "retired pool must not drain caller chunk buffer before serial fallback"
                            );
                            assert_eq!(stats.tier, ExecutionTier::Serial);
                        }
                        EntryPoint::ForcedCuts => {
                            let (got, stats) = pool_b
                                .to_html_with_forced_cuts(doc, &opts, &[cut])
                                .expect("queued forced_cuts must fall back serially");
                            assert_eq!(got, expected_b);
                            assert_eq!(stats.tier, ExecutionTier::Serial);
                        }
                        EntryPoint::RenderBatch => {
                            let (got, stats) = pool_b
                                .render_batch_with_stats(&docs, &opts)
                                .expect("queued render_batch must fall back serially");
                            assert_eq!(got, expected_batch_b);
                            assert_eq!(stats.tier, ExecutionTier::Serial);
                        }
                    }
                });

                // Wait deterministically (zero sleep) until Caller B has passed
                // the API's initial `is_healthy_parallel()` check and probed
                // the occupied `dispatch_lock`.
                let mut ready = lock_hook.mu.lock().unwrap_or_else(|e| e.into_inner());
                while !*ready {
                    ready = lock_hook.cv.wait(ready).unwrap_or_else(|e| e.into_inner());
                }
                drop(ready);
                *pool.lock_hook.lock().unwrap_or_else(|e| e.into_inner()) = None;
                assert!(
                    lock_hook.occupied_observed.load(Ordering::SeqCst),
                    "Caller B must have observed occupied dispatch_lock after initial health check ({entry:?})"
                );

                let res = pool.run_epoch_subset(
                    &mut control,
                    Arc::new(EpochJob::InjectAbnormalExit {
                        fail_tid: 1,
                        fail_ms: 0,
                        slow_tid: 2,
                        slow_ms: 20,
                        slow_finished: Arc::clone(&slow_finished),
                    }),
                    4,
                );
                assert!(
                    slow_finished.load(Ordering::SeqCst),
                    "surviving slow sibling must finish before Caller A releases dispatch_lock ({entry:?})"
                );
                assert!(
                    matches!(res, Err(EpochError::Panicked(_))),
                    "Caller A must observe EpochError::Panicked ({entry:?})"
                );
                assert!(!pool.is_healthy_parallel());
                wakes_after_retire = pool
                    .shared
                    .slots
                    .iter()
                    .map(|s| s.wakes.load(Ordering::SeqCst))
                    .collect();
            }

            caller_b
                .join()
                .expect("queued Caller B must degrade serially without panicking");

            let wakes_after_b: Vec<u64> = pool
                .shared
                .slots
                .iter()
                .map(|s| s.wakes.load(Ordering::SeqCst))
                .collect();
            assert_eq!(
                wakes_after_b, wakes_after_retire,
                "zero subsequent worker dispatch may occur after retirement ({entry:?})"
            );
            assert!(!pool.dispatch_lock.is_poisoned());
            drop(pool);
        }
    }

    fn make_markdown_of_at_least(target_bytes: usize) -> String {
        let block = "# Section Heading\n\nParagraph with *emphasis*, **strong**, `code`, and [link][ref].\n\n[ref]: https://example.com \"Example\"\n\n";
        let reps = (target_bytes / block.len()) + 2;
        let mut s = String::with_capacity(reps * block.len());
        for _ in 0..reps {
            s.push_str(block);
        }
        assert!(s.len() >= target_bytes);
        s
    }

    #[test]
    fn oversized_single_doc_bounds_retention_and_resets_worker_scratch_immediately() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let opts = Options::new();

        // Warm up with a normal ~256 KiB doc first.
        let normal_doc = make_markdown_of_at_least(256 * 1024);
        let expected_normal = zmark_core::to_html(&normal_doc, &opts).unwrap();
        let (warm_html, warm_stats) = pool.to_html_with_stats(&normal_doc, &opts).unwrap();
        assert_eq!(warm_html, expected_normal);
        assert_eq!(warm_stats.tier, ExecutionTier::Tier2SpeculativeChunked);

        let (warm_input_cap, warm_input_ptr) = {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert!(control.input_buf.capacity() <= MAX_RETAINED_INPUT_BYTES);
            assert!(control.input_buf.capacity() >= normal_doc.len());
            assert!(!control.reusable_outs.is_empty());
            assert!(!control.reusable_chunks.is_empty());
            (control.input_buf.capacity(), control.input_buf.as_ptr())
        };

        // Run an oversized ~6 MiB document (> MAX_RETAINED_INPUT_BYTES).
        let big_doc = make_markdown_of_at_least(6 * 1024 * 1024);
        assert!(big_doc.len() > MAX_RETAINED_INPUT_BYTES);
        let (big_html, big_stats) = pool.to_html_with_stats(&big_doc, &opts).unwrap();
        assert_eq!(big_stats.tier, ExecutionTier::Tier2SpeculativeChunked);
        assert_eq!(big_html, zmark_core::to_html(&big_doc, &opts).unwrap());

        // Immediately after the oversized doc, all retained capacities must be
        // bounded and worker-local scratch must already be reset before parking.
        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(
                control.input_buf.capacity(),
                warm_input_cap,
                "oversized single doc must use one-shot staging without growing input_buf"
            );
            assert_eq!(
                control.input_buf.as_ptr(),
                warm_input_ptr,
                "warm input_buf allocation must remain untouched by oversized doc"
            );
            assert!(control.input_buf.capacity() <= MAX_RETAINED_INPUT_BYTES);
            assert!(control.batch_arena.capacity() <= MAX_RETAINED_INPUT_BYTES);
            let total_out_cap: usize = control.reusable_outs.iter().map(String::capacity).sum();
            assert!(
                total_out_cap <= MAX_RETAINED_OUT_TOTAL_BYTES,
                "retained reusable_outs total ({total_out_cap}) must stay <= {MAX_RETAINED_OUT_TOTAL_BYTES}"
            );
            for shard in &control.reusable_outs {
                assert!(
                    shard.capacity() <= MAX_RETAINED_SINGLE_OUT_BYTES,
                    "retained shard capacity ({}) must stay <= {MAX_RETAINED_SINGLE_OUT_BYTES}",
                    shard.capacity()
                );
            }
            assert!(
                control.reusable_chunks.is_empty(),
                "oversized doc must clear reusable_chunks"
            );
            assert_eq!(
                control.reusable_chunks.capacity(),
                0,
                "oversized doc must shrink reusable_chunks"
            );
            assert!(
                control.reusable_defs.is_empty(),
                "oversized doc must reset reusable_defs"
            );
            assert!(
                control.main_local.chunk_pool.is_empty(),
                "oversized doc must reset main_local"
            );
            for slot in pool.shared.slots.iter() {
                assert!(
                    slot.worker_resets.load(Ordering::Relaxed) >= 1,
                    "participating background worker must reset WorkerLocal immediately before parking"
                );
                assert!(slot.seed_chunk.lock().unwrap().is_none());
            }
        }

        // Subsequent normal ~256 KiB doc reuses input_buf cleanly with byte-identical output.
        let (post_html, post_stats) = pool.to_html_with_stats(&normal_doc, &opts).unwrap();
        assert_eq!(post_html, expected_normal);
        assert_eq!(post_stats.tier, ExecutionTier::Tier2SpeculativeChunked);
        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(control.input_buf.as_ptr(), warm_input_ptr);
            assert!(control.input_buf.capacity() <= MAX_RETAINED_INPUT_BYTES);
            assert!(!control.reusable_outs.is_empty());
            let total_out_cap: usize = control.reusable_outs.iter().map(String::capacity).sum();
            assert!(total_out_cap <= MAX_RETAINED_OUT_TOTAL_BYTES);
        }
    }

    #[test]
    fn oversized_batch_bounds_batch_arena_and_resets_worker_scratch() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let opts = Options::new();

        // Warm batch arena with a small batch first.
        let small_docs = [
            make_markdown_of_at_least(32 * 1024),
            make_markdown_of_at_least(32 * 1024),
        ];
        let small_out = pool.render_batch(&small_docs, &opts).unwrap();
        for (d, got) in small_docs.iter().zip(&small_out) {
            assert_eq!(got, &zmark_core::to_html(d, &opts).unwrap());
        }
        let warm_arena_cap = {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert!(control.batch_arena.capacity() <= MAX_RETAINED_INPUT_BYTES);
            control.batch_arena.capacity()
        };

        // Run an oversized batch (`total_bytes > 4 MiB`: 5 docs x ~1.1 MiB = ~5.5 MiB).
        let big_doc = make_markdown_of_at_least(1100 * 1024);
        let big_docs = [
            big_doc.as_str(),
            big_doc.as_str(),
            big_doc.as_str(),
            big_doc.as_str(),
            big_doc.as_str(),
        ];
        let total_bytes: usize = big_docs.iter().map(|d| d.len()).sum();
        assert!(total_bytes > MAX_RETAINED_INPUT_BYTES);

        let expected_one = zmark_core::to_html(&big_doc, &opts).unwrap();
        let (batch_out, stats) = pool.render_batch_with_stats(&big_docs, &opts).unwrap();
        assert_eq!(stats.tier, ExecutionTier::Batch);
        assert_eq!(batch_out.len(), big_docs.len());
        for got in &batch_out {
            assert_eq!(got, &expected_one);
        }

        // Immediately verify batch_arena was NOT grown past cap and scratch was reset.
        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(
                control.batch_arena.capacity(),
                warm_arena_cap,
                "oversized batch must use one-shot arena without growing batch_arena"
            );
            assert!(control.batch_arena.capacity() <= MAX_RETAINED_INPUT_BYTES);
            assert!(control.reusable_chunks.is_empty());
            assert!(control.reusable_defs.is_empty());
            for slot in pool.shared.slots.iter() {
                assert!(
                    slot.worker_resets.load(Ordering::Relaxed) >= 1,
                    "batch workers must reset WorkerLocal immediately on oversized batch"
                );
            }
        }
    }

    #[test]
    fn geometric_growth_near_input_cap_never_exceeds_max_retained_input_bytes() {
        let mut control = PoolControl::new();

        // Stage 2.5 MiB then 3.5 MiB: naive doubling (2.5 * 2 = 5 MiB) would
        // exceed MAX_RETAINED_INPUT_BYTES (4 MiB).
        let s_2_5 = "a".repeat(2_600_000);
        let s_3_5 = "b".repeat(3_600_000);
        let _ = control.stage_input(&s_2_5);
        assert!(control.input_buf.capacity() <= MAX_RETAINED_INPUT_BYTES);
        let _ = control.stage_input(&s_3_5);
        assert!(
            control.input_buf.capacity() <= MAX_RETAINED_INPUT_BYTES,
            "input_buf geometric growth must never exceed MAX_RETAINED_INPUT_BYTES (got {})",
            control.input_buf.capacity()
        );
        assert_eq!(control.input_buf.as_str(), s_3_5);

        let batch_a = [s_2_5.as_str()];
        let _ = control.stage_batch_arena(&batch_a, s_2_5.len());
        assert!(control.batch_arena.capacity() <= MAX_RETAINED_INPUT_BYTES);
        let batch_b = [s_3_5.as_str()];
        let _ = control.stage_batch_arena(&batch_b, s_3_5.len());
        assert!(
            control.batch_arena.capacity() <= MAX_RETAINED_INPUT_BYTES,
            "batch_arena geometric growth must never exceed MAX_RETAINED_INPUT_BYTES (got {})",
            control.batch_arena.capacity()
        );
        assert_eq!(control.batch_arena.as_str(), s_3_5);
    }

    #[test]
    fn caller_returned_oversized_shards_are_rejected_and_total_retained_out_is_capped() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let opts = Options::new();
        let doc = make_markdown_of_at_least(256 * 1024);
        let expected = zmark_core::to_html(&doc, &opts).unwrap();

        // Pass caller-allocated oversized shards (> 2 MiB each) into `to_html_chunks_into`.
        let mut caller_chunks = vec![
            String::with_capacity(MAX_RETAINED_SINGLE_OUT_BYTES + 1024 * 1024),
            String::with_capacity(MAX_RETAINED_SINGLE_OUT_BYTES + 512 * 1024),
            String::with_capacity(64 * 1024),
        ];
        pool.to_html_chunks_into(&doc, &opts, &mut caller_chunks)
            .unwrap();
        let joined: String = caller_chunks.iter().map(String::as_str).collect();
        assert_eq!(joined, expected);

        // Pass 8 caller shards of 1.5 MiB each (12 MiB > 8 MiB total cap).
        let mut many_large = (0..8)
            .map(|_| String::with_capacity(1536 * 1024))
            .collect::<Vec<_>>();
        {
            let mut control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            control.recycle_caller_chunks(&mut many_large, 16);
            assert!(many_large.is_empty());
            let total_cap: usize = control.reusable_outs.iter().map(String::capacity).sum();
            assert!(
                total_cap <= MAX_RETAINED_OUT_TOTAL_BYTES,
                "recycle_caller_chunks must enforce total cap (got {total_cap})"
            );
            for s in &control.reusable_outs {
                assert!(s.capacity() <= MAX_RETAINED_SINGLE_OUT_BYTES);
            }

            // Also verify `return_out_bufs` enforces both per-shard and total caps.
            let oversized_returns = vec![
                String::with_capacity(MAX_RETAINED_SINGLE_OUT_BYTES + 1024),
                String::with_capacity(1536 * 1024),
                String::with_capacity(1536 * 1024),
                String::with_capacity(1536 * 1024),
            ];
            control.return_out_bufs(oversized_returns, 16);
            let total_cap_after: usize = control.reusable_outs.iter().map(String::capacity).sum();
            assert!(
                total_cap_after <= MAX_RETAINED_OUT_TOTAL_BYTES,
                "return_out_bufs must enforce total cap (got {total_cap_after})"
            );
            for s in &control.reusable_outs {
                assert!(
                    s.capacity() <= MAX_RETAINED_SINGLE_OUT_BYTES,
                    "return_out_bufs must reject single shards > 2 MiB (got {})",
                    s.capacity()
                );
            }
        }

        // Subsequent normal call via `to_html_chunks_into` works cleanly and
        // stays within all caps.
        let mut steady_chunks = Vec::new();
        pool.to_html_chunks_into(&doc, &opts, &mut steady_chunks)
            .unwrap();
        let joined2: String = steady_chunks.iter().map(String::as_str).collect();
        assert_eq!(joined2, expected);
        // Recycle steady-state chunks back on a second warm call.
        pool.to_html_chunks_into(&doc, &opts, &mut steady_chunks)
            .unwrap();
        let joined3: String = steady_chunks.iter().map(String::as_str).collect();
        assert_eq!(joined3, expected);
        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            let total_cap: usize = control.reusable_outs.iter().map(String::capacity).sum();
            assert!(total_cap <= MAX_RETAINED_OUT_TOTAL_BYTES);
            for s in &control.reusable_outs {
                assert!(s.capacity() <= MAX_RETAINED_SINGLE_OUT_BYTES);
            }
        }
    }

    #[test]
    fn expansion_heavy_sub_4mib_heading_doc_bounds_chunk_and_worker_scratch_retention() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let opts = Options::new();

        // 500,000 × "# a\n" = 2,000,000 bytes (<= 4 MiB input cap), which expands
        // into 500,000 BlockOps (~8+ MiB tape across chunks, > 2 MiB per chunk).
        let heading_doc = "# a\n".repeat(500_000);
        assert!(heading_doc.len() <= MAX_RETAINED_INPUT_BYTES);
        let (got, stats) = pool.to_html_with_stats(&heading_doc, &opts).unwrap();
        assert_eq!(stats.tier, ExecutionTier::Tier2SpeculativeChunked);
        assert_eq!(got, zmark_core::to_html(&heading_doc, &opts).unwrap());

        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            let total_chunks_bytes: usize = control
                .reusable_chunks
                .iter()
                .map(ParsedChunk::retained_bytes)
                .sum();
            assert!(
                total_chunks_bytes <= MAX_RETAINED_CHUNKS_TOTAL_BYTES,
                "reusable_chunks retained bytes ({total_chunks_bytes}) must stay <= {MAX_RETAINED_CHUNKS_TOTAL_BYTES}"
            );
            for chunk in &control.reusable_chunks {
                assert!(
                    chunk.retained_bytes() <= MAX_RETAINED_SINGLE_CHUNK_BYTES,
                    "single reusable chunk retained bytes ({}) must stay <= {MAX_RETAINED_SINGLE_CHUNK_BYTES}",
                    chunk.retained_bytes()
                );
            }
            assert!(
                control.main_local.emit_scratch.retained_bytes() <= MAX_RETAINED_EMIT_SCRATCH_BYTES
            );
            let main_pool_bytes: usize = control
                .main_local
                .chunk_pool
                .iter()
                .map(ParsedChunk::retained_bytes)
                .sum();
            assert!(main_pool_bytes <= MAX_RETAINED_SINGLE_CHUNK_BYTES * 2);
            for slot in pool.shared.slots.iter() {
                assert!(
                    slot.last_emit_scratch_bytes.load(Ordering::Relaxed)
                        <= MAX_RETAINED_EMIT_SCRATCH_BYTES
                );
                assert!(
                    slot.last_chunk_pool_bytes.load(Ordering::Relaxed)
                        <= MAX_RETAINED_SINGLE_CHUNK_BYTES * 2
                );
            }
        }

        // Subsequent normal ~256 KiB doc renders cleanly and matches serial byte-for-byte.
        let normal_doc = make_markdown_of_at_least(256 * 1024);
        assert_eq!(
            pool.to_html(&normal_doc, &opts).unwrap(),
            zmark_core::to_html(&normal_doc, &opts).unwrap()
        );
    }

    #[test]
    fn link_def_heavy_sub_4mib_doc_bounds_reusable_defs_retention() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let opts = Options::new();

        // 120,000 unique link definitions (~1.8 MiB <= 4 MiB input cap), whose
        // HashMap buckets + key strings exceed MAX_RETAINED_DEFS_BYTES (2 MiB).
        let mut defs_doc = String::with_capacity(2 * 1024 * 1024);
        for i in 0..120_000usize {
            use std::fmt::Write;
            let _ = writeln!(defs_doc, "[k{i}]: /u");
        }
        defs_doc.push_str("\n[k0] [k119999]\n");
        assert!(defs_doc.len() <= MAX_RETAINED_INPUT_BYTES);

        let got = pool.to_html(&defs_doc, &opts).unwrap();
        assert_eq!(got, zmark_core::to_html(&defs_doc, &opts).unwrap());

        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert!(
                control.reusable_defs.retained_bytes() <= MAX_RETAINED_DEFS_BYTES,
                "reusable_defs retained bytes ({}) must stay <= {MAX_RETAINED_DEFS_BYTES}",
                control.reusable_defs.retained_bytes()
            );
        }
    }

    #[test]
    fn emit_scratch_heavy_sub_4mib_doc_bounds_worker_emit_scratch_retention() {
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let opts = Options::new();

        // Four huge paragraphs (~200 KiB each, ~800 KiB total <= 4 MiB) packed
        // with inline emphasis/link delimiters so every worker's InlineSession
        // grows past MAX_RETAINED_EMIT_SCRATCH_BYTES (1 MiB) during emission.
        let huge_para = "*a* [b](/c) ".repeat(16_000);
        let mut multi_para = String::with_capacity(huge_para.len() * 4 + 32);
        for i in 0..4 {
            if i > 0 {
                multi_para.push_str("\n\n");
            }
            multi_para.push_str(&huge_para);
        }
        multi_para.push('\n');
        assert!(multi_para.len() <= MAX_RETAINED_INPUT_BYTES);

        // Also test a single-root-block huge paragraph (Tier-1 single-shard direct path).
        let single_para = format!("{huge_para}\n");
        assert!(single_para.len() <= MAX_RETAINED_INPUT_BYTES);

        for doc in [&single_para, &multi_para] {
            let got = pool.to_html(doc, &opts).unwrap();
            assert_eq!(got, zmark_core::to_html(doc, &opts).unwrap());

            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert!(
                control.main_local.emit_scratch.retained_bytes() <= MAX_RETAINED_EMIT_SCRATCH_BYTES,
                "main_local.emit_scratch retained bytes ({}) must stay <= {MAX_RETAINED_EMIT_SCRATCH_BYTES}",
                control.main_local.emit_scratch.retained_bytes()
            );
            for slot in pool.shared.slots.iter() {
                let bg_bytes = slot.last_emit_scratch_bytes.load(Ordering::Relaxed);
                assert!(
                    bg_bytes <= MAX_RETAINED_EMIT_SCRATCH_BYTES,
                    "background worker emit_scratch retained bytes ({bg_bytes}) must stay <= {MAX_RETAINED_EMIT_SCRATCH_BYTES}"
                );
            }
        }
    }

    #[test]
    fn batch_worker_session_drops_oversized_expansion_heavy_sub_4mib_batch() {
        // 2-worker pool, 4-document batch (`large_items.len() == 4 >= 2 * 2`,
        // routing through `worker_batch_docs()`), total bytes 3.1875 MiB <= 4 MiB:
        // one 3 MiB doc of 786,432 × "# a\n" (expands Session tape + HTML > 4 MiB)
        // plus three 64 KiB docs.
        let pool = ParallelPool::new(PoolConfig::new().threads(2).max_spin_us(0));
        let opts = Options::new();

        let big_heading = "# a\n".repeat(786_432);
        assert_eq!(big_heading.len(), 3 * 1024 * 1024);
        let pad_64k = make_markdown_of_at_least(64 * 1024);
        let docs = [
            big_heading.as_str(),
            pad_64k.as_str(),
            pad_64k.as_str(),
            pad_64k.as_str(),
        ];
        let total_bytes: usize = docs.iter().map(|d| d.len()).sum();
        assert!(total_bytes <= MAX_RETAINED_INPUT_BYTES);

        let (out, stats) = pool.render_batch_with_stats(&docs, &opts).unwrap();
        assert_eq!(stats.tier, ExecutionTier::Batch);
        assert_eq!(out[0], zmark_core::to_html(&big_heading, &opts).unwrap());
        let expected_pad = zmark_core::to_html(&pad_64k, &opts).unwrap();
        for item in &out[1..] {
            assert_eq!(item, &expected_pad);
        }

        // Immediately verify EVERY worker's persistent `Session` stays <= 4 MiB.
        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            let main_session_bytes = control.main_local.session.retained_bytes();
            assert!(
                main_session_bytes <= MAX_RETAINED_SESSION_BYTES,
                "main_local.session retained bytes ({main_session_bytes}) must stay <= {MAX_RETAINED_SESSION_BYTES}"
            );
            for slot in pool.shared.slots.iter() {
                let bg_session_bytes = slot.last_session_bytes.load(Ordering::Relaxed);
                assert!(
                    bg_session_bytes <= MAX_RETAINED_SESSION_BYTES,
                    "background worker session retained bytes ({bg_session_bytes}) must stay <= {MAX_RETAINED_SESSION_BYTES}"
                );
            }
        }

        // Subsequent ordinary batch matches serial HTML byte-for-byte.
        let ordinary = [
            "# Title\n\nParagraph *one*.\n",
            "## Sub\n\nParagraph **two**.\n",
            "### Third\n\n`code`\n",
        ];
        let got_ord = pool.render_batch(&ordinary, &opts).unwrap();
        for (src, html) in ordinary.iter().zip(&got_ord) {
            assert_eq!(html, &zmark_core::to_html(src, &opts).unwrap());
        }
    }

    #[test]
    fn near_threshold_hashbrown_link_defs_are_dropped_not_admitted() {
        // 16,384 unique 40-byte ASCII labels (`770,048 B` source): physical
        // hashbrown bucket table (32,768 buckets @ 49 B + 16 B tail = 1.61 MiB)
        // plus 16,384 × >=40 B key strings (>= 655 KiB) exceeds 2 MiB and MUST
        // be dropped (reset to 0 retained bytes) rather than admitted.
        let pool = ParallelPool::new(PoolConfig::new().threads(4).max_spin_us(0));
        let opts = Options::new();

        let mut defs_doc = String::with_capacity(800 * 1024);
        for i in 0..16_384usize {
            use std::fmt::Write;
            let _ = writeln!(defs_doc, "[k{i:039}]: /u");
        }
        assert_eq!(defs_doc.len(), 770_048);
        assert!(defs_doc.len() <= MAX_RETAINED_INPUT_BYTES);

        let got = pool.to_html(&defs_doc, &opts).unwrap();
        assert_eq!(got, zmark_core::to_html(&defs_doc, &opts).unwrap());

        {
            let control = pool.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(
                control.reusable_defs.retained_bytes(),
                0,
                "near-threshold 16,384-def map (> 2 MiB physical) must be dropped and reset to 0 retained bytes"
            );
        }

        // Subsequent ordinary doc matches serial HTML byte-for-byte.
        let ordinary = "# Hello\n\nSee [ref][r].\n\n[r]: https://example.com\n";
        assert_eq!(
            pool.to_html(ordinary, &opts).unwrap(),
            zmark_core::to_html(ordinary, &opts).unwrap()
        );
    }
}
