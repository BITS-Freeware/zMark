# 0088 — One-call HTML from the scan

## Context

The inline phase scans each leaf block's text into a pool of cells,
where the delimiter algorithm moves, splits and wraps them, and then
copies the surviving cells into the arena as tree nodes: it counts
each node's children, widens each container's span over its content,
maps every span to the source, finds which strings can borrow the
source, joins plain text, and allocates the nodes and their child
lists. The HTML renderer then walks those nodes and the document is
freed. Profiled after M28 on the battery's 256 KiB document, the copy
and everything it feeds (the nodes' allocation, the renderer's walk
over them and the tree's freeing) came to about a sixth of a
CommonMark parse and render.

A caller that asks for HTML in one call (`Session::to_html`, and the
bindings' one-call path since decision 0085) never sees the tree. With
no extension registered nothing else reads the inline nodes either:
no whole-tree pass, no render hook, no extension renderer. The tree's
inline half is then built only to be walked once and dropped.

The roadmap planned this as M29, to be built only if zMark still
trailed the throughput leader after M28 (Mahler, 2026-12-17). It did:
on the 120 timed READMEs zMark converted 215 MiB/s in CommonMark where
pulldown-cmark converted 275 on the same machine.

## Decision

- **With no extension registered, one-call HTML renders each leaf
  block's inline content straight from the scan.** The block phase runs
  as always but leaves each leaf's text in place of its inline nodes.
  The renderer, on reaching a paragraph or heading, parses that text
  into the cell pool with the document's definitions and walks the
  surviving cells into the output: text, code spans, raw HTML, breaks,
  emphasis, links and images, an image's description as alt text, and
  an escaped character's wrapper as its content, the way the attach
  walk dissolves it. A leaf that is one plain run is escaped as it is,
  as the parse keeps such a leaf's text node. The walk keeps its own
  stack, as every walk in the engine does.
- **The paths.** `Session::to_html`, the new one-off `zmark_core::to_html`
  (a fresh session's `to_html`, returning the HTML), and through them
  the one-call HTML functions of the C ABI and the bindings
  (`zmark_render_html` and its Python, Swift and JavaScript
  counterparts). A session serves both paths; options with any
  extension take the tree path, unchanged.
- **The same HTML as the tree path, byte for byte.** Both paths share
  the scan, the plain-run test, the reference budget the document's
  leaves draw on, and the renderer's writing of each construct (the
  link and image tags, code span normalization, the raw HTML policy).
  Adjacent text the tree joins into one node arrives in its pieces,
  which escape to the same bytes.
- **Checks.** `tests/one_call_html.rs` compares the two paths on every
  specification example under each raw HTML policy and the safe
  preset, with the reference code span memo and with a highlighter; on
  every inline construct and leaf block shape, images inside links and
  links inside images, nesting 5,000 deep, the reference expansion
  limit and the nesting limit; through one session in forward and
  reverse order, and alternating with options that take the tree path.
  A property test compares them on generated Markdown, and the
  `to_html` fuzz target compares every input through one session it
  keeps across inputs.
- **What this amends.** The architecture's "renderers walk the tree"
  holds for every renderer and every call that returns or keeps a
  document; one-call HTML with no extensions is the exception. Decision
  0074's one code path held that a one-off call is a session's code run
  with empty storage; it still is, and now the tree path and the
  one-call path are two paths that must agree, which the checks above
  hold them to.

## Consequences

- Instructions per conversion, CommonMark, on the battery's harness:
  the 256 KiB document 13.89M through `parse_with` and `render_with`,
  11.11M through `zmark_core::to_html` (20% fewer), and 11.36M through
  a session with the copy out the harness makes (pulldown-cmark 11.57M);
  mispredicted branches 139.4K, 126.4K and 125.4K (pulldown-cmark
  96.7K). A 98-byte comment 18.1K one-off and 14.1K through `to_html`,
  10.3K through a session (pulldown-cmark 10.3K). On the 120 timed
  READMEs, as three interleaved rounds on one machine, a session
  converts 271 MiB/s where the tree path converts 224 and the session
  converted 222 before; pulldown-cmark converts 270, and 308 with its
  `simd` feature.
- On the micro documents, against pulldown-cmark's instructions:
  paragraphs 1.30 to 1.08 times, links 1.53 to 0.99, character
  references 1.90 to 0.94, headings 1.01 to 0.95, blank lines 1.11 to
  1.00; list items 2.17 to 1.65 and block quotes 1.79 to 1.39, whose
  remaining cost is the block phase.
- GFM keeps the tree path: its email autolinks are a whole-tree pass
  and strikethrough renders an extension's inline kind. Taking GFM
  onto this path needs the email pass folded into the scan and
  extension inline nodes rendered from the pool, a later decision.
- The WebAssembly modules grow by 1.4 KiB gzipped (full, 432,507
  bytes) and 0.8 KiB (HTML, 193,791), inside their budgets.
- The inline phase's setup and the return of its buffers are one
  function each, shared by both paths, so a field added to the inline
  parser cannot be set up for one path and missed by the other.
