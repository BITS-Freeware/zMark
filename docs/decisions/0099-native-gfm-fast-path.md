# 0099 — Native GFM one-call HTML fast path

## Context

After moving GitHub Flavored Markdown onto the one-call HTML path
(decisions 0089, 0092, and 0097) and making inline cells own nothing
(decision 0091), four structural costs remained between GFM and plain
CommonMark on `Session::to_html` and `to_html`:

1. **Tables** run through `dyn Extension` block hooks, allocating and
   reusing `Box<ExtNode>` entries per table, row, and cell, attributes
   and alignment strings per aligned cell, and a cell buffer in
   `TableState`.
2. **Autolink triggers (`w` and `:`)** enter `Dispatch::stop_set`, so
   every single `w` and `:` in prose terminates the fast stop scan only
   to fail its follow-byte check, while leaves whose marks are written
   as character references still fall back to tree nodes.
3. **Strikethrough (`~`)** dispatches through extension hooks per
   `<del>` span rather than streaming natively from the inline sink.
4. **Task lists and tagfilter** route claimed list items through
   attribute side tables and `Step::Prerender` and dispatch every raw
   HTML `<` through `dyn Extension::html_filter`.

At the same time, the WebAssembly modules sit near their checked-in
size budgets, `zmark-core` must keep zero global mutable state and
`#![forbid(unsafe_code)]`, and third-party or mixed extension
registries must keep their exact `dyn Extension` semantics without any
forgeable or delegable trait hook.

## Decision

- Add an opt-in Cargo feature `native-gfm` on `zmark-core` and
  `zmark-ext` (off by default in both crates, though enabled by default
  when `zmark-parallel` is resolved in the workspace), gated everywhere
  behind `#[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]`.
  Default builds of `zmark-core`/`zmark-ext` and WebAssembly targets
  compile none of it.
- Keep trust identity strictly core-owned, stateless, and
  non-delegable: under `native-gfm` on non-WebAssembly targets,
  `zmark-ext`'s canonical GFM constructors (`tables()`,
  `strikethrough()`, `autolink()`, `tasklist()`, `tagfilter()`,
  `Tables::extension()`, and `by_name("gfm")`) return five private
  non-ZST `Arc<dyn Extension>` values defined in `zmark-core`
  (`CanonicalTables(u8)` through `CanonicalTagfilter(u8)`). Each
  implements a `#[doc(hidden)]` `Extension::native_gfm_token(&self)`
  returning an opaque, non-`Copy`, non-`Clone` `NativeGfmToken<'_>`
  holding a private kind discriminant, the live receiver data pointer
  (`std::ptr::from_ref`) of `self`, and a lifetime marker tied to
  `&self`. `is_canonical_gfm` verifies both the kind discriminant and
  `std::ptr::eq` against the registered trait object's own pointer. No
  `OnceLock` singletons, global state, or `unsafe` exist; an external
  wrapper that forwards `native_gfm_token()` to a built-in cannot match
  its own allocation pointer, and safe code cannot retain a token past
  the canonical extension's lifetime.
- Check all 32-bit `TableStore` offset and index conversions before
  narrowing; if expanded storage (such as NUL replacement) overflows
  `u32::MAX`, `Session::to_html` falls back transparently to the
  ordinary non-native rendering path (fused scan or tree) without
  panicking.
- Keep mixed-registry scan and M32 parity: `CanonicalTables` uses
  `Arena::alloc_extension` (decision 0097), and `CanonicalAutolink`
  implements `link_from_scan() -> true` and `text_links` (decision 0092)
  so registering it alongside other extensions stays on the scan-linking
  path.
- Activate the native one-call fast path in `Session::to_html` and
  `to_html` only when all of the following hold:
  - `native-gfm` is compiled in (non-WebAssembly);
  - the registered extensions match the exact five-element canonical
    non-delegable token sequence `[tables, strikethrough, autolink,
    tasklist, tagfilter]` with `extensions.len() == 5`;
  - no extension option values were mutated;
  - `options.code_highlighter().is_none()` (rechecked on every call,
    since `Options::highlighter()` does not rebuild `Prepared`);
  - `!options.uses_reference_code_span_memo()`;
  - all configured input-size, nesting, and raw-HTML policies apply
    identically.
