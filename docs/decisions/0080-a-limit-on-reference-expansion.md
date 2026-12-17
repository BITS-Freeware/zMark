# 0080 — A limit on reference expansion

## Context

An audit of the cross-engine benchmark battery ran cmark's own
pathological inputs against zMark and found two that the engine's
linearity guarantee did not cover.

- **Reference expansion.** A link reference definition is written
  once and used any number of times, and every use writes the
  definition's destination and title to the output. One definition
  with a long destination and many `[a]` references makes an output
  that is the product of the two: 16 KB of input rendered 16 MiB of
  HTML, quadratic in the input, under `Options::safe()` too. Parsing
  stayed linear, since the tree's links share the definition's bytes,
  but every renderer and exporter writes them out. cmark bounds this:
  the destinations and titles its reference links take may add up to
  the document's size or 100,000 bytes, whichever is larger, and a
  reference past that is left as text.
- **Unclosed CDATA.** An inline `<![CDATA[` with no `]]>` was scanned
  to the end of the paragraph and the failure forgotten, so the next
  opener scanned again. A run of openers took time quadratic in its
  length: 464 ms for 144 KB, and more than six seconds for 576 KB,
  where cmark takes 32 ms. The scans for unclosed comments, processing
  instructions, and declarations already remembered their failures.

The battery's audit also found an input from cmark's regression file
where zMark, like cmark 0.31.2, made a link of an angle-bracket
destination with a line ending after a backslash. That one is a
reference bug since fixed and is recorded as an amendment to decision
0065.

## Decision

- **Reference links share a budget of expanded bytes.** Each
  reference that resolves spends its definition's destination and
  title lengths from a budget of `max(source length, 100,000)` bytes,
  in document order. A reference the budget cannot pay for is not a
  link: its brackets and text stay literal text, as an undefined
  reference's do, and a problem says the reference was left as text
  because the document's references passed the expansion limit. The
  rule and the numbers are cmark's, so the two agree on which
  references resolve.
- **The limit is not an option.** It bounds engine work the way the
  table padding limit does (decision 0070), and a document of real
  text never reaches it: the links of such a document would have to
  write more bytes of destinations than the document has bytes.
- **The incremental editor takes the full parse near the limit.**
  Which references resolve depends on every reference before them, so
  a reparsed window cannot decide alone. A document records how many
  bytes its references took, or that some were left as text, and an
  update reuses blocks only when nothing was left as text and what was
  taken fits the new source's budget. Otherwise it parses in full. An
  update's count keeps the links of replaced blocks, which only sends
  a later update to the full parse sooner.
- **An unclosed CDATA section is remembered.** The scan reports how
  far the section's body runs, as cmark's does, and once one opener in
  a text is found unclosed, no later one is scanned.

## Consequences

- A 65 KB document of one 1,024-byte destination and 16,000
  references renders 97 links and leaves the rest as text, as cmark
  0.31.2 does on the same input. The tests pin the count of links
  below the floor, above it, and with a title, each as cmark has it.
  Output is bounded by a constant times the input.
- The run of CDATA openers scales linearly, under a test that fails
  on quadratic growth.
- An update of a document that never passed the limit, which is every
  ordinary document, is incremental as before. A regression test
  compares an update with a full parse where the edit moves the
  budget across the limit.
- `Document` carries the count in a hidden field, for the incremental
  crate; it is not part of the tree format or of any export.
- The security model lists the limit with the table padding bound.
