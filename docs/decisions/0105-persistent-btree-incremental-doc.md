# 0105 — Persistent B-tree `IncrementalDoc` engine and additive delta bindings

## Context

Decision 0045 introduced `zmark_incremental::Editor`, a whole-source
incremental updater over `Document<'src>` that diffs old and new source
strings, reparses a single changed window, and remounts unchanged top-level
blocks into a fresh or reused arena. Decision 0068 added `Editor::update_owned`
(`zmark_update_in_place`) to avoid copying unchanged subtrees.

For interactive editors editing large Markdown documents (`>= 1 MiB`) at
keystroke cadence, three structural limits remained in `Editor`:

1. **Whole-document linear work per keystroke:** Diffing two full-document
   strings (`O(N)`), rewriting every shifted tail node's `Span` (`O(N)`),
   re-rendering the entire HTML output (`O(N)`), and recomputing whole-tree
   `HeadingIdentifiers` slugs and `Footnotes` numbering/footers (`O(N)`) scale
   with total document size rather than edit locality.
2. **Whole-document source borrow lifetime:** `Document<'src>` borrows the
   contiguous input string, requiring `zmark-ffi`'s `OwnedDocument` to erase
   lifetimes via `std::mem::transmute` (decision 0028) and preventing `O(1)`
   structural snapshots or whole-line page sharing across revisions.
3. **Lack of revisioned HTML patches and lazy viewport rendering:** Editors
   driving a DOM or virtualized preview need either exact revisioned byte-range
   HTML splices (`EagerEditReport`) or zero-HTML-render dirty block ranges
   (`LazyInvalidation`) paired with on-demand `render_block_range`.

## Decision

