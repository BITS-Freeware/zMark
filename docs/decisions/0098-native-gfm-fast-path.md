# 0098 — Native zero-allocation GFM one-call HTML fast path

## Context

After moving GitHub Flavored Markdown onto the one-call HTML path
(decision 0089) and making inline cells own nothing (decision 0091),
four structural costs remained between GFM and plain CommonMark on
`Session::to_html` and `to_html`:

1. **Tables** run through `dyn Extension` block hooks, allocating a
   `Box<ExtNode>` per table, row and cell, a `Vec` of attributes and an
   owned alignment `String` per aligned cell, and a per-row `Vec<Cell>`
   in `TableState`.
2. **Autolink triggers (`w` and `:`)** enter `Dispatch::stop_set`, so
   every single `w` and `:` in prose terminates the fast stop scan only
   to fail its follow-byte check, while every leaf holding `@` or `&`
   falls back to materializing tree nodes for the post-process email
   pass.
3. **Strikethrough (`~`)** declares its own extension node kind, so
   every leaf holding `~` falls back to materializing tree nodes and
   allocating `Box<ExtNode>` per `<del>` span.
4. **Task lists and tagfilter** route claimed list items through
   attribute side tables and `Step::Prerender` and dispatch every raw
   HTML `<` through `dyn Extension::html_filter`.

At the same time, the WebAssembly modules sit near their checked-in
size budgets, and third-party or mixed extension registries must keep
their exact `dyn Extension` semantics without any spoofable trait
hook.

## Decision

- Add an opt-in, default-off Cargo feature `native-gfm` on `zmark-core`
  and `zmark-ext`, gated everywhere behind
  `#[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]`.
  Default builds and WebAssembly targets compile none of it.
- Keep trust identity strictly core-owned and unforgeable: under
  `native-gfm` on non-WebAssembly targets, `zmark-ext`'s canonical GFM
  constructors (`tables()`, `strikethrough()`, `autolink()`,
  `tasklist()`, `tagfilter()`, `Tables::extension()`, and
  `by_name("gfm")`) return five core-owned singleton
  `Arc<dyn Extension>` values. Ordinary `Options::extension(...)`
  implementations from outside `zmark-core` can never forge this
  identity.
- Activate the native one-call fast path in `Session::to_html` and
  `to_html` only when all of the following hold:
  - `native-gfm` is compiled in (non-WebAssembly);
  - the registered extensions match the exact five-element canonical
    sequence `[tables, strikethrough, autolink, tasklist, tagfilter]`
    by `Arc::ptr_eq`, with `extensions.len() == 5`;
  - no extension option values were mutated;
  - `options.code_highlighter().is_none()` (rechecked on every call,
    since `Options::highlighter()` does not rebuild `Prepared`);
  - `!options.uses_reference_code_span_memo()`;
  - all configured input-size, nesting, and raw-HTML policies apply
    identically.
- On that path:
  - **Tables** store rows, cells, and 2-bit packed column alignments
    flat inside a reusable `TableStore` in `Session` (zero warm heap
    allocations), scanning pipes with a borrow-free SWAR `escaped_pipe =
    ((bs << 8) | prev_bs) & pipe` carry rule (matching GFM's exact `\|`
    behavior, where `\\|` escapes `|`) and enforcing decision 0070's
    strict `padded > padding_limit(bytes)` bound before accepting each
    body row.
  - **Strikethrough** streams natively via `Kind::Strike` and
    `InlineSink::strike_open` / `strike_close`, using a 2-slot stack
    opener-bottom table and preserving exact delimiter flanking and
    run-length rules.
  - **Autolinks** keep `w`, `:`, and `@` out of the stop set: a
    borrow-free SWAR bigram prefilter (`ww` / `:/`) runs over text runs
    outside brackets, scheme URLs borrow directly from the source
    without temporary `Vec` or `String` allocations, and email
    autolinks stream over merged adjacent decoded text runs (including
    decoded entities such as `&#64;` and unwrapped escapes) after
    delimiter and link resolution while skipping links and preserving
    image alt text.
  - **Task lists** store 2-bit item state in `TableStore` on fresh
    items and stream checkboxes without `Step::Prerender`.
  - **Tagfilter** uses direct first-byte dispatch on `<` only under
    `RawHtml::Allow`, leaving `Escape` and `Omit` untouched.
  - All leaf blocks (paragraphs, headings, and table cells) render
    strictly in document order against one shared reference budget.

## Consequences

- `zmark-core` keeps `#![forbid(unsafe_code)]`, zero public API breaks,
  and zero WebAssembly size growth.
- Mixed registries, reordered or partial GFM subsets, duplicates,
  `by_name("all")`, custom/host/declarative extensions, highlighted
  renders, and the tree path (`parse_with` + `render_with`) stay on
  the standard `dyn Extension` path unchanged.
- Parity tests assert both that the native GFM path actually ran for
  canonical GFM and that its output is byte-for-byte identical to
  `parse_with` + `render_with` across all CommonMark and GFM spec
  examples, the `cmark-gfm` differential corpus, and synthetic table,
  prose, and marked-leaf workloads.