- On that path:
  - **Tables** store rows, cells, and 2-bit packed column alignments
    flat inside a reusable `TableStore` in `Session` (zero warm heap
    allocations for table storage), scanning pipes with a borrow-free
    SWAR `escaped_pipe = ((bs << 8) | prev_bs) & pipe` carry rule
    (matching GFM's exact `\|` behavior, where `\\|` escapes `|`) and
    enforcing decision 0070's strict `padded > padding_limit(bytes)`
    bound before accepting each body row.
  - **Strikethrough** streams natively via `Kind::Strike` and
    `InlineSink::strike_open` / `strike_close`, using a 2-slot stack
    opener-bottom table and preserving exact delimiter flanking and
    run-length rules.
  - **Autolinks** keep `w`, `:`, and `@` out of the stop set: a
    borrow-free SWAR bigram prefilter (`ww` / `:/`) runs over text runs
    outside brackets, scheme URLs (`http://`, `https://`, `ftp://`)
    borrow directly from the source without temporary `Vec` or `String`
    allocations (`www.` autolinks still allocate to prepend `http://`),
    and email autolinks stream over merged adjacent decoded text runs
    (including decoded entities such as `&#64;` and unwrapped escapes)
    after delimiter and link resolution while skipping links and
    preserving image alt text.
  - **Task lists** store 2-bit item state in `TableStore` on fresh
    items and stream checkboxes without `Step::Prerender`.
  - **Tagfilter** uses direct first-byte dispatch on `<` only under
    `RawHtml::Allow`, leaving `Escape` and `Omit` untouched.
  - All leaf blocks (paragraphs, headings, and table cells) render
    strictly in document order against one shared reference budget.

## Consequences

- `zmark-core` keeps `#![forbid(unsafe_code)]`, zero global mutable
  state, zero public API breaks, and zero code compiled on WebAssembly.
- Mixed registries, reordered or partial GFM subsets, duplicates,
  `by_name("all")`, custom/host/declarative extensions (including a
  wrapper forwarding `native_gfm_token()`), highlighted renders, and
  the tree path (`parse_with` + `render_with`) stay on the standard
  `dyn Extension` path unchanged.
- Parity tests (`crates/zmark-ext/tests/one_call_gfm.rs`,
  `crates/zmark-ext/tests/cmark_gfm.rs`) assert promotion for canonical
  GFM, rejection of delegated-token wrappers (`SpoofDelegateTables`),
  and byte-for-byte HTML equivalence against `parse_with` +
  `render_with` across all CommonMark and GFM spec examples and the
  `cmark-gfm` differential corpus.

## Amendment — Runtime `GfmMask(u8)` 31-Subset Promotion, `TileMaskLevel`, Non-`stage1` `ALL` Guard, and Serial `CodeHighlighter` Eligibility

### Context

The initial implementation required all five GFM extensions in fixed
registration order and excluded every `CodeHighlighter`. Real callers
frequently register partial GFM subsets (for example, `tables` alone or
GFM without `autolink`), register the five extensions in arbitrary
order, or attach a `CodeHighlighter` on single-core `Session::to_html` /
`to_html`.

### Decision

- Replace `Prepared::native_gfm: bool` with a 1-byte runtime
  `GfmMask(u8)` (`NONE = 0`, `TABLES = 1<<0`, `STRIKETHROUGH = 1<<1`,
  `AUTOLINK = 1<<2`, `TASKLIST = 1<<3`, `TAGFILTER = 1<<4`,
  `ALL = 0b1_1111`) computed in `Prepared::new` as `Option<GfmMask>`:
  empty extensions yield `Some(GfmMask::NONE)`; `1..=5` distinct
  canonical GFM extensions in any order with receiver-pointer-verified
  `NativeGfmToken` (`std::ptr::eq`), zero duplicates, and
  `options.has_no_extension_options()` yield `Some(GfmMask(mask))`;
  everything else yields `None`. Zero global state, zero `OnceLock`,
  zero `unsafe`, and zero monomorphization across the 32 masks.
- Define an explicit `TileMaskLevel { Cm2Mask, Gfm4Mask }` validity
  contract on Stage-1's `TileCursor` (`Gfm4Mask` iff
  `mask.intersects(STRIKETHROUGH | AUTOLINK)`). Under `Cm2Mask` (such
  as `TABLES` alone or `TABLES | TASKLIST | TAGFILTER`), table-cell and
  leaf classification read only `buf.line` / `buf.stop` (never
  `buf.blocks`) and route complex cells/leaves straight to plain
  `render_inlines`; `gfm_range_flags` and `gfm_only_intraword_underscore`
  assert `self.level == TileMaskLevel::Gfm4Mask`.
