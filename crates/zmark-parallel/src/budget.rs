//! Atomic pre-expansion reference-expansion budget with per-worker local
//! lease chunking implementing `zmark_core::stage1::parallel_seam::ReferenceBudget`.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::stage1::parallel_seam::ReferenceBudget;

/// Default local lease chunk size (8 KiB): eliminates per-reference cross-core
/// CAS contention on link-dense documents while strictly preserving the global
/// upper bound (`sum(leased) <= doc_ref_limit`).
const LEASE_CHUNK_BYTES: usize = 8 * 1024;

/// Cache-line-isolated bounded compare-exchange reference-expansion budget.
///
/// Guarantees that concurrent Stage-3 shards NEVER collectively expand more
/// than one document budget (`doc_ref_limit`), preventing multi-core DoS
/// amplification before the document-order commit/replay transaction runs.
#[repr(align(128))]
pub(crate) struct AtomicReferenceBudget {
    remaining: AtomicUsize,
}

impl AtomicReferenceBudget {
    #[inline]
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            remaining: AtomicUsize::new(limit),
        }
    }

    /// Creates a thread-local lease handle backed by this global budget.
    #[inline]
    pub(crate) fn lease(&self) -> WorkerBudgetLease<'_> {
        WorkerBudgetLease {
            global: self,
            local_remaining: Cell::new(0),
        }
    }

    /// Atomically reserves between `min_need` and `ideal` bytes (strictly
    /// `<= remaining`). Returns `0` if fewer than `min_need` bytes remain.
    #[inline]
    fn try_reserve_range(&self, min_need: usize, ideal: usize) -> usize {
        debug_assert!(min_need > 0 && ideal >= min_need);
        let mut current = self.remaining.load(Ordering::Relaxed);
        loop {
            if min_need > current {
                return 0;
            }
            let take = ideal.min(current);
            match self.remaining.compare_exchange_weak(
                current,
                current - take,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return take,
                Err(observed) => current = observed,
            }
        }
    }

    /// Returns unused leased bytes back to the global budget on lease drop.
    #[inline]
    fn release(&self, unused: usize) {
        if unused > 0 {
            self.remaining.fetch_add(unused, Ordering::Release);
        }
    }
}

/// Worker-local lease view over [`AtomicReferenceBudget`].
///
/// Serves small reference reservations out of a thread-local `Cell<usize>`
/// with zero atomic traffic, refilling from `global` in `LEASE_CHUNK_BYTES`
/// batches via bounded CAS and returning any unused remainder on `Drop`.
pub(crate) struct WorkerBudgetLease<'a> {
    global: &'a AtomicReferenceBudget,
    local_remaining: Cell<usize>,
}

impl Drop for WorkerBudgetLease<'_> {
    #[inline]
    fn drop(&mut self) {
        let unused = self.local_remaining.get();
        if unused > 0 {
            self.local_remaining.set(0);
            self.global.release(unused);
        }
    }
}

impl ReferenceBudget for WorkerBudgetLease<'_> {
    #[inline]
    fn try_reserve(&self, cost: usize) -> bool {
        if cost == 0 {
            return true;
        }
        let local = self.local_remaining.get();
        if cost <= local {
            self.local_remaining.set(local - cost);
            return true;
        }
        let deficit = cost - local;
        let ideal = deficit.max(LEASE_CHUNK_BYTES);
        let granted = self.global.try_reserve_range(deficit, ideal);
        if granted == 0 {
            return false;
        }
        self.local_remaining.set(local + granted - cost);
        true
    }

    #[inline]
    fn remaining(&self) -> usize {
        self.local_remaining
            .get()
            .saturating_add(self.global.remaining.load(Ordering::Acquire))
    }
}