- **Ship an additive, persistent, lifetime-free (`'static`) `IncrementalDoc`
  engine in `zmark-incremental`, leaving `Editor`, `OwnedDocument`, and
  existing `zmark-abi-1.txt` declarations 100% unchanged (migrating `Editor`
  and `OwnedDocument` onto the new engine remains deferred):**
  - **Cache-line-aligned SoA B-tree (`B = 16` frozen default):** Store
    top-level document partitions in persistent `Arc`-shared `BlockPage` leaves
    (`16..=32` top-level blocks / `<= 4096 B` target) inside a Structure-of-Arrays
    B-tree (`#[repr(align(64))]` internal nodes with dense prefix-sum arrays for
    bytes, UTF-16 code units, top-level blocks, and cached HTML byte lengths).
    Branching factor `B = 16` was frozen after parameter sweeps across
    `B ∈ {8, 16, 32}` showed `B = 16` balances 2–3-level tree depth on `1 MiB`
    documents against compact `Arc::make_mut` path-copy footprints and cache-line
    prefetch locality.
  - **Whole-line page partition and lifetime-free `PageArena` / `PageText`:**
    Each `BlockPage` owns its whole-line `Arc<str>` source slice and a compact
    lifetime-free AST (`PageArena` / `PageText`), making both `IncrementalDoc`
    and `IncrementalSnapshot` strictly `'static` with `#![forbid(unsafe_code)]`
    in `zmark-incremental`, `zmark-core`, and `zmark-ext`, and **zero
    `std::mem::transmute`** in `zmark-ffi`'s `IncrementalDoc` wrapper.
  - **Two-phase incremental core seam (`_incremental-seam` feature):** Gate
    `parse_fragment_blocks`, `parse_fragment_blocks_until_sync`,
    `parse_fragment_inlines`, and `parse_fragment_inlines_range` in
    `zmark-core` (and verified built-in classification helpers in `zmark-ext`)
    behind the internal `_incremental-seam` feature enabled only by
    `zmark-incremental`, so non-incremental builds (`./html`, `./html-simd`,
    `zmark-ffi --no-default-features`) compile `0 B` of incremental code.
  - **Neutral-boundary convergence with dual probe cap and linear streaming
    Phase-1 fallback:** Preserve whole-document unclaimed
    prologue protection (including late front-matter closers typed past page 0)
    and CRLF-vs-LF closer priority, require actual parser closure
    (`!last_block_unclosed && last_block_span_end < src.len()`) so blank lines
    inside unclosed fences or HTML blocks 1–5 never count as top-level neutral
    boundaries, and bound speculative forward probing to `<= 4` probes and
    `<= 16 KiB` cumulative bytes before switching to a linear streaming Phase-1
    fallback.
  - **`OrderTree`, two-phase `LinkDefIndex`, and verified built-in dependency
    indexes:** Maintain document-order page comparisons via a
    parent-pointer `OrderTree`, resolve link reference definitions through a
    two-phase `LinkDefIndex` with pre-allocation global `ReferenceBudget`
    enforcement, and maintain verified incremental indexes for built-in
    `HeadingIdentifiers` (ownership-transfer 2-key slug closure) and
    `Footnotes` (`FooterCache` + cross-index invalidation). Seed heading-slug
    and footnote reconciliation from *all* transitively invalidated pages (not
    only the edited window), enforce shared `IndexWorkBudget` caps with exact
    fallback, and retain canonical tombstone-free capacity accounting.
  - **Split eager vs. lazy edit contracts, `O(1)` snapshots, and atomic
    rollback:**
    - Cold open (`IncrementalDoc::parse`) is strictly lazy (zero eager HTML
      rendering).
    - Eager edits (`apply_edit_eager`, `apply_edit_utf16_eager`) materialize
      dirty pages and emit `EagerEditReport` containing sorted, non-overlapping
      `HtmlSplice` patches plus an optional `footer_patch` indexed into
      `base_revision`'s HTML, alongside `changed_spans` and `fell_back_to_full`.
    - Lazy edits (`apply_edit_lazy`, `apply_edit_utf16_lazy`) perform zero HTML
      rendering and emit `LazyInvalidation` (`dirty_block_ranges`,
      `footer_dirty`) paired with on-demand `try_render_block_range`.
    - `snapshot()` clones only the persistent B-tree root `Arc` and lightweight
      metadata in `O(1)` (never cloning `GlobalIndexes`); `restore()` rejects
      foreign-lineage snapshots (`EditError::ForeignSnapshot`), resyncs
      `GlobalIndexes`, and advances `revision()` monotonically.
    - Every fallible error (`EditError` — out-of-bounds, invalid UTF-8
      boundary, UTF-16 surrogate split, input size limit, checked `u64`/`usize`
      `HtmlLengthOverflow`, revision mismatch, or foreign snapshot) rolls back
      atomically, leaving the document, indexes, and caches byte-for-byte
      unchanged.
