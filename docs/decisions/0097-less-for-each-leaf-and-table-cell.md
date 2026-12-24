# 0097 — Less for each leaf block and table cell

## Context

After decision 0092, one-call HTML with GFM through a session took
12.74M instructions on the 256 KiB README document against
CommonMark's 10.73M (pulldown-cmark 11.73M with its GFM options), and
a 3,000-row table took 33.98M (pulldown-cmark 11.82M). Three costs
stood out, each paid whatever the document held:

- Before the inline phase, a walk over every node decided which leaf
  blocks the scan renders: a leaf is the scan's when its kind scans, no
  extension claimed it, and its children are text the block parser
  made. With GFM every leaf passes almost always, and the walk was
  0.3M instructions on the 256 KiB document.
- Each table row allocated its own list of cells, searched its line
  for a replaced NUL before asking whether the cells borrow the source
  at all, and rebuilt the table node to add its alignments; each row
  and cell allocated its extension node afresh, though a session had
  dropped as many with the document before.
- Each leaf block's inline parse moved eight buffers out of the session
  into the parser and back, and copied the whole parser to hand them
  back: about 400 instructions a leaf, 3.6% of the 256 KiB document in
  CommonMark and GFM alike.

## Decision

- **One pass in place of the walk.** When the options' scan needs no
  tree bytes and every inline kind the extensions declare scans
  (`Prepared::scans_every_leaf`), one pass over the arena's nodes and
  their parents stands in for the walk. If no extension claimed a node,
  every child of a leaf is text, and no text outside a leaf holds a
  mark byte, every leaf goes to the scan and the renderer asks no list
  which; otherwise the walk runs as before. The pass reads each node
  once, in order, without the walk's stack.
- **Table rows scan into one list** of cells that the table keeps from
  row to row, look for a replaced NUL only where the row's cells do not
  borrow the source line, and add the alignments to the table node in
  place.
- **Extension nodes keep their storage in a session.** When a session
  recycles a document, the boxes of its extension nodes, emptied, go to
  the arena's storage, and `Arena::extension_node` and
  `Arena::alloc_extension` take one from there before allocating. The
  block parser's extension blocks, tables, definition lists, and front
  matter make their nodes through them. A one-off `to_html` drops its
  document instead of recycling it, since nothing would reuse it.
- **A leaf's parse works in the session's buffers.** The inline parser
  borrows the session and works in its delimiter and bracket stacks,
  backtick memo, owned text, extension nodes, and label buffer where
  they are, and empties them when it begins. Only the cell pool and the links'
  fields, which borrow the leaf's text, move into the parser and back.
  The public contexts of the extensions' inline hooks keep their
  lifetime parameters.

## Consequences

- Through a session, one-call HTML of the 256 KiB document takes
  10.59M instructions in CommonMark where it took 10.73M, and 12.18M
  with GFM where it took 12.74M (4.4% fewer; pulldown-cmark 11.73M), so
  GFM costs 1.15 times CommonMark (from 1.19). The 3,000-row table
  takes 28.70M where it took 33.98M (15.5% fewer). Parse and render
  takes 14.27M with GFM where it took 14.49M, and a one-off `to_html`
  10.30M in CommonMark where it took 10.47M.
- On twenty timed READMEs the counts fall 2.5% with GFM (10.56M to
  10.29M) and 1.3% in CommonMark (7.93M to 7.82M), and on the Rust
  book's introduction 3.4% and 1.3%. On the battery's 120 timed
  READMEs, with this decision, the engine before it, and pulldown-cmark
  taking turns on each document for three rounds on a machine slower
  than earlier ones, a session converts with GFM at 166 MiB/s where it
  converted at 160 (medians; pulldown-cmark 168), faster in every
  round. In CommonMark the time stays level within the machine's noise
  though the counts fall: pinned to one core, the best of three rounds
  is 258 MiB/s against 260, and pulldown-cmark ran about 12% behind
  both.
- Output does not change: every node, span, attribute, owner, and
  problem, and the HTML of a one-off parse and render, a one-off
  `to_html`, a session's `to_html`, and a session's parse and render,
  are what they were on the battery's 2,582 documents and the fuzz
  corpus, in CommonMark, with GFM, and with every built-in extension.
- `Arena::extension_node` and `Arena::alloc_extension` are new public
  API, which a host's extension may call to the same end.
- A session keeps the boxes of the largest document's extension nodes,
  as it keeps the room of its other storage.
- The WebAssembly modules grow by 1.8 KiB gzipped (full, 1,053,736
  bytes raw and 441,844 gzipped, 0.5 KiB under its budget) and 0.7 KiB
  (HTML, 195,860 gzipped, 0.7 KiB under its budget).
