//! Execution tier classification and telemetry counters.

/// Which execution tier satisfied a [`ParallelPool`](crate::ParallelPool) call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecutionTier {
    /// Executed serially on the calling thread (below threshold, 1-thread pool,
    /// ineligible options/highlighter/extensions, nested call, or overflow
    /// fallback).
    #[default]
    Serial,
    /// Tier 1: serial Stage-1/2 block tape followed by parallel depth-0 Stage-3
    /// leaf rendering.
    Tier1LeafParallel,
    /// Tier 2: parallel speculative chunked Stage-1/2 parsing, strict-root
    /// boundary reconciliation, and parallel Stage-3 leaf rendering.
    Tier2SpeculativeChunked,
    /// Multi-document LPT batch execution (with optional intra-document
    /// splitting for large eligible documents).
    Batch,
}

/// Telemetry returned by `*_with_stats` methods for verification and
/// benchmarking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParallelStats {
    /// Active execution tier used for the call.
    pub tier: ExecutionTier,
    /// Pool thread count available for the call (`1` on serial/ineligible
    /// fallback).
    pub threads_used: usize,
    /// Number of Stage-1/2 chunks created (`1` for Tier 1, `>= 2` for Tier 2).
    pub chunks_created: usize,
    /// Number of depth-0 Stage-3 HTML shards emitted.
    pub shards_emitted: usize,
    /// Input bytes parsed speculatively in Tier 2 chunks `1..C`.
    pub speculative_bytes: usize,
    /// Physical bytes re-parsed during Tier 2 boundary reconciliation.
    pub repaired_bytes: usize,
    /// Number of Tier 2 speculative chunks completely superseded during repair.
    pub swallowed_chunks: usize,
    /// Number of Stage-3 shards replayed serially after a reference-expansion
    /// budget conflict or cap.
    pub budget_replayed_shards: usize,
    /// Input bytes processed through serial fallback (e.g., on tape overflow or
    /// ineligible options).
    pub fallback_bytes: usize,
}
