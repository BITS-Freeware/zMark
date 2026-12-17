# 0076 — Streamed extension rendering

## Context

An extension node renders through `Extension::render`, which receives
each child's HTML in a `String` of its own (`RenderedChild::html`). The
renderer gets there by rendering every child into a fresh buffer and
collecting the buffers before the hook runs. That lets a hook arrange
its children, and it costs a buffer per child and a copy of every byte
per level of extension nodes.

Tables have three levels: a table's rows, a row's cells, and a cell's
inline content. Every cell grew a buffer of its own, every row copied
its cells into another, and the table copied its rows into the output.
After decision 0073, the rendering of `wasabi.md` (28 KiB of tables)
was 2.1M of its 7.1M instructions per call, against 1.5M for
pulldown-cmark's whole parse and render, much of it in allocating and
growing those buffers. The worst-case pattern with a wide header over
many one-cell rows, bounded by decision 0070, spent about 3,100
instructions on each padded cell.

The tables hook never needs its children's HTML: what it writes around
a row or a cell depends only on the row's or cell's place (header or
body, first or not) and its alignment.

## Decision

- **Extensions can stream their kinds.** `Extension::stream_kinds`
  lists the kinds that render in two halves: `render_open` writes the
  node's opening, the children render straight into the output, and
  `render_close` writes the closing. A streamed kind never reaches
  `render`. The renderer reads the lists once per render; a kind
  streams when any extension lists it, through every listing
  extension's hooks in registration order. All three methods have
  defaults, so existing extensions, host extensions in the bindings
  included, render as before.
- **Children render as they would in a buffer of their own.** Inline
  content for an `inline_text` kind, blocks otherwise, and a child's
  leading conditional line break writes nothing, as it would at the
  start of an empty buffer. The renderer records where each streamed
  child starts (the output's length and how many outputs are set
  aside), and the conditional line break checks that place as well as
  the empty output. The wrapper rule for a block-level extension node
  that renders nothing still applies.
- **Hooks see their surroundings through the arena.** A `StreamNode`
  carries the node, its id, the arena, and its position among its
  siblings when the renderer knows it, which it does for every child of
  a streamed node. `previous` and `last_child` cover the common cases
  in constant time there.
- **The built-in tables stream.** A row's opening says `thead` for the
  header and opens `tbody` before the first body row; the table's
  closing closes `tbody` when its last row is a body row. A test keeps
  the collected rendering as a separate extension and compares the two
  byte for byte on the specification examples, tables in every
  container, inline content of every kind in cells, NUL bytes, and the
  repository's documents.
- **Every built-in that only wraps its children streams.**
  Strikethrough, highlight, math, wiki links, and description lists,
  items, and terms. A description's definition reads its children's
  HTML (a tight one unwraps its paragraphs) and keeps `render`, as do
  footnotes, which collect their definitions for the document's end.
- **Table parsing builds less per cell.** A cell without an escaped
  pipe on a line that is the source as it stands needs no offsets of
  its own: its text maps linearly from its span. Only cells with
  escapes, or on lines where a NUL was replaced, build them. The scan
  trims each cell once, and a row reserves room for its cells before
  they open their own child lists.

## Consequences

Instructions per parse and render with the GFM extensions, against
the state after decision 0075:

| Document | Before | After | pulldown-cmark |
|---|---|---|---|
| `wasabi.md` (28 KiB of tables) | 7.08M | 5.06M | 1.49M |
| 256 KiB of READMEs | 30.6M | 30.3M | 15.4M |
| 4 MiB of READMEs | 268.4M | 263.5M | |
| A 12 KiB table padded to its limit | 832M | 648M | 92M |

- The rendering of `wasabi.md` drops from 2.1M to 0.9M instructions.
  What remains for tables is parsing: a boxed node per row and per
  cell, a text node per cell, and an inline parse of each cell's
  text.
- The extension API grows by three defaulted methods and one type;
  nothing existing changes. `render` stays the way to arrange children
  by their HTML.
- The host-extension interfaces of the bindings do not offer streaming:
  a host extension renders through `render` as before.
