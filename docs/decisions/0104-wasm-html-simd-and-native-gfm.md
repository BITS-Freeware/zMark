# 0104 — Baseline-compatible native GFM in full Wasm and opt-in `html-simd` module

## Context

Decisions 0099 and 0100 added opt-in `native-gfm` and `stage1` fast paths
for native targets while keeping both WebAssembly modules (`pkg/` and
`pkg/html/`) on the generic arena/extension pipeline so neither browser
size budget (decisions 0029 and 0075) was disturbed. Decision 0102
subsequently reclaimed ~50 KiB gzipped in `pkg/zmark_bg.wasm` and ~7 KiB
gzipped in `pkg/html/zmark_bg.wasm`, and decision 0103 synchronized
`zmark-simd` across all five backends including little-endian `wasm32`
with `simd128`.

Browser and `WKWebView` workloads split across two compatibility regimes:

1. **Universal WebAssembly baseline (zero `simd128` opcodes):** Pages and
   older `WKWebView` hosts (including Safari/WKWebView `< 16.4`) require
   SIMD-free modules. `@bits-freeware/zmark/html` must remain under
   decision 0075's `458,752 B` raw / `196,608 B` gzipped cap with zero
   cap bump, while `@bits-freeware/zmark` (the full module) has enough
   headroom under decision 0029's `1,114,112 B` raw / `442,368 B` gzipped
   cap to enable the baseline-compatible `native-gfm` one-call fast path
   without regressing CommonMark throughput or Safari `< 16.4` support.
2. **Modern WebAssembly SIMD (`simd128`, Chrome 91+, Firefox 89+,
   Safari/WKWebView 16.4+, Node 16+, Deno):** Combining `zmark-simd`'s
   `wasm32` `simd128` kernels with `stage1`'s arena-free block tape and
   `native-gfm` delivers large throughput gains across both CommonMark
   and GFM, but `simd128` instructions cannot ship inside the default `./`
   or `./html` modules without breaking pre-16.4 Safari/WKWebView.

## Decision

- **Unlock `native-gfm`, `stage1`, and `simd` on `wasm32` behind opt-in
  features** (removing the `not(target_family = "wasm")` exclusions on
  those features in `zmark-core` and `zmark-ext` while keeping
  `zmark-core` `#![forbid(unsafe_code)]`, zero regexes, zero I/O, zero
  threads, and zero global mutable state; all `wasm32` `simd128` `unsafe`
  remains confined to `crates/zmark-simd/src/wasm32.rs`).
- **32-bit `wasm32` checked-arithmetic hardening:** Audit and harden
  32-bit `usize` arithmetic across `native_gfm.rs`, `stage1/` (including
  `initial_emit_reserve`, `LineCursor` tab column advances, table
  padding/byte counters, and `u32::try_from` bounds checks), and
  `zmark-simd/src/wasm32.rs`. Preserve the strict
  `gfm_mask == Some(GfmMask::ALL)` guard on non-`stage1`
  `render_native_gfm` in `Session::to_html_fallback`.
- **Enable `native-gfm` in `@bits-freeware/zmark` (`full`) only:** Wire
  `zmark-ffi/native-gfm` into `zmark-wasm`'s `full`
  feature while keeping `./html` lean and SIMD-free under decision
  0075's unchanged `458,752 / 196,608 B` cap. Keep `full`'s pure
  CommonMark path lean by outlining `native-gfm` parser/renderer arms
  and keeping the scalar `try_render_simple_leaf` pre-scan off non-SIMD
  WebAssembly.
- **Ship opt-in `@bits-freeware/zmark/html-simd`:**
  - Add `zmark-core/no-fused` (active only under
    `all(feature = "no-fused", feature = "stage1", target_family = "wasm")`
    so native builds, `--all-features` tests, and coverage are untouched)
    to omit redundant fused-scan and arena `native-gfm` arms from
    `basic_html::Renderer` and `parser::Parser` when `stage1` handles all
    32 CommonMark/GFM subsets.
  - Add `zmark-ffi/html-simd` and `zmark-wasm/html-simd` wiring
    `simd`, `stage1`, `native-gfm`, and `no-fused`.
  - Update `scripts/build-wasm.sh` to build three modules:
    1. `pkg/` (`full`, zero `simd128` opcodes, `wasm-opt -Oz --enable-bulk-memory --strip-debug`)
    2. `pkg/html/` (empty features, zero `simd128` opcodes, `wasm-opt -Oz --enable-bulk-memory --strip-debug`)
    3. `pkg/html-simd/` (`html-simd`, `RUSTFLAGS="... -C target-feature=+simd128"`, `wasm-opt -Oz --enable-bulk-memory --enable-simd --strip-debug`)
  - Export `./html-simd` (`./html-simd/zmark.js`, `./html-simd/zmark.d.ts`,
    `./html-simd/zmark_bg.wasm`, `./html-simd/zmark_bg.wasm.d.ts`) from
    `crates/zmark-wasm/npm/package.json` with an identical JavaScript and
    TypeScript API to `./html`.
  - Set `@bits-freeware/zmark/html-simd`'s enforced CI size budget to
    **`655,360 B` (`640 KiB`) raw / `258,048 B` (`252 KiB`) named-file
    gzipped** (`binaryen >= 133`, `gzip -9 -c`), while holding decision
    0029 (`1,114,112 / 442,368 B`) and decision 0075 (`458,752 /
    196,608 B`) unchanged (`0 B` cap bump).
