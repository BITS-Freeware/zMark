# 0081 — Whole-document steps around the render hooks

## Context

Decision 0061 let an application render any node kind from a host
extension. Checked against its renderer, the first adopter found three
generic needs that a hook seeing one node at a time could not meet:

1. **A step over the whole document.** Heading identifiers that skip
   the identifiers a document's own raw HTML already uses, or that a
   heading with no letters or digits gets none of, can only be chosen
   once every node has rendered. A table of contents usually comes
   before the headings it lists. Both need what the render collected,
   at a point where it is complete.
2. **A node as written.** An identifier taken from a heading as
   written, with a variable's `{{name}}` rather than its value and a
   formula's TeX rather than its rendering, needs the heading's source
   text. The hook got the node's data and its children's HTML, not
   where the node came from.
3. **A render inside a render.** Transclusion renders another
   document, with its own options and nesting limit, from the hook of
   the paragraph that names it.

The third already worked in every binding: the core keeps no global
state, the C surface holds no lock across a hook call, and each binding
releases its own bookkeeping before calling a hook. The JavaScript
binding's documentation said a hook must not re-enter the engine,
which was stale. Nothing pinned it.

For the second, every node has had a span since 0.1.0, and the JSON
tree carries it, but the render hook was never given it, and the
document did not keep the source the span points into.

For the first, a two-pass shape is what other engines and typesetters
use: a pass leaves a mark where it cannot yet write, and a later pass
fills it. A host could do that with a placeholder string of its own,
but a document can contain any string the host chooses, so the host
would have to police its own placeholders in every place a document's
text reaches the output.

## Decision

**Render hooks get each node's source span.** `CoreNode` gains `span`
and `source`, the whole source the document was parsed from (which
`Document` now keeps), and `CoreNode::source_text` reads the node's
text checked against the source. The span covers the node as written,
markers included: a heading's `#` run, a setext underline, a
container's `>` on continuation lines. Host extensions get the span
in their language's string units, as their other offsets already
count (decision 0061): bytes in C and Swift, UTF-16 code units in
JavaScript, characters in Python. The C `render_kind` hook gains
`source_start` and `source_end`; JavaScript's `renderKind` and
Python's `render_kind` a fourth argument, `[start, end]` and
`(start, end)`; Swift's `renderKind` a `Range<Int>`. A host converts
with an index of the source built once per render, so converting every
hooked node's span costs about one read of the source.

**Slots, filled after the render.** A render hook may leave a slot in
its output: U+0000, a key, U+0000. A key is 1 to 128 ASCII letters,
digits, `-`, `_`, `.`, `:` and `/`. `zmark_core::extension::slot(key)`
writes one. After the last node and every `document_suffix`, the
renderer offers each slot left in the output, in output order, to the
extensions that fill slots (`Extension::fills_slots`), in registration
order, through `Extension::fill_slot`; the first that writes HTML
takes the slot, and a slot no one fills renders as nothing. Host
extensions add a `fill_slot` hook: the C vtable appends `fill_slot`,
JavaScript has `fillSlot(key)`, Python `fill_slot(key)`, Swift
`fillSlot`.

U+0000 is the mark because no document can write it: the parser turns
every U+0000 in a source into U+FFFD, as the specification requires,
so a slot in the output can only come from a hook. While any
registered extension fills slots, a mark that does not open a valid
slot becomes U+FFFD, and so does any mark in a filler's output, so the
filled output holds no U+0000 and a filler cannot start another round.
With no filling extension registered, the renderer never searches the
output, and hook output passes as it did.

**A hook may render.** A render hook may parse and render another
document, with the options of the render it is in or others. That
render brackets itself with `begin_render` and `document_suffix` and
fills its own slots, so an extension registered on both keeps the
outer render's state across the call itself (a stack, or a separate
instance for embedded documents). Every binding's tests now pin a
nested render, and the JavaScript binding's documentation says so.

## Consequences

- The adopter's three needs are host extension code: identifiers and
  a table of contents through slots, filled from what the heading and
  raw HTML hooks collected, with each heading's text read through its
  span; transclusion through a nested render, with the embed depth
  counted by the host. `crates/zmark-ext/tests/whole_document_hooks.rs`
  carries a neutral version of each, and every binding's tests pin the
  span, a slot and a nested render.
- Breaking before 1.0: the C `render_kind` hook takes two more
  arguments, which changes `zmark-abi-1.txt`'s frozen line for it, and
  the vtable's 1.0 size now ends at `fill_slot`. `render_kind` has
  never been in a published release (it came after 0.3.0-beta.1), so
  no released host breaks. Python's `render_kind` callback takes a
  fourth argument; JavaScript callbacks that ignore it keep working.
  `Document::from_parts`, hidden from the stable API, takes the source.
- The span conversion and the slot search cost nothing unless a host
  extension counts in UTF-16 or characters, or an extension fills
  slots. The wasm module grew by about 2 KB gzipped.
- A nested render runs on the call stack, one level per level of
  embedding. Bounding that depth is the host's job, as the adopter's
  per-page embed limit already does; the engine's nesting limit
  applies inside each document.
- This amends decision 0061.
