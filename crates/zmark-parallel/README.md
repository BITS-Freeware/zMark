# zmark-parallel

Native multi-core Markdown-to-HTML rendering pool for zMark (decision 0099).

`zmark-parallel` is an additive, native-only workspace crate (`#![forbid(unsafe_code)]`, zero third-party runtime dependencies) that keeps `zmark-core` completely thread-free and adds zero bytes to WebAssembly builds.

## Usage

```rust,no_run
use zmark_core::extension::Options;
use zmark_parallel::{ParallelPool, PoolConfig};

let pool = ParallelPool::new(PoolConfig::new().threads(4));
let html = pool.to_html("# Hello\n\n*world*\n", &Options::new()).unwrap();
```

### Canonical GFM Options

For parallel GFM rendering, use [`gfm_options()`] (when the default `native-gfm` feature is enabled), which builds canonical GFM options directly from `zmark-core` without requiring a separate `zmark-ext` dependency. If you build GFM options through `zmark-ext`, enable `zmark-ext`'s `native-gfm` feature so the parallel tiers recognize the canonical GFM pipeline.