- **Soundness and cross-runtime verification:** Enforce zero `simd128`
  opcodes on `./` and `./html` (and positive `simd128` presence on
  `./html-simd`), test all `zmark_simd` `wasm32+simd128` kernels in
  standalone `tools/wasm-simd-cliff/run.mjs` (both release and debug
  profiles, keeping shipped Wasm free of test-only exports) across
  4,128 read-side length×alignment combinations (`len = 0..=257` ×
  `align = 0..16`, comprising 258 exact-cliff `gap == 0` placements —
  one zero-padding alignment per length — and 3,870 placements with
  1–15 bytes of poison padding, plus 128-byte pre-poison guards), a
  separate write-side destination-capacity cliff matrix (`CliffAlloc`
  issuing destination `String` buffers at `mem_end - cap` for
  0-byte-slack tail/multi-block writes and cliff-to-heap
  `grow_utf8_safe` reallocations across empty and 1/2/3/4-byte UTF-8
  prefixes), and isolated Wasm-level 1-byte out-of-bounds read/write
  trap probes against the live cliff memory, alongside the shipped
  near-boundary `html-simd` `renderHtmlWith` parity suite (`minGap <=
  64 B`, measured `49 B`, in
  `crates/zmark-wasm/node-tests/wasm-simd-cliff.mjs` — a parity test
  against scalar `pkg/html`, not a 0-byte page-cliff overread trap test
  because `dlmalloc` metadata sits at the top of the heap and 16-byte
  vector overreads of 1–15 B cannot trap at a 49 B gap), replay
  differential fuzz seeds and all 32 GFM extension subsets across all
  three bundles, and wire `./html-simd` alongside `./` and `./html` in
  Node, npm pack smoke, Deno, Playwright (Chromium/Firefox/WebKit page
  and module Web Worker), macOS and iOS Simulator `WKWebView`
  (`WebKitTests.swift`), and `tools/cross_binding.py`.

## Consequences

| Module (`@bits-freeware/zmark`) | Enforced Cap (raw / gz) | Measured (`binaryen 133`, named-file `gzip -9 -c`) | `simd128` Opcodes |
| --- | ---: | ---: | ---: |
| `.` (`pkg/zmark_bg.wasm`) | `1,114,112` / `442,368` | `955,531` / `412,669` (`+29,699 B` gz headroom) | `0` |
| `./html` (`pkg/html/zmark_bg.wasm`) | `458,752` / `196,608` | `449,156` / `195,681` (`+927 B` gz headroom) | `0` |
| `./html-simd` (`pkg/html-simd/zmark_bg.wasm`) | `655,360` / `258,048` | `616,380` / `256,249` (`+1,799 B` gz headroom) | enabled |

- Default `@bits-freeware/zmark` and `@bits-freeware/zmark/html` remain
  100% SIMD-free (`0` `simd128` opcodes) and inside their unchanged ADR
  0029 and ADR 0075 budgets, preserving full compatibility with
  Safari/WKWebView `< 16.4` and retaining >29 KiB gzipped headroom in
  `full` for future incremental-update work.
- `@bits-freeware/zmark/html-simd` provides a drop-in import swap from
  `@bits-freeware/zmark/html` with byte-identical glue/types and HTML
  output, staying inside its `640 KiB` raw / `252 KiB` gzipped budget
  while delivering `1.87x` all-10 / `2.09x` 7-GFM on arm64 macOS V8
  (`4.31x–4.93x` on tables, `1.72x` `spec_cm`, `1.61x` `spec_gfm`),
  `1.76x` all-10 / `1.96x` 7-GFM on x86-64 Linux V8 (`4.21x–4.42x` on
  tables, `1.42x` `spec_cm`, `1.50x` `spec_gfm`), `1.98x` all-10 /
  `2.24x` 7-GFM in macOS `WKWebView` (JSC/B3; `5.79x–6.83x` on tables,
  `1.37x` `spec_cm`, `1.31x` `spec_gfm`), and `2.01x` all-10 / `2.29x`
  7-GFM in iOS Simulator `WKWebView` (JSC/B3; `6.32x–7.26x` on tables,
  `1.35x` `spec_cm`, `1.31x` `spec_gfm`).
- Dense unconditional `u8x16_bitmask` extraction was retained in
  `crates/zmark-simd/src/wasm32.rs` after interleaved `n = 16` A/B
  testing on both arm64 and x86-64 V8 showed sparse `v128_any_true`
  short-circuiting was within noise (`0.998x–1.007x`) at `+164 B`
  gzipped.
- `zmark-core` remains `#![forbid(unsafe_code)]`, and native default and
  `--all-features` builds keep identical behavior and test coverage.

## Amendments

- **`no-fused` is `_no-fused` (decision 0106).** An internal feature's
  name starts with `_`, so 1.0.0 does not freeze it.
