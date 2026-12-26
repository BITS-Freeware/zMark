# zmark-parallel

Native multi-core Markdown-to-HTML rendering pool for zMark (decision 0101). It converts large CommonMark and GitHub Flavored Markdown documents, and multi-document batches, across multiple threads while matching `zmark_core::Session::to_html` byte for byte at every thread count.

`zmark-core` stays single-threaded and portable to WebAssembly, so multi-core execution lives here in a separate native-only workspace crate (`#![forbid(unsafe_code)]`, standard library only, rejected at compile time on `wasm32`). This crate is currently kept unpublished (`publish = false`) inside the workspace while its API settles; it is not part of the crates.io release set yet.

## Usage

```rust
use zmark_core::extension::Options;
use zmark_parallel::{ParallelPool, PoolConfig};

let pool = ParallelPool::try_new(PoolConfig::new()).expect("spawn workers");
let options = Options::safe();

let html = pool
    .to_html("# Hello\n\nSome *text*.", &options)
    .expect("within the input limit");
assert_eq!(html, "<h1>Hello</h1>\n<p>Some <em>text</em>.</p>\n");

let docs = ["# One\n", "# Two\n"];
let batch = pool
    .render_batch(&docs, &options)
    .expect("within the input limit");
assert_eq!(batch, vec!["<h1>One</h1>\n", "<h1>Two</h1>\n"]);
```

### Canonical GFM options

For parallel GitHub Flavored Markdown rendering, build options with `zmark_parallel::gfm_options()` (enabled with the default `native-gfm` feature). It wires `zmark-core`'s canonical five-extension GFM sequence directly without needing a separate `zmark-ext` dependency. If you build GFM options through `zmark-ext` instead, turn on `zmark-ext`'s `native-gfm` feature so the parallel tiers recognize the canonical GFM pipeline.

## How it runs

The calling thread acts as Worker 0 and the pool spawns `N - 1` persistent background threads. `PoolConfig::new()` uses best-effort OS heuristics for interactive machines, `PoolConfig::batch()` uses best-effort heuristics targeting permitted physical cores, and `PoolConfig::new().threads(n)` sets an exact active thread count. Idle workers spin for `max_spin_us` before parking on a condition variable.

Each call selects an execution tier automatically:

- **Serial** for inputs below `tier1_min_bytes` (64 KiB by default), 1-thread pools, nested or re-entrant calls, or options with a code highlighter or non-canonical extensions.
- **Tier 1 (64 KiB and up)** builds the Stage-1/2 block tape serially and renders depth-0 leaves in parallel, keeping link reference expansion within the same document-order budget as a serial parse.
- **Tier 2 (256 KiB and up)** parses chunks in parallel, reconciles chunk boundaries to strict document-root states, merges link reference definitions in document order, and renders leaves in parallel.
- **Batch (`render_batch` and `try_render_batch`)** schedules documents longest-first and splits large eligible documents (64 KiB and up by default) across workers so one long document does not stall a batch.

Use `to_html_shared(Arc<str>, &options)` to avoid copying the input into the pool buffer, `to_html_into(&src, &options, &mut out)` to reuse a caller-owned output `String` (avoiding repeated page faults on warm calls), `to_html_chunks(&src, &options)` / `to_html_chunks_into(&src, &options, &mut chunks)` to receive ordered HTML shards without a final concatenation copy (recycling shard capacities on repeated calls, suitable for external `std::io::IoSlice` vectored writes in I/O-owning callers), and the `*_with_stats` methods (`ParallelStats`, `ExecutionTier`) for telemetry.

Default features on `zmark-parallel` enable `simd` (`zmark-core/simd`) and `native-gfm` (`zmark-core/native-gfm`), alongside `zmark-core/stage1`. Building `zmark-parallel` with `--no-default-features` keeps CommonMark parallel rendering active without `simd` or `native-gfm`.

## License

Licensed under either of [Apache License, Version 2.0](../../LICENSE-APACHE) or [MIT license](../../LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
