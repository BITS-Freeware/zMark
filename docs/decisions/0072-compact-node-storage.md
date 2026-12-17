# 0072 — Compact node storage

## Context

The cross-engine benchmark battery measured zMark's memory per node at
about 184 bytes, spread over five parallel vectors: the `Node` kind (88
bytes, because a link's payload sat inline in every node), a span of two
`usize` offsets (16), a child range of three `usize` (24), a parent
`Option<NodeId>` (16), and, once any node had them, an attribute `Vec`
(24) and an owner `Option<usize>` (16) per node. READMEs average one node
per 22 source bytes, so on a representative 4 MiB document zMark's peak
memory was 53 MiB above the input, against 21 MiB for pulldown-cmark
and 32 MiB for cmark.

`Node` is public and exhaustive, and decision 0069 froze the Rust API
for 1.0. Nothing is published as 1.0 yet: decision 0069 itself leaves
breaking fixes open until production testing ends, and the semver check
has no baseline before the `v1.0.0` tag. A change to the layout after
the tag would wait for 2.0. Mahler chose to make it now (2026-12-15),
and to take the long-term layout over keeping the public types as they
were with private storage under them.

## Decision

- **`Node` is 32 bytes.** The payloads larger than a string are boxed:
  `Node::Link(Box<LinkData>)`, `Node::CodeBlock(Box<CodeBlockData>)`,
  `Node::HtmlBlock(Box<HtmlBlockData>)` and
  `Node::Extension(Box<ExtNode>)`. Text, code spans, inline HTML, lists,
  headings and the payload-free kinds stay inline. Matching through the
  box reads the same (`Node::Link(link) => link.url`); building one
  takes a `Box::new`, and a pattern that destructures the payload's
  fields moves inside the box.
- **`NodeId` is a 32-bit index with a niche**, so `NodeId` and
  `Option<NodeId>` take 4 bytes each. `NodeId::index` still returns a
  `usize`, and ids still order by index. An arena holds at most
  `u32::MAX - 1` nodes; a document that large needs hundreds of
  gigabytes before it gets there, and `alloc` panics past it.
- **Spans and child ranges are stored in 32 bits.** `Span` keeps its
  `usize` fields: the arena packs a span when it stores one and widens
  it when it hands one out, so no caller converts. A node's span, child
  range and parent sit together in one 24-byte slot.
- **Attributes and owners live in side tables.** A node with attributes
  holds a 4-byte place in a list of attribute lists; a claimed node
  holds its extension's position plus one in 4 bytes. Both tables grow
  only as far as the last node that uses them.
- **`NodeEntry`, `Arena::entry` and `Arena::entry_mut` are gone.** The
  kind and the span are not stored together any more, so no reference
  to both exists. `Arena::kind_mut` replaces `entry_mut(id).kind`;
  `kind` and `span` read as before.
- **A source is at most `MAX_INPUT_BYTES` (4 GiB less one byte).**
  `check_input` and `try_parse_with` refuse a longer source with
  `InputTooLarge`, whatever the options' own limit, so every binding and
  the CLI report it as they report the options' limit. `parse_with`,
  which cannot fail, panics on such a source, and says so in its
  documentation. WebAssembly, the only 32-bit target, cannot hold a
  longer string anyway.

## Consequences

- A node costs 60 bytes where it cost 152 in plain CommonMark and up to
  184 with extensions: 32 for the kind, 24 for the slot and 4 in the
  shared child list, plus 4 in each side table a document uses. On the
  4 MiB set of READMEs, the CLI's peak memory goes from 46.3 MB to
  32.0 MB in CommonMark and from 59.4 MB to 41.0 MB with GFM; on the
  4 MiB ladder document, from 34.9 MB to 27.8 MB.
- Each link, code block, HTML block and extension node allocates its
  box. On a 1 MiB document the parse and render take about 2% more
  instructions, mostly in the allocator, and the same time within the
  machine's noise. The allocation work that follows from the same
  assessment removes more allocations per link than the box adds.
- The Rust API breaks where the decision says, before 1.0. The JSON
  tree format, the C ABI and the bindings do not change: they copy
  spans and ids out as before.
- `tests/arena_layout.rs` holds the sizes, the ids' index and order,
  the span limit at its edge and the side tables, so a change that
  grows a node fails a test.
