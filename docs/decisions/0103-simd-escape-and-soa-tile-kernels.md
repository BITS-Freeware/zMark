# 0103 — Fused SIMD HTML escaping and five-backend SoA tile kernels

## Context

Profiling Stage-1 HTML rendering (`simd,native-gfm,stage1`) exposed two
microarchitectural walls inside and around `zmark-simd`:

1. **HTML escaping overhead:** On CommonMark's `spec.txt`, escaping
   accounted for ~32.5% of steady-state self-time (`_platform_memmove`,
   `escape_html_into`, `escape_html_dense_into`, and `html_special_masks`).
   Over 70% of clean text runs between HTML special bytes are `<= 8`
   bytes, yet pushing `&text[run..at]` through `String::push_str`
   executed per-special UTF-8 boundary checks, per-run capacity checks,
   and cross-dylib `memcpy` calls, while `html_special_masks` stack-copied
   short tails through `memcpy`. Because `zmark-core` enforces
   `#![forbid(unsafe_code)]`, direct buffer writes cannot live in the
   core crate.
2. **Vector kernel codegen and API drift:** Emitted assembly in
   `zmark-simd` contained per-iteration slice bounds checks in 64-byte
   inner loops, eight YMM constant reloads per 64 bytes in AVX2 GFM
   classification (15 live constants exceeding 16 YMM registers),
   split-cache-line `base+1`/`base+33` loads, cross-domain `fmov` +
   per-block branch in AArch64 NEON GFM classification, and stack-copied
   `memcpy` tails in `table_pipe_masks` and `html_special_masks`.
   Meanwhile, `classify_tile_64` wrote AoS `[Stage1Block]` structs
   separately from `classify_line_and_stop`'s SoA slices, forcing
   `TileCursor` to branch on mask layout on every line lookup, and
   `wasm32` `simd128` had no synchronized backend before `1.0` freezes
   `zmark-simd`'s public API.

## Decision

- **Safe-API `escape_html_into(&str, &mut String)` owned by `zmark-simd`:**
  - Add a default-enabled `alloc` Cargo feature to `zmark-simd`
    (`#[cfg(feature = "alloc")] extern crate alloc;`), preserving
    `#![no_std]` builds under `--no-default-features`.
  - Export `pub fn escape_html_into(src: &str, out: &mut String)` behind
    a 100% safe signature across all five backends: x86-64 (AVX2 / SSE2),
    AArch64 (NEON), `wasm32` (`simd128` + little-endian), and a pure-safe
    scalar/big-endian fallback. `zmark-core` remains `#![forbid(unsafe_code)]`.
  - **Buffer-growth and UTF-8 safety protocol:** Never call
    `Vec::reserve` while uncommitted bytes sit in `spare_capacity_mut()`.
    Before every mid-loop (`cap - out_len < 400`, where
    `400 = 64 * 6 + 16` covers `64 × "&quot;"` plus 8-byte overstore
    slack) or pre-tail growth, `grow_utf8_safe` walks back `0..=3`
    trailing bytes to the last complete UTF-8 scalar boundary, stashes
    those `0..=3` bytes on the stack, commits `set_len(safe_len)` (so
    `out` remains valid UTF-8 on OOM unwind), calls `reserve(need + 4)`
    with checked arithmetic, reads `capacity()` before `as_mut_ptr()`
    (preserving Stacked Borrows provenance), and restores the stashed
    bytes.
  - Inside 64-byte blocks, clean blocks store directly via vector stores;
    blocks with specials use a single branch-minimized `<= 8 B`
    unaligned `u64` copy (`run_len <= 8 && src_pos + consumed + 8 <= src_len`)
    plus branchless 4-entry little-endian entity store
    (`((ch.wrapping_sub(b'"')) >> 2) & 3`). Tails (`< 64 B`) use
    exact-width loads/stores with zero source overread, zero capacity
    overstore, and zero `memcpy` calls.
