# 0100 — Arena-free one-call block tape and 64-byte SIMD Stage-1 classifier

## Context

Decisions 0088, 0089, 0091, 0092, 0097, and 0099 removed inline AST
allocation and GFM extension-hook overhead from `Session::to_html` and
`to_html`, yet the one-call HTML path still paid four structural costs
inherited from the tree parser:

1. **Arena and span construction** — allocating 60-byte `Node` records,
   child lists, `Gathered` copies, `TextMap` line-anchor tables, and
   `SpannedDef` entries that HTML rendering never reads, followed by a
   `Drop` walk over every node on `Session::recycle`.
2. **Repeated per-byte scans** — scanning lines separately for line
   endings, inline stop bytes, HTML escape bytes, and GFM triggers
   instead of classifying input once in L1d-resident 64-byte SIMD
   blocks.
3. **Link-reference definition overhead** — building `SpannedDef` and
   `TextMap` records and heap-allocating keys even for duplicate
   definitions.
4. **Work-stack rendering** — pushing and popping `Step` entries to
   walk the arena tree in Stage 3 even when blocks can stream linearly.

At the same time, `zmark-core` must remain strictly
`#![forbid(unsafe_code)]`, preserve 100% byte-for-byte HTML equivalence
with `parse_with` + `render_with`, keep full 32-bit (`u32::MAX`) input
range without silent truncation, and compile no new code into
WebAssembly bundles.

## Decision

- Add an opt-in Cargo feature `stage1` on `zmark-core` (off by default
  in `zmark-core`, enabled as a dependency feature of `zmark-parallel`),
  gated everywhere behind
  `#[cfg(all(feature = "stage1", not(target_family = "wasm")))]`.
  Default builds of `zmark-core` and WebAssembly targets compile none
  of it.
- Extend `zmark-simd` with runtime per-function AVX2 / SSSE3 / SSE2
  dispatch on little-endian x86-64 (no AVX-512) and portable ARMv8.0-A
  NEON on little-endian AArch64 for 64-byte structural classification
  (`classify_tile_64`, `classify_line_and_stop`), HTML escape masks
  (`html_special_masks`), table pipe/cell scans (`find_table_pipe`,
  `find_table_cell_end`, `table_pipe_masks`), and GFM autolink bigram
  scans (`find_gfm_autolink_bigram`). CI configures Miri across all
  four tiers (x86-64 SSE2, SSSE3, AVX2; AArch64 NEON), and
  `fuzz/fuzz_targets/simd_scan.rs` mirrors all seven new primitives
  against scalar references.
- In `Session::to_html` and `to_html`, activate the three-stage
  arena-free pipeline (`crates/zmark-core/src/stage1/`) when:
  - `stage1` is compiled in (non-WebAssembly);
  - `!options.uses_reference_code_span_memo()`; and
  - either `options.is_empty()` (plain CommonMark, with or without a
    `CodeHighlighter`), or `native-gfm` is compiled in and
    `options.prepared().native_gfm && options.code_highlighter().is_none()`
    (the exact non-delegable five-extension canonical GFM predicate
    from decision 0099).