- Thread `GfmMask` bits independently through `stage1/blocks.rs`,
  `stage1/emit.rs`, `inline/mod.rs`, `stage1/parallel_seam.rs`
  (`Stage1Mode::Plain | Stage1Mode::Gfm(GfmMask)`), and `zmark-parallel`
  (Tier 1, Tier 2, Batch).
- Gate the non-`stage1` `session.rs` path (`parse_native_gfm_blocks_reusing`
  + `render_native_gfm`) strictly on
  `options.prepared().gfm_mask == Some(GfmMask::ALL)` so partial GFM
  subsets never enter a renderer that assumes all five extensions are
  active.
- Enable `CodeHighlighter` on single-core `Session::to_html` / `to_html`
  for `stage1` (all `GfmMask` subsets) and `native-gfm` (`GfmMask::ALL`):
  32-bit overflow checks complete before rendering begins, so the
  highlighter streams strictly once in document order with identical
  `max_highlight_bytes` enforcement and error latching. Keep all
  `CodeHighlighter`s strictly rejected from parallel worker threads in
  `zmark-parallel` (falling back to single-core `stage1` + `GfmMask`).

### Consequences

- All 31 non-empty canonical GFM subsets (and all 325 ordered
  registrations) promote on `stage1` and `zmark-parallel` without
  code-size or WebAssembly growth (`0 B` Wasm delta).
- Exhaustive parity suites (`crates/zmark-ext/tests/gfm_mask_parity.rs`,
  `crates/zmark-ext/tests/highlighter_parity.rs`,
  `crates/zmark-ffi/tests/highlighter_parity.rs`, and
  `crates/zmark-parallel/tests/parity.rs`) pin all 32 masks, all 325
  permutations, duplicate/mutated/spoofed rejection, and stateful failing
  `CodeHighlighter` single-invocation and error-latching parity.

## Amendment — Default-on in safe native crates and bindings (decision 0105)

Because `native-gfm` is 100% `#![forbid(unsafe_code)]`, `native-gfm` is
enabled in `default` features of `zmark-core`, `zmark-ext`, `zmark-ffi`
(and its `c-abi` feature), `zmark-cli`, and `zmark-python`, while the
workspace dependency entries for `zmark-core` and `zmark-ext` set
`default-features = false` (matching `zmark-json`/`zmark-mdast` for
MSRV 1.85.0 workspace inheritance) so the lean page-load
`@bits-freeware/zmark/html` Wasm module remains untouched under decision
0075's budget. `zmark-core/simd` (containing `unsafe` vector intrinsics)
and `zmark-core/stage1` (whose 4-mask GFM scalar fallback without `simd`
is slower than fused scan) remain opt-in.

## Amendment — The default, checked before 1.0.0 (2026-12-26)

Decision 0105 turned `native-gfm` on by default. Before 1.0.0 kept it
on, two checks had to come out clean, or the feature would have stayed
opt-in as the 1.0.0 plan of December 24 had it.

- **No document slower.** Measured in instructions on the battery's
  120 package READMEs, the native path was level with the `zmark-ext`
  extensions on average but up to 20% slower on some, and a build with
  the feature was 4% slower on plain CommonMark. The causes were a
  native GFM leaf read up to three times before parsing (a
  classification pass, a search for autolink bigrams, and a search for
  `@` or `&`), a tag filter that wrote kept raw HTML piece by piece,
  and a CommonMark leaf scanned past its first stop byte. Now the
  classification ends at the first stop byte, and the inline parser's
  text scan stops at the autolink bigrams (`ww`, `:/`) and marks each
  `@` it passes, as the extension path's dispatch does, so the email
  walk reads only the leaves that hold one. A GFM render takes 6% fewer
  instructions than through the extensions, none more than 2% more;
  plain CommonMark takes as many as without the feature; table-heavy
  pages take a third to a half as many.
- **The same HTML.** With the feature and without it, the HTML is the
  same on the 15,649 documents of the battery and the fuzz corpora,
  under CommonMark, GFM, and every extension, with debug assertions on,
  among them one that no unmarked leaf's text outside a link holds an
  `@`; and on 107 million generated short documents over six
  alphabets, where each build's one-call and tree HTML also agree.
