# 0073 — Fewer allocations per node

## Context

The benchmark battery's assessment profiled zMark against the fastest
engines and found much of the remaining gap in the allocator, not in
parsing: on a table-heavy README the allocator took 37% of the time.
The causes were all small temporaries made once per node:

- each link built its opening tag in a `String` of its own, with a
  second one from `escape_href` and a third for the title, and each
  image a fourth for its alt text;
- each inline HTML node was copied into a `String` to be written;
- each code span's content was copied to normalize its line endings,
  even when it had none, and each code block was escaped into a copy
  before it was written;
- each extension node was cloned, attributes and all, to be rendered,
  and each rendered extension node asked every extension for its kind
  declarations, which an extension builds anew on every call (a
  `Vec` of owned strings);
- each HTML block line was lowercased into a copy to test its end
  condition, and each HTML block start likewise;
- each list's opening tag was built in a `String`;
- link labels folded every character through the Unicode tables, even
  ASCII;
- a table scanned each row twice (once to decide that the table goes
  on, once to build the row), built each cell's text through four
  vectors, and compared attributes against a `String` it allocated for
  the comparison;
- the output was reserved at 1.125 times the source, where READMEs need
  1.16, so it grew once more on most documents.

## Decision

Write into the output, and borrow from the tree, wherever the
temporary only carried bytes from one to the other:

- The renderer writes a link's tag, an image and inline HTML when their
  step runs, reading the node from the arena. `escape_href_into`
  appends an escaped URL to a string (public, beside `escape_href`,
  which now calls it), and copies runs of safe bytes at once.
- Code spans borrow their content when it holds no line ending; code
  blocks and info strings escape straight into the output.
- Extension nodes render by id: the finish step reads the node from
  the arena. The renderer reads the extensions' inline-text kinds once
  per render.
- HTML block starts and ends compare case-insensitively in place.
- Link labels fold ASCII by lowercasing it; no override in the folding
  table is ASCII, and a unit test holds that.
- A table keeps the row `try_continue` scanned, keyed by the line's
  address and length, and `try_row` on that line takes it; a cell's
  text and offsets come from one pass over the trimmed cell.
- The output is reserved at 1.25 times the source, and the node arena
  at one node per 20 source bytes (60 bytes a node, decision 0072).

## Consequences

Instruction counts, parse and render, against the compact storage of
decision 0072:

| Document | Before | After |
|---|---|---|
| 1 MiB ladder document, CommonMark | 114.2M | 101.5M |
| 4 MiB of READMEs, GFM | 618.9M | 518.8M |
| `wasabi.md` (28 KiB of tables), GFM | 11.1M | 7.7M |

The first is 9% below the count before decision 0072's boxes. Output is
byte-identical: the spec, regression, differential and cross-binding
suites pass unchanged. `tests/render_escapes.rs` covers the escaping
helpers, multi-byte URLs and alt text.