- **Synchronized five-backend SoA `zmark-simd` intrinsic overhaul (zero `asm!`):**
  - Replace AoS `[Stage1Block]` with Structure-of-Arrays output slices
    (`TileMasksMut`), an explicit `TileMaskMode` (`TwoMaskCm`,
    `FourMaskCm`, `FourMaskGfm`), and an owning `TileBuf` (under
    `feature = "alloc"`) whose `html()` and `gfm()` accessors return
    `None` in `TwoMaskCm` mode. Align `zmark-core::stage1::tile::TileBuf`
    to SoA so `TileCursor::next_line_end` reads `buf.line` with zero
    mode branching while preserving `TileMaskLevel` guards.
  - Keep 100% portable `core::arch` intrinsics (explicitly rejecting
    `core::arch::asm!` so 4-tier Miri verification stays intact).
  - Use bounds-free raw pointer arithmetic inside every 64-byte and
    16-byte hot loop, proven carry-safe lookahead
    (`fast_blocks = blocks.min(len.saturating_sub(vector_width) / 64)`
    with `vector_width = 16` on NEON/SSE2/SSSE3/`wasm32` and `32` on
    AVX2) eliminating NEON per-block `fmov`/branches and AVX2 split-line
    `+1`/`+33` loads, and zero-`memcpy` overlapping tails (64 B overlap
    for `len >= 64`, 32 B / 16 B vector overlap for `16 <= len < 64`,
    and borrow-free 8-byte SWAR for `< 16 B`).
  - Use a compile-time-verified unified 8-bit nibble LUT
    (`UNIFIED_LO` / `UNIFIED_HI`) extracting `line_end` from bit 7,
    `html_special` from bits 6 and 5 (`vpsllw $1 | vpsllw $2` on AVX2),
    and `inline_stop` from bits `0..=4`, reducing AVX2 GFM live
    constants from 15 to 10 so all constants stay resident in YMM
    registers with zero reloads inside the 64-byte loop.
  - Add `src/wasm32.rs` (`target_arch = "wasm32"`,
    `target_feature = "simd128"`, `target_endian = "little"`) and update
    `VECTORS` accordingly. Default WebAssembly builds compile without
    `simd128` (`VECTORS == false`), leaving default `./` and `./html`
    Wasm bundles unchanged (`0 B` delta).
- **Verification:**
  - Add exhaustive differential and buffer-growth tests (`tests/escape.rs`
    covering `67 × '"'` with exact `capacity == 400`, a targeted 22-length
    boundary sweep across `0..=129` with all-quote/all-clean/alternating/
    prefilled/exact-capacity matrices, 2-/3-/4-byte UTF-8 seams across
    forced mid-loop and pre-tail growth, and all 652 `spec.txt` example
    fences; `tests/agree.rs` covering every length `0..=257`, alignments
    `0..=31`, truncated slices, cross-vector bigrams, and every
    `TileMaskMode`).
  - Extend `fuzz/fuzz_targets/simd_scan.rs` to fuzz `escape_html_into`
    and all `classify_tile_64` modes against scalar references.
  - Gate core integration of `escape_html_into` behind independent safety
    review and four-tier Miri verification (x86-64 SSE2/SSSE3/AVX2 and
    AArch64 NEON).

## Consequences

- On AArch64 NEON (`spec.txt`'s 652 example fences, 43,865 B, 7,551
  specials), standalone `zmark_simd::escape_html_into` reaches
  `~2.7 GiB/s` (`3.6×` faster than 8-byte scalar SWAR and `3.4×` faster
  than the prior `html_special_masks` + `push_str` loop), with zero
  `memcpy` calls in the hot loops and tail drains on ARM64 and x86-64
  (only the cold `grow_utf8_safe` stash/restore reallocation helper may
  emit small `memcpy` calls on growth).
- Emitted x86-64 AVX2 `classify_tile_64` GFM hot loop drops from 8 YMM
  constant reloads, 4 bounds checks, and split-cache-line loads to 0
  YMM reloads, 0 bounds checks, and 2 aligned-stride `vmovdqu` loads per
  64 bytes; emitted ARM64 NEON hot loop has 0 `fmov`, 0 bounds checks,
  and 0 `memcpy` tail calls.
- All five `zmark-simd` backends share one SoA `TileMaskMode` /
  `TileMasksMut` / `escape_html_into` surface before `1.0` SemVer
  freeze, without altering `zmark-core`'s `#![forbid(unsafe_code)]`
  guarantee or default WebAssembly bundle budgets.
