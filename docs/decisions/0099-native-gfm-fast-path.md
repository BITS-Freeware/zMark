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
