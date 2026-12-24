# 0099 — Arena-free one-call block tape and 64-byte SIMD Stage-1 classifier

## Context

Decisions 0088, 0089, 0091, and 0098 removed inline AST allocation and
GFM extension-hook overhead from `Session::to_html` and `to_html`, yet
the one-call HTML path still paid four structural costs inherited from
the tree parser:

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
range without silent truncation, and add zero bytes to WebAssembly
bundles.

## Decision

- Add an opt-in, default-off Cargo feature `stage1` on `zmark-core`,
  gated everywhere behind
  `#[cfg(all(feature = "stage1", not(target_family = "wasm")))]`.
  Default builds and WebAssembly targets compile none of it.
- In `Session::to_html` and `to_html`, activate the three-stage
  arena-free pipeline (`crates/zmark-core/src/stage1/`) when:
  - `stage1` is compiled in (non-WebAssembly);
  - `!options.uses_reference_code_span_memo()`; and
  - either `options.is_empty()` (plain CommonMark, with or without a
    `CodeHighlighter`), or `native-gfm` is compiled in and
    `options.prepared().native_gfm && options.code_highlighter().is_none()`
    (the exact unforgeable five-extension canonical GFM predicate from
    decision 0097).
- Structure the pipeline as three cache-friendly stages sharing one
  zero-`Drop` reusable `TapeScratch` inside `Session`:
  1. **Stage 1 (`tile.rs`):** L1d-resident sliding tile classifier
     (configurable across `4 KiB`, `8 KiB` default, and `16 KiB` tiles)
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
     `Vec<Step>` work stack. List and blockquote tightness tracks the
     first 64 nesting levels in a `u64` bit register and spills
     cleanly into `tight_overflow: Vec<bool>` past depth 64. Leaves
     and table cells marked `LEAF_CLEAN` / `CELL_CLEAN` bypass inline
     parsing and HTML escaping via direct `memcpy`, enforcing all
     CommonMark invariants (`\x0B`/`\x0C` trailing trim, internal
     line-end space/hard-break checks, continuation indentation,
     CommonMark §6.2 intraword ASCII alphanumeric `_` verification,
     and all four HTML block kind-1 closers). Leaves marked
     `LEAF_HTML_ESC_ONLY` / `CELL_HTML_ESC_ONLY` call
     `escape_html_into` directly; GFM leaves proved free of `~`, `@`,
     `ww`, `:/`, and `&` (`LEAF_NO_GFM_INLINE` / `CELL_NO_GFM_INLINE`)
     stream through plain `render_inlines` while `TapeSink` still
     applies GFM tagfilter on raw HTML; remaining complex leaves stream
     through `InlineSession` in strict document order against one
     shared reference-expansion budget.

## Consequences

- `zmark-core` remains `#![forbid(unsafe_code)]`, free of global mutable
  state (both the Stage-1 tile size and activation counter live on each
  `Session` instance), preserves all public APIs and C/Wasm ABIs
  unchanged, and adds zero bytes to WebAssembly targets.
- Recycling `Session` between documents drops zero elements and clears
  `TapeScratch` in O(1), yielding zero warm heap allocations on
  documents without link reference definitions (including tables,
  prose, CRLF inputs, and nested lists/blockquotes).
- Parity tests (`tests/stage1_tape.rs`, `zmark-ext/tests/one_call_gfm.rs`,
  `zmark-ext/tests/cmark_gfm.rs`) verify activation and byte-for-byte
  HTML equivalence against `parse_with` + `render_with` across all 652
  CommonMark 0.31.2 examples, the GFM specs, the `cmark-gfm` corpus,
  all three tile sizes (`4 KiB`, `8 KiB`, `16 KiB`), all three
  `RawHtml` policies, `Options::safe()`, deep nesting past 64 levels,
  and randomized property tests.