- **Strictly additive bindings across C, WebAssembly, Python, and Swift (all
  calling fallible `try_html()` / `try_render_block_range()` exclusively):**
  - **C ABI (`crates/zmark-ffi`):** Add strictly additive `zmark_incremental_*`
    entry points and structs (`zmark_incremental_doc`, `zmark_snapshot`,
    `zmark_html_splice`, `zmark_eager_edit_report`, `zmark_block_range`,
    `zmark_lazy_invalidation`) behind `#[cfg(feature = "incremental")]`,
    preserving every existing declaration in `crates/zmark-ffi/abi/zmark-abi-1.txt`
    and `crates/zmark-ffi/include/zmark.h` untouched. Borrowed report/problem
    views are invalidated on the next mutating call or `zmark_incremental_free`,
    and are verified under Miri in `crates/zmark-ffi/tests/soundness.rs` plus
    C11/C++17 tests in `crates/zmark-ffi/c-tests/`. The two reports start
    with `size_t struct_size`, so a 1.x release can add fields to them
    (decision 0069, amended).
  - **WebAssembly default `@bits-freeware/zmark` (`full`) module
    (`crates/zmark-wasm`):**
    - Ship `IncrementalDoc` and `IncrementalSnapshot` directly inside the
      default SIMD-free `@bits-freeware/zmark` (`./`, `full`) module at full
      `-O3` for `zmark-core`, `zmark-ext`, and `zmark-incremental`, sharing one
      `default()` initialization and one set of `Options`/`Problem` class
      identities with `Document`, `HostExtension`, and the exporters (rather
      than splitting a fourth `./incremental` subpath).
    - Amend decision 0029's `./` budget to **`1,474,560 B` (`1,440 KiB`) raw /
      `606,208 B` (`592 KiB`) named-file gzipped** (`binaryen >= 133`,
      `gzip -9 -c`) with **`0` `simd128` opcodes**, while keeping
      `@bits-freeware/zmark/html` (`449,156 / 195,692 B`, `0 B` raw delta, `0`
      `simd128` opcodes) under decision 0075's unchanged cap and keeping opt-in
      `@bits-freeware/zmark/html-simd` (`616,380 / 256,258 B`, `0 B` raw delta,
      `simd128` enabled) under decision 0104's unchanged cap.
    - Enable safe (`#![forbid(unsafe_code)]`) `native-gfm` by default in
      `zmark-core`, `zmark-ext`, `zmark-ffi` (`default` and `c-abi`),
      `zmark-cli`, and `zmark-python` (keeping `zmark-core/simd` opt-in per
      decision 0087 so `unsafe` remains opt-in, and keeping `zmark-core/stage1`
      opt-in because its scalar 4-mask GFM fallback without `simd` regresses
      GFM throughput by 10–37% relative to fused scan). The workspace
      dependency entries for `zmark-core` and `zmark-ext` set
      `default-features = false` so `./html` compiles `0 B` of `native-gfm` or
      incremental code while preserving MSRV 1.85.0 workspace inheritance.
    - Validate every JS numeric range strictly as a non-negative safe integer
      (`0 <= x <= 2^53 - 1`, finite, integral, `typeof x === "number"`),
      rejecting `NaN`, `Infinity`, negatives, fractions, non-numbers, and
      unsafe integers without silent truncation.
    - Check `tools/parity.py`'s `zmark_incremental_*` JS counterparts directly
      against `crates/zmark-wasm/pkg/zmark.d.ts`, and assert in
      `crates/zmark-wasm/js-tests/contract.mjs` that `IncrementalDoc` and
      `IncrementalSnapshot` are present on `./` (`full`) and absent on `./html`
      and `./html-simd`.
  - **Python (`crates/zmark-python`) & Swift (`bindings/swift`):** Expose
    matching `IncrementalDoc` / `IncrementalSnapshot` / `EagerEditReport` /
    `HtmlSplice` / `LazyInvalidation` surfaces (`ZMarkIncrementalDoc` /
    `IncrementalDoc` in Swift), synced in `_zmark.pyi`, `tools/parity.py`
    (`docs/bindings.md`), and cross-binding multi-edit parity
    (`tools/cross_incremental.py` over `tests/bindings/incremental_cases.jsonl`),
    plus the dedicated `fuzz/fuzz_targets/incremental_doc.rs` target.

## Consequences

| Module (`@bits-freeware/zmark`) | Enforced Cap (raw / gz) | Measured (`binaryen 133`, named-file `gzip -9 -c`) | `simd128` Opcodes |
| --- | ---: | ---: | ---: |
| `./` (`pkg/zmark_bg.wasm`) | `1,474,560` / `606,208` | `1,415,709` / `587,400` (`+18,808 B` gz headroom) | `0` |
| `./html` (`pkg/html/zmark_bg.wasm`) | `458,752` / `196,608` | `449,156` / `195,692` (`0 B` raw delta; `+916 B` gz headroom) | `0` |
| `./html-simd` (`pkg/html-simd/zmark_bg.wasm`) | `655,360` / `258,048` | `616,380` / `256,258` (`0 B` raw delta; `+1,790 B` gz headroom) | enabled |

- Headline edit performance on the `1 MiB` (`1,048,932 B`, `2,916` sections,
  GFM + `footnotes` + `heading_identifiers`, frozen `B = 16`) benchmark across
  six CPU architectures (arm64 macOS (Apple M4 Max) V8 measured on the final
  default `./` `full` Wasm binary; rows marked `†` retain V8 numbers from the
  pre-promotion standalone `-O3` Wasm build):

