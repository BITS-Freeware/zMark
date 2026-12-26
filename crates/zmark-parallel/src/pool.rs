//! `Main = Worker 0` hybrid spin-then-park thread pool with strict lifecycle,
//! panic-recovery, re-entrancy, and cache-line isolation guarantees.

use std::any::Any;
use std::cell::Cell;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

/// Collected panic payloads from one epoch (propagated outside locks).
pub(crate) type PanicPayloads = Vec<Box<dyn Any + Send>>;

/// Cache-line-isolated atomic counter (128 B = 1 line on Apple Silicon M-series
/// and 2 adjacent 64 B lines on x86-64 to defeat spatial-prefetcher sharing).
#[repr(align(128))]
pub(crate) struct PaddedAtomicUsize(pub(crate) AtomicUsize);

#[repr(align(128))]
pub(crate) struct PaddedAtomicBool(pub(crate) AtomicBool);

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
        }
    }
}

/// Per-worker 128 B-isolated result & panic handoff slot for background
/// workers `1..N`.
#[repr(align(128))]
pub(crate) struct WorkerSlot {
    pub(crate) output: Mutex<Option<WorkerOutput>>,
    pub(crate) panic: Mutex<Option<Box<dyn Any + Send>>>,
    pub(crate) seed_chunk: Mutex<Option<ParsedChunk>>,
    pub(crate) seed_out: Mutex<Option<String>>,
}

impl WorkerSlot {
    fn new() -> Self {
        Self {
            output: Mutex::new(None),
            panic: Mutex::new(None),
            seed_chunk: Mutex::new(None),
            seed_out: Mutex::new(None),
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
    pub(crate) out_pool: Vec<String>,
    pub(crate) main_output: Option<WorkerOutput>,
}

impl WorkerLocal {
    pub(crate) fn new() -> Self {
        Self {
            session: Session::new(),
            emit_scratch: EmitScratch::new(),
            chunk_pool: Vec::new(),
            out_pool: Vec::new(),
            main_output: None,
        }
    }

    pub(crate) fn reset_after_panic(&mut self) {
        self.session = Session::new();
        self.emit_scratch = EmitScratch::new();
        self.chunk_pool.clear();
        self.out_pool.clear();
        self.main_output = None;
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
    epoch: PaddedAtomicUsize,
    done: PaddedAtomicUsize,
    parked: PaddedAtomicUsize,
    started: PaddedAtomicUsize,
    stop: PaddedAtomicBool,
    worker_failed: PaddedAtomicBool,
    park_mu: Mutex<()>,
    park_cv: Condvar,
    start_mu: Mutex<()>,
    start_cv: Condvar,
    job: Mutex<Option<Arc<EpochJob>>>,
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
        }
    }

    /// Returns a cleared reusable `String` buffer (or allocates an empty one).
    pub(crate) fn take_out_buf(&mut self) -> String {
        let mut s = self.reusable_outs.pop().unwrap_or_default();
        s.clear();
        s
    }

    /// Returns shard `String` capacities to `self.reusable_outs` after single-copy
    /// concatenation so subsequent warm calls perform zero shard `malloc`/`free`.
    pub(crate) fn return_out_bufs(&mut self, bufs: Vec<String>, cap: usize) {
        for mut s in bufs {
            if self.reusable_outs.len() >= cap {
                break;
            }
            s.clear();
            self.reusable_outs.push(s);
        }
    }

    /// Copies `src` into `self.input_buf` with zero heap allocation on warm
    /// calls whenever `Arc::get_mut` succeeds (falling back to a fresh `Arc`
    /// only if another strong reference somehow survived).
    pub(crate) fn stage_input(&mut self, src: &str) -> SharedInput {
        if let Some(buf) = Arc::get_mut(&mut self.input_buf) {
            buf.clear();
            buf.push_str(src);
        } else {
            self.input_buf = Arc::new(src.to_owned());
        }
        SharedInput::PooledBuf(Arc::clone(&self.input_buf))
    }

    /// Takes a cleared reusable [`ParsedChunk`] or allocates a fresh one.
    pub(crate) fn take_chunk(&mut self) -> ParsedChunk {
        let mut c = self.reusable_chunks.pop().unwrap_or_default();
        c.clear();
        c
    }

    /// Returns a [`ParsedChunk`] for capacity reuse on future calls.
    pub(crate) fn return_chunk(&mut self, mut chunk: ParsedChunk, cap: usize) {
        if self.reusable_chunks.len() < cap {
            chunk.clear();
            self.reusable_chunks.push(chunk);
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

/// RAII worker-side guard installed BEFORE cloning `EpochJob` so EVERY
/// background worker acknowledges every published epoch exactly once even if a
/// panic occurs anywhere in the epoch body.
struct EpochFinishGuard<'a> {
    shared: &'a PoolShared,
    completed: bool,
}

impl Drop for EpochFinishGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        if !self.completed {
            self.shared.worker_failed.0.store(true, Ordering::SeqCst);
        }
        self.shared.done.0.fetch_add(1, Ordering::Release);
    }
}

fn shutdown_workers(shared: &PoolShared, handles: &mut Vec<JoinHandle<()>>) {
    shared.stop.0.store(true, Ordering::SeqCst);
    shared.epoch.0.fetch_add(1, Ordering::SeqCst);
    {
        let _guard = shared.park_mu.lock().unwrap_or_else(|e| e.into_inner());
        shared.park_cv.notify_all();
    }
    for handle in handles.drain(..) {
        let _ = handle.join();
    }
}

fn worker_main(shared: Arc<PoolShared>, tid: usize) {
    let mut local = WorkerLocal::new();
    // Initialize `seen_epoch` to the known initial generation (`0`) BEFORE
    // signaling startup so a late-starting worker can never miss epoch 1.
    let mut seen_epoch: usize = 0;

    // Startup acknowledgement.
    {
        let _g = shared.start_mu.lock().unwrap_or_else(|e| e.into_inner());
        shared.started.0.fetch_add(1, Ordering::Release);
        shared.start_cv.notify_all();
    }

    let spin_budget = Duration::from_micros(u64::from(shared.max_spin_us));

    loop {
        // 1. Real wall-clock hybrid spin phase (0 OS syscalls while hot).
        let mut cur = shared.epoch.0.load(Ordering::Acquire);
        if cur == seen_epoch && !shared.stop.0.load(Ordering::Acquire) && shared.max_spin_us > 0 {
            let deadline = Instant::now() + spin_budget;
            let mut batch_spins = 0u32;
            while cur == seen_epoch && !shared.stop.0.load(Ordering::Acquire) {
                core::hint::spin_loop();
                batch_spins += 1;
                if batch_spins >= 64 {
                    batch_spins = 0;
                    if Instant::now() >= deadline {
                        break;
                    }
                }
                cur = shared.epoch.0.load(Ordering::Acquire);
            }
        }

        // 2. Race-free cold park phase (SeqCst total order prevents lost wakes).
        if cur == seen_epoch && !shared.stop.0.load(Ordering::Acquire) {
            let mut guard = shared.park_mu.lock().unwrap_or_else(|e| e.into_inner());
            shared.parked.0.fetch_add(1, Ordering::SeqCst);
            while {
                cur = shared.epoch.0.load(Ordering::SeqCst);
                cur == seen_epoch && !shared.stop.0.load(Ordering::SeqCst)
            } {
                guard = shared
                    .park_cv
                    .wait(guard)
                    .unwrap_or_else(|e| e.into_inner());
            }
            shared.parked.0.fetch_sub(1, Ordering::SeqCst);
            drop(guard);
        }

        if shared.stop.0.load(Ordering::Acquire) {
            return;
        }
        seen_epoch = cur;

        // Install completion guard FIRST before touching job mutex or user work!
        let mut finish = EpochFinishGuard {
            shared: &shared,
            completed: false,
        };
        let _tls = TlsDepthGuard::enter();

        let slot = &shared.slots[tid - 1];
        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            let maybe_job = shared.job.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(job) = maybe_job {
                job.execute(tid, &mut local, Some(slot));
                // Drop `Arc<EpochJob>` explicitly BEFORE `finish` signals `done`.
                drop(job);
            }
        }));
        if let Err(payload) = caught {
            local.reset_after_panic();
            *slot.panic.lock().unwrap_or_else(|e| e.into_inner()) = Some(payload);
        }
        finish.completed = true;
        drop(_tls);
        drop(finish);
    }
}

