# 0089 — One-call HTML with extensions

## Context

Decision 0088 renders one-call HTML straight from the inline scan, but
only with no extension registered, because nothing then reads a leaf
block's inline nodes. GFM kept the tree path for two reasons: the
autolink extension finds email addresses in a pass over the finished
tree, and strikethrough makes inline nodes of its own kind, which the
renderer streams through hooks that take the node's place in the
arena. On the battery's 120 timed READMEs that left GFM at 196 MiB/s
through a session where CommonMark converted 278 (pulldown-cmark 269
with its GFM options).

Neither reason holds for most leaves. The email pass reads only the
leaves whose text holds an `@` (decision 0086), and strikethrough's
nodes come only from leaves with a `~`. A leaf with neither needs
nothing of the tree that the scan cannot give. What the engine could
not know is whether an extension needs it: an inline hook may keep
state from one leaf to the next, a bracket hook may claim any `[`…`]`,
a pass may read any leaf, and a render hook may read a leaf's nodes
through the arena.

## Decision

- **An extension declares that it needs no leaf's inline nodes.**
  `Extension::inline_from_scan`, default false, answers true when the
  extension's inline trigger acts on the leaf it is called for alone
  and keeps no state another hook reads, its bracket hook claims
  nothing, its pass reads and changes only leaves whose text holds one
  of its text marks, and no render hook of it reads the nodes under a
  leaf. The five GFM extensions answer true.
- **The parse puts into the tree only the leaves that need it.** When
  every registered extension answers true and none renders a
  paragraph, a heading or an inline core kind through `render_kind`,
  the leaf blocks whose text holds a text mark (autolink's `@`) or a
  trigger byte of an extension that declares kinds of its own
  (strikethrough's `~`), and those an extension claimed, parse into
  the tree, where the passes see them. The others keep their text,
  noted one bit per node, and the renderer scans each as it reaches
  it, with the extensions' trigger hooks running in the scan as in a
  parse: paragraphs, headings, and table cells, whose kind streams.
  The search for those bytes runs a word at a time, sixteen bytes at a
  time with the `simd` feature.
- **The reference budget.** The leaves in the tree take from the
  document's reference expansion budget before the scanned leaves
  ahead of them render. Every reference costs the same in either
  order, so unless one was passed over at the limit the HTML is a
  parse's; when one was, the conversion is done again through the
  tree, where the order is the document's.
- **The same HTML as the tree path, byte for byte,** held by the
  checks below; any other registered extension, or a hook on a leaf or
  inline core kind, keeps every leaf in the tree as before.
- **Checks.** `crates/zmark-ext/tests/one_call_gfm.rs` compares the
  paths with the GFM extensions on every CommonMark and GFM
  specification example under each raw HTML policy; on leaves with
  and without marks and triggers side by side in lists, quotes,
  headings, table cells and task items; on a reference budget spent
  out of order; with an extension that makes nodes of its own, with
  it answering true and false, and with a link render hook; through
  one session moving between option sets; and on generated Markdown
  (a property test). The `to_html` fuzz target compares the GFM paths
  too, through the same session.

## Consequences

- Instructions per conversion with GFM on the battery's harness: the
  256 KiB document 15.76M through a session before and 13.89M after
  (the tree path 15.57M, `to_html` 13.64M, pulldown-cmark 11.73M);
  with the `simd` feature 14.70M to 12.65M (pulldown-cmark with its
  own, 10.49M). Mispredicted branches 167K to 149K. The 98-byte
  comment through a session 14.6K to 11.1K (pulldown-cmark 10.3K).
- The 120 timed READMEs with GFM, medians of three interleaved rounds
  on one machine whose timings vary by about a tenth: a session 196 to
  240 MiB/s, `to_html` 236, the tree path 195; pulldown-cmark 269.
  With the `simd` features 208 to 252, pulldown-cmark 283.
- Searching each leaf's text for the bytes that send it to the tree
  costs about half a million instructions on the 256 KiB document
  without the `simd` feature; the leaves with an `@` or a `~` (about
  an eighth of that document's prose) still build their trees.
- The other built-in extensions answer false for now, as do host,
  declarative and component extensions, which keep the tree path; an
  extension opts in by the declaration once its hooks meet it.
- The WebAssembly modules grow by 1.6 KiB gzipped (full, 434,030
  bytes; 1,044,480 raw, 4 KiB under that budget) and 1.0 KiB (HTML,
  194,542 bytes, 2 KiB under its budget).
- Decision 0088's exception to "renderers walk the tree" covers
  one-call HTML whenever the extensions allow it, not only with none.
