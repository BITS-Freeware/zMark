//! Native multi-core Markdown-to-HTML rendering pool for `zMark`
//! (decision 0099).
//!
//! `zmark-parallel` is an additive, native-only crate (`#![forbid(unsafe_code)]`,
//! zero third-party runtime dependencies) that leaves `zmark-core` completely
//! thread-free and adds zero bytes to WebAssembly builds.
//!
//! It guarantees **byte-for-byte HTML equivalence** with
//! [`zmark_core::Session::to_html`] across all thread counts (`1..=N`) via
//! three execution tiers:
//!
//! - **Batch LPT + intra-document splitting (`>= 64 KiB`):** longest-first
//!   batch work-stealing that splits large eligible documents so a single
//!   straggler never stalls a multi-document batch.
//! - **Tier 1 (`>= 64 KiB`, zero speculation):** serial Stage-1/2 block tape
//!   followed by parallel depth-0 Stage-3 leaf rendering with atomic
//!   pre-expansion reference-budget transactions and exact-budget suffix replay.
//! - **Tier 2 (`>= 256 KiB`, speculative chunked parsing):** parallel bounded
//!   Stage-1/2 chunk parsing with strict-root reconciliation (`<= 2N` logical
//!   coverage), duplicate-preserving definition logs, and parallel Stage-3.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

#[cfg(target_family = "wasm")]
compile_error!(
    "zmark-parallel is a native-only crate; use zmark-core or zmark-wasm on WebAssembly targets"
);

mod batch;
mod budget;
mod config;
mod pool;
mod stats;
mod tier1;
mod tier2;

pub use config::PoolConfig;
pub use pool::ParallelPool;
pub use stats::{ExecutionTier, ParallelStats};

/// Builds a canonical GitHub Flavored Markdown [`Options`](zmark_core::extension::Options)
/// value wired to `zmark-core`'s native GFM fast path (`tables`,
/// `strikethrough`, `autolink`, `tasklist`, `tagfilter`).
///
/// Downstream callers using `zmark-parallel` can pass the returned options
/// directly to [`ParallelPool::to_html`] and [`ParallelPool::render_batch`]
/// without enabling `zmark-ext/native-gfm`. Callers that construct GFM
/// options through `zmark-ext` instead should enable `zmark-ext`'s
/// `native-gfm` feature so Tier 1 and Tier 2 activate cleanly.
#[cfg(feature = "native-gfm")]
#[must_use]
pub fn gfm_options() -> zmark_core::extension::Options {
    let mut opts = zmark_core::extension::Options::new();
    opts.extension(zmark_core::native_gfm::tables())
        .extension(zmark_core::native_gfm::strikethrough())
        .extension(zmark_core::native_gfm::autolink())
        .extension(zmark_core::native_gfm::tasklist())
        .extension(zmark_core::native_gfm::tagfilter());
    opts
}