/// Reusable native thread pool using the calling thread as Worker 0 plus
/// `N - 1` hybrid spin-then-park background workers.
pub struct ParallelPool {
    config: PoolConfig,
    pub(crate) shared: Arc<PoolShared>,
    pub(crate) dispatch_lock: Mutex<PoolControl>,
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
            epoch: PaddedAtomicUsize(AtomicUsize::new(0)),
            done: PaddedAtomicUsize(AtomicUsize::new(0)),
            parked: PaddedAtomicUsize(AtomicUsize::new(0)),
            started: PaddedAtomicUsize(AtomicUsize::new(0)),
            stop: PaddedAtomicBool(AtomicBool::new(false)),
            worker_failed: PaddedAtomicBool(AtomicBool::new(false)),
            park_mu: Mutex::new(()),
            park_cv: Condvar::new(),
            start_mu: Mutex::new(()),
            start_cv: Condvar::new(),
            job: Mutex::new(None),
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

    /// Publishes `job` to all `N - 1` background workers, runs Worker 0 on the
    /// calling thread, waits for all background workers to finish, and collects
    /// any panic payloads (returning them so the caller can release
    /// `dispatch_lock` BEFORE dropping/re-throwing panic payloads!).
    pub(crate) fn run_epoch(
        &self,
        control: &mut PoolControl,
        job: Arc<EpochJob>,
    ) -> Result<(), PanicPayloads> {
        let bg = self.shared.n_threads - 1;
        debug_assert!(bg > 0);
        let _tls = TlsDepthGuard::enter();

        // Clear any stale slot outputs/panics.
        control.main_local.main_output = None;
        for slot in self.shared.slots.iter() {
            *slot.output.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *slot.panic.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }

        *self.shared.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&job));
        self.shared.done.0.store(0, Ordering::Relaxed);
        self.shared.epoch.0.fetch_add(1, Ordering::SeqCst);
        if self.shared.parked.0.load(Ordering::SeqCst) > 0 {
            let _g = self
                .shared
                .park_mu
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.shared.park_cv.notify_all();
        }

        // Execute Worker 0 on the calling thread inside `catch_unwind`.
        let w0 = panic::catch_unwind(AssertUnwindSafe(|| {
            job.execute(0, &mut control.main_local, None);
        }));

        // Wait for all `N - 1` background workers to acknowledge this epoch.
        let mut spins = 0u32;
        while self.shared.done.0.load(Ordering::Acquire) < bg {
            if self.shared.worker_failed.0.load(Ordering::Acquire) {
                break;
            }
            spins = spins.wrapping_add(1);
            if spins < 20_000 {
                core::hint::spin_loop();
            } else {
                thread::yield_now();
            }
        }

        // Clear shared job reference BEFORE dropping local `job` so `Arc`
        // refcounts return to 1 cleanly.
        *self.shared.job.lock().unwrap_or_else(|e| e.into_inner()) = None;
        drop(job);

        let mut panics: Vec<Box<dyn Any + Send>> = Vec::new();
        if let Err(p) = w0 {
            control.main_local.reset_after_panic();
            panics.push(p);
        }
        for slot in self.shared.slots.iter() {
            if let Some(p) = slot.panic.lock().unwrap_or_else(|e| e.into_inner()).take() {
                panics.push(p);
            }
        }
        if !panics.is_empty() {
            // Drain any partial outputs before propagating.
            control.main_local.main_output = None;
            for slot in self.shared.slots.iter() {
                *slot.output.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            return Err(panics);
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
    /// and re-entrant calls).
    fn run_serial_unlocked(
        src: &str,
        options: &Options,
        fallback_bytes: usize,
    ) -> Result<(String, ParallelStats), InputTooLarge> {
        let mut session = Session::new();
        let html = session.to_html(src, options)?.to_owned();
        Ok((
            html,
            ParallelStats {
                tier: ExecutionTier::Serial,
                threads_used: 1,
                chunks_created: 1,
                shards_emitted: 1,
                fallback_bytes,
                ..ParallelStats::default()
            },
        ))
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
        check_input(src, options)?;
        let Some(mode) = stage1_mode(options) else {
            return Self::run_serial_unlocked(src, options, src.len());
        };
        if !self.is_healthy_parallel() || src.len() < self.config.tier1_threshold() {
            return Self::run_serial_unlocked(src, options, 0);
        }
        let gfm_mask = mode.gfm_mask();
        let outcome = {
            let mut control = self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            let shared_input = control.stage_input(src);
            if src.len() >= self.config.tier2_threshold() {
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
            Err(panics) => Self::propagate_panics_outside_lock(panics),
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
        let outcome = {
            let mut control = self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            let shared_input = SharedInput::SharedStr(Arc::clone(&src));
            if src.len() >= self.config.tier2_threshold() {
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
            Err(panics) => Self::propagate_panics_outside_lock(panics),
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
        check_input(src, options)?;
        let Some(mode) = stage1_mode(options) else {
            let (html, stats) = Self::run_serial_unlocked(src, options, src.len())?;
            return Ok((vec![html], stats));
        };
        if !self.is_healthy_parallel() || src.len() < self.config.tier1_threshold() {
            let (html, stats) = Self::run_serial_unlocked(src, options, 0)?;
            return Ok((vec![html], stats));
        }
        let gfm_mask = mode.gfm_mask();
        let outcome = {
            let mut control = self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            let shared_input = control.stage_input(src);
            if src.len() >= self.config.tier2_threshold() {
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
            }
        };
        match outcome {
            Ok(Some((shards, stats))) => Ok((shards, stats)),
            Ok(None) => {
                let (html, stats) = Self::run_serial_unlocked(src, options, src.len())?;
                Ok((vec![html], stats))
            }
            Err(panics) => Self::propagate_panics_outside_lock(panics),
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
        let outcome = {
            let mut control = self.dispatch_lock.lock().unwrap_or_else(|e| e.into_inner());
            let shared_input = control.stage_input(src);
            tier2::render_tier2(
                self,
                &mut control,
                shared_input,
                options,
                gfm_mask,
                Some(cuts),
                false,
            )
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
            Err(panics) => Self::propagate_panics_outside_lock(panics),
        }
    }
}

pub(crate) fn concat_shards(shards: &[String]) -> String {
    if shards.is_empty() {
        return String::new();
    }
    let total: usize = shards.iter().map(String::len).sum();
    let mut out = String::with_capacity(total);
    for shard in shards {
        out.push_str(shard);
    }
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
            if let Err(panics) = res {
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
            if let Err(panics) = res {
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
}
