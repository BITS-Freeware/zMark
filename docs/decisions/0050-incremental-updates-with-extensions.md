# 0050 — Incremental updates with extensions registered

## Context

Decision 0045's incremental update ran its fast path only for plain
CommonMark: any registered extension sent every update to a full
parse, because extension hooks may keep state between blocks and
`post_process` passes may rewrite the whole tree. Every editor
configuration registers extensions (the GFM bundle at least), so the
M12 editor work had no incremental path at all.

Turning the fast path on for extensions also exposed bugs the plain
path already had, and gaps in what extensions record:

- The window could end while a block in it was still open. Typing an
  opening code fence or `<!--` in the middle of a document reparsed
  the window alone, where the fence closed at the window's end, and
  copied the tail as it was. A full parse swallows the tail into the
  code block. This shipped in 0.2.0.
- The window started at a block's first non-space byte, not its line
  start. An indented line reparsed without its indentation (a code
  block became a list). This also shipped in 0.2.0.
- Table rows and cells carried placeholder spans at offset 0, so their
  spans did not move with the block and could not slice the source.
  A converted table's span overlapped the paragraph text kept in
  front of it.
- A description list did not enclose its term, which can sit before
  blank lines ahead of the marker.
- The inline phase visits leaf blocks from a stack, so problems came
  back in reverse block order, not the document order every binding
  documents.

## Decision

Each extension declares how an update may treat it, through a new
`Extension::incremental` hook returning `Incremental`:

- `FullParse` is the default and the only safe answer for unknown
  extensions: every update takes a full parse.
- `BlockLocal`: the parse hooks keep no state between top-level blocks
  and there is no `post_process` work.
- `BlockLocalPass`: as above, and `post_process` rewrites each block
  from that block alone; the update runs it over the window.
- `WholeTreePass`: as above, and `post_process` reads the whole tree,
  overwrites everything it writes and records no problems; the update
  runs it again over the assembled document. A whole-tree pass that
  records a problem anyway sends the update to the full parse.

A `BlockLocalPass` extension registered after a `WholeTreePass` one
takes the full parse, since in a full parse it would see the
whole-tree pass's output. The built-ins declare: tables,
strikethrough, task lists, the tag filter, front matter, description
lists, math, wiki links and highlight marks `BlockLocal`; autolinks
`BlockLocalPass` (the email pass); heading identifiers
`WholeTreePass`. Footnotes keep `FullParse`: their numbering and the
section they collect are document-wide. The loader's declarative and
sandboxed extensions keep the default too.

The update itself changes in five ways:

1. The window is parsed together with the first line of the block
   after its end. The window ends there only when that line starts a
   new top-level block and the window's last block is one nothing can
   join after a blank line (not a list, an indented code block or an
   extension block). An open fence absorbs the line, so the update
   tries the next boundary.
2. The window starts at its first block's line start, and walks back
   over blocks that may continue across a blank line (lists, indented
   code, extension blocks) instead of giving up. When an extension's
   block may take the paragraph before it, declared by the new
   `Extension::takes_preceding_paragraph` (description lists), that
   paragraph joins the window as well.
3. A front matter delimiter adds one rule: a window from the first
   byte, or a document that claimed no prologue but now starts with a
   delimiter, takes the full parse, because a prologue's closer is
   searched for across the whole document. `parse_fragment` no
   longer claims a prologue.
4. With no link reference definitions anywhere, the window may hold
   `[`: no reference can resolve, before or after the edit. Wiki
   links and task lists no longer force the full parse.
5. Problems come in document order. The inline phase now visits
   leaves in document order, and a small stable merge sort
   (`parser::sort_problems`) orders what post-processing passes and
   the assembly append.

The core gains what the extensions need to record real spans:
`BlockStartCtx::line_offset` and `BlockStartCtx::paragraph_span`. A
close hook may also widen its block's span, which the core now joins
with the block's lines instead of overwriting.

## Consequences

- A GFM document updates incrementally. Measured on 16-step edit
  chains (`benches/update.rs`, `docs/benchmarks.md`), an update costs
  2.7x less than a full parse at 10 KiB and 4.1x less at 1 MiB. What
  remains is linear in the document: the line diff, and copying the
  unchanged blocks into the new arena.
- `tests/extensions.rs` sweeps 21,086 single edits and 24-step chains
  across 13 option sets. About two-thirds of them take the fast path.
  The property battery adds random edit chains over block syntax,
  with and without the editor's extensions. Every bug above has a
  named regression test in `tests/regressions.rs`.
- An extension author who declares a block-local class takes on its
  promise. A wrong declaration makes updates disagree with a full
  parse, and the corpus only covers the built-ins.
- Table cell spans cover the trimmed cell content. Inline spans after
  a `\|` escape in a cell are one byte early per escape, because the
  cell text is unescaped before the inline phase runs.
- The wasm module grows to 185,017 bytes gzipped, within decision
  0029's amended budget.
- Footnotes still take the full parse, and so does every
  configuration that registers them (the `all` bundle included).

Amended by decision 0055: inline spans after a `\|` escape in a table
cell are exact, through `BlockStartCtx::set_text_offsets`.

Amended by decision 0056: footnotes declare the new
`Incremental::DocumentPass` and update incrementally, so the `all`
bundle does too.

Amended by decision 0059: declarative extensions derive their class
from their patterns, and sandboxed components and host extensions
declare one.