- Structure the pipeline as three cache-friendly stages sharing one
  zero-`Drop` reusable `TapeScratch` inside `Session`:
  1. **Stage 1 (`tile.rs`):** L1d-resident sliding tile classifier
     (configurable across `4 KiB`, `8 KiB`, and `16 KiB` tiles; default
     `4 KiB` on x86-64 and `8 KiB` on AArch64 and other targets)
     consuming `zmark_simd::classify_line_and_stop` for CommonMark
     (2 masks per 64 bytes) and `zmark_simd::classify_tile_64` for
     canonical GFM (4 masks per 64 bytes, with explicit tile-boundary
     fixup for `ww` and `:/` bigrams), with an exact scalar fallback
     when `simd` is disabled.
  2. **Stage 2 (`blocks.rs`, `linkdefs.rs`, `tape.rs`):** An arena-free
     CommonMark and native-GFM block state machine that emits fixed
     16-byte POD `BlockOp` records (`size_of::<BlockOp>() == 16`,
     `!needs_drop::<BlockOp>()`) and 8-byte POD `LineSlice` records
     with a parallel `rebuilt_bits: Vec<u64>` bitset so every slice
     retains the full `u32::MAX` range (never stealing bits or
     truncating table columns to `u16`). All `rebuilt_buf` appends
     (for NUL expansion to U+FFFD or partial tabs) and 32-bit index
     allocations use checked arithmetic and return `None` on overflow,
     falling back transparently to the arena pipeline. List tightness
     is tracked in O(1) per open stack frame with retroactive 1-bit
     patching on `OpenList`, matching decision 0071's `DefinitionTail`
     semantics. Link reference definitions skip `SpannedDef` and
     `TextMap`, normalize ASCII labels on a 256-byte stack buffer, and
     borrow clean URLs and titles directly from `src`. Native GFM
     tables store full 32-bit column counts and flat cell ranges in
     zero-`Drop` `TapeTables`, reusing `zmark_simd::find_table_cell_end`
     and Stage-1 tile masks to tag clean and no-GFM-inline cells in
     one pass.
  3. **Stage 3 (`emit.rs`):** A single linear pass over `tape` with no
     `Vec<Step>` work stack. Fenced code info strings share
     `basic_html::language_word` so language tokens end at any ASCII
     whitespace (decision 0096, amended). List and blockquote tightness
     tracks the first 64 nesting levels in a `u64` bit register and
     spills cleanly into `tight_overflow: Vec<bool>` past depth 64.
     Leaves and table cells marked `LEAF_CLEAN` / `CELL_CLEAN` bypass
     inline parsing and HTML escaping via direct copy, enforcing all
     CommonMark invariants (`\x0B`/`\x0C` trailing trim, internal
     line-end space/hard-break checks, continuation indentation,
     CommonMark §6.2 intraword ASCII alphanumeric `_` verification,
     and all four HTML block kind-1 closers). Leaves marked
     `LEAF_HTML_ESC_ONLY` / `CELL_HTML_ESC_ONLY` call
     `escape_html_into` directly; GFM leaves proved free of `~`, `@`,
     `ww`, `:/`, and `&` (`LEAF_NO_GFM_INLINE` / `CELL_NO_GFM_INLINE`)
     stream through plain `render_inlines` while `TapeSink` still
     applies GFM tagfilter on raw HTML and implements decision 0092's
     scan-linking interface; remaining complex leaves stream through
     `InlineSession` in strict document order against one shared
     reference-expansion budget.

## Consequences

- `zmark-core` remains `#![forbid(unsafe_code)]`, free of global mutable
  state (both the Stage-1 tile size and activation counter live on each
  `Session` instance), preserves all public APIs and C/Wasm ABIs
  unchanged, and compiles none of `stage1` on WebAssembly.
- Recycling `Session` between documents drops zero `BlockOp` elements
  and clears `TapeScratch` in O(1), avoiding heap allocations on warm
  `Session` runs for many workloads without link reference definitions
  (though inline constructs such as `www.` autolinks can still allocate
  per link).
- Parity tests (`tests/stage1_tape.rs`, `zmark-ext/tests/one_call_gfm.rs`,
  `zmark-ext/tests/cmark_gfm.rs`) verify activation, rejection of
  delegated-token spoof wrappers, decoded highlighter language arguments,
  and byte-for-byte HTML equivalence against `parse_with` +
  `render_with` across all 652 CommonMark 0.31.2 examples, the GFM
  specs, the `cmark-gfm` corpus, all three tile sizes (`4 KiB`,
  `8 KiB`, `16 KiB`), all three `RawHtml` policies, `Options::safe()`,
  deep nesting past 64 levels, and randomized property tests.
- `fuzz/Cargo.toml` makes default M31, standalone `native-gfm`, and
  combined `simd,native-gfm,stage1` selectable via features so CI fuzz
  runs can exercise each configuration.