| Architecture | Native `para_mid` | Native `heading_slug` | Native `fn_body` | Native `fn_label_lazy` | Native `cold_open` | V8 `para_mid` | V8 `heading_slug` | V8 `fn_body` | V8 `fn_label_lazy` | V8 `cold_open` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| arm64 macOS (Apple M5) `†` | `8.31 µs` | `9.30 µs` | `10.97 µs` | `43.72 µs` | `1.226x` | `17.37 µs` | `18.85 µs` | `23.02 µs` | `74.78 µs` | `1.181x` |
| arm64 macOS (Apple M4 Max) | `9.72 µs` (`~447x`, `29` allocs / `11.01 KiB`) | `10.80 µs` | `12.79 µs` | `52.19 µs` | `1.257x` | `17.98 µs` (`~556–834x`) | `20.11 µs` | `23.58 µs` | `84.01 µs` | `1.153x` |
| arm64 macOS (Apple M2) `†` | `12.28 µs` | `13.90 µs` | `16.00 µs` | `67.64 µs` | `1.268x` | `22.20 µs` | `24.23 µs` | `29.30 µs` | `102.89 µs` | `1.233x` |
| x86-64 Linux (AMD Ryzen 7 5800X3D, 96 MiB L3) | `16.19 µs` | `18.06 µs` | `22.48 µs` | `108.09 µs` | `1.269x` | — | — | — | — | — |
| x86-64 Linux (Intel Core i5-12500T, 18 MiB L3) `†` | `17.28 µs` | `19.49 µs` | `23.11 µs` | `108.36 µs` | `1.321x` | `37.42 µs` (`33.88 µs` eof-ref) | `34.94 µs` | `42.05 µs` | `139.05 µs` | `1.297x` |
| x86-64 Linux (Intel Core i7-4785T, 8 MiB L3) `†` | `30.95 µs` | `35.80 µs` | `46.80 µs` | `209.08 µs` | `1.236x` | `83.10 µs` (`76.94 µs` eof-ref) | `87.15 µs` | `105.70 µs` | `290.75 µs` | `1.242x` |

- Verification across all six architectures and full CI gates: `1,920,000`
  combined zero-escape multi-page multi-profile differential fuzz runs
  (`10.35M` ops across arm64 macOS (Apple M4 Max) and x86-64 Linux (AMD Ryzen 7
  5800X3D), `0` divergences), `9/9` linear DoS scaling checks passing on arm64
  macOS (Apple M4 Max), x86-64 Linux (AMD Ryzen 7 5800X3D), and x86-64 Linux
  (Intel Core i7-4785T), `19/19` `iai-callgrind --strict` benchmarks passing,
  MSRV `1.85.0`, Miri C ABI soundness (`0` UB), `cargo-semver-checks
  --release-type minor`, macOS and iOS Simulator `16/16` XCTest/`WKWebView`
  suites, and full `ZMARK_REQUIRE_CMARK=1 scripts/check.sh` (Playwright
  `1.66.1`, Deno, Node, Python, C, 5-binding `tools/cross_incremental.py`,
  `cargo deny`, and `scripts/package-crates.sh`).
- `zmark-core`, `zmark-ext`, and `zmark-incremental` remain
  `#![forbid(unsafe_code)]`, zero regexes, zero I/O, and zero global mutable
  state; `zmark-ffi`'s incremental handle uses zero `std::mem::transmute`.
- Existing `Editor`, `OwnedDocument`, and every pre-existing `zmark-abi-1.txt`
  declaration stay 100% unchanged; migrating `Editor` / `OwnedDocument` onto
  the persistent engine remains cleanly deferred.
- Every binding (`Rust`, `C`, `WebAssembly`, `Python`, `Swift`) propagates
  `EditError` (including `HtmlLengthOverflow`) cleanly without panicking or
  silently truncating, and produces byte-identical HTML, `HtmlSplice`s,
  `footer_patch`es, `LazyInvalidation`s, viewport renders, and `problems` across
  multi-edit sequences (`tools/cross_incremental.py`).
