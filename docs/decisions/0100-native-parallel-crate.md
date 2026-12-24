# 0100. Native Multi-Core Rendering Crate (`zmark-parallel`)

## Context

`zmark-core` stays free of threads, I/O, global state, and `unsafe`, and both WebAssembly bundles (`zmark-wasm`) must stay compact with zero threading overhead. With the arena-free Stage-1/2/3 POD block-tape pipeline (decision 0099) and native GFM fast path (decision 0098), single-core CommonMark and GFM throughput reaches ~0.55–1.0 GiB/s on mixed corpora and tables. Large single documents (hundreds of KiB to multi-MiB) and multi-document batches benefit substantially from multi-core execution when byte-for-byte HTML equivalence and linear-time DoS safety are preserved.

## Decision

1. **Additive native-only crate (`crates/zmark-parallel/`):**
   - Keeps `#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`, and zero third-party runtime dependencies (`std` only).
   - Explicitly excluded from `wasm32` targets via `compile_error!`, leaving `zmark-core` thread-free and keeping both `.wasm` bundles unchanged (`+0` bytes from the parallel seams, with default/Wasm `Parser::link_defs` kept as a plain `&HashMap`).
2. **`Main = Worker 0` hybrid spin-then-park pool:**
   - Spawns `N - 1` persistent background threads with the calling thread executing Worker 0 (`N` total active threads, preventing `N + 1` oversubscription).
   - Uses `#[repr(align(128))]` cache-line isolation for cross-thread atomics and per-worker slots, startup acknowledgement, fallible spawning with RAII rollback, real wall-clock spin budgets before race-free `SeqCst` parking, complete unwind isolation and cleanup outside locks, and lock-independent serial fallback for nested/re-entrant calls.
   - Provides best-effort topology heuristics (`PoolConfig::new()` quiet default, `PoolConfig::batch()`) alongside explicit `PoolConfig::threads(n)` overrides.
3. **Thread-independent `zmark-core` seams (`stage1::parallel_seam`):**
   - Gated strictly under `#[cfg(all(feature = "stage1", not(target_family = "wasm")))]` with zero `std::sync` or atomics inside `zmark-core`.
   - Exposes opaque, constructible `ParsedChunk`, `EmitScratch` (moving `info_buf` and `tight_overflow` to worker-local storage), `'static` `TapeLinkDefs` (preserving decoded entities, escapes, and multiline text), bounded `TileCursor` parsing, strict Case A + Case C boundary reconciliation, an exact-budget initializer (`begin_parse_with_exact_budget`) without the 100,000-byte floor, and a thread-independent `ReferenceBudget` trait.
4. **Three byte-exact execution tiers (strict callback exclusion in v1):**
   - All registered `CodeHighlighter`s and non-canonical/arbitrary extensions fall back to lock-independent serial execution in v1 (including in batch mode) without invoking `instance()` as a probe.
   - **Batch LPT + intra-document splitting (`>= 64 KiB`):** longest-first work stealing that overlaps Stage-1/2 parsing of large eligible documents with small-document rendering and fans out large documents' Stage-3 shards across all cores.
   - **Tier 1 (`>= 64 KiB`, zero speculation):** serial Stage-1/2 block tape followed by parallel depth-0 Stage-3 leaf rendering using leased bounded compare-exchange pre-expansion reservations on `ReferenceBudget` (computing reference cost before cloning any destination or title), committing the longest valid document-order prefix and serially replaying any remaining suffix with the exact remaining budget.
   - **Tier 2 (`>= 256 KiB`, speculative chunked parsing):** parallel bounded Stage-1/2 chunk parsing recording an append-only duplicate-preserving link-definition occurrence log and strict-root synchronization points (`open == [Document] && definition_tail.is_none()`), reconciled monotonically with strict Case A + Case C repair (`<= 2N` logical coverage), single-pass first-wins definition merge after prefix trimming, and parallel Stage-3 emission.

## Consequences

- `zmark-core` remains strictly single-threaded, `#![forbid(unsafe_code)]`, free of global mutable state, and unchanged on WebAssembly.
- `zmark-parallel` scales multi-document batches and large CommonMark/GFM documents across multiple cores while maintaining 100% byte-for-byte HTML parity, deterministic reference-budget caps, and clean panic/drop lifecycle semantics.
- Future work can evaluate optional Case B boundary shortcuts or parallel scatter after measuring single-copy `String` concatenation across hardware targets.
