# 0077 — Work per line, per leaf, and per node

## Context

After decisions 0072 to 0076, one parse and render of the battery's
256 KiB document of READMEs took 20.4M instructions as CommonMark,
against 11.6M for pulldown-cmark and 20.2M for comrak, and 27.5M with
the GFM extensions. An audit of the whole engine, one construct at a
time, found that the tree was not the cost. A one-line paragraph of
plain text, which needs a paragraph node, a text node, and three
writes to the output, took more than twice pulldown-cmark's
instructions, and the surplus was the same everywhere: work done for
every line, every leaf block, and every inline node whether or not
the document called for it.

- **Every leaf block kept a line-by-line record of its text.** A
  paragraph's text is its lines joined with newlines, and a `TextMap`
  recorded an anchor per line so that inline spans could be mapped
  back to the source. Decision 0068 already kept the text itself
  borrowed whenever the lines follow one another in the source, which
  is nearly always. For such a text the map says nothing the text's
  start does not, and it was built, stored in a slot per node, and
  searched for every inline node all the same.
- **Every line walked every block start.** A line of prose was offered
  to each block-start scanner in turn before it could continue its
  paragraph, and the pass that clears the last-line-blank flags
  visited every open block on every line.
- **The inline tree was built twice.** The inline phase builds its
  nodes in a pool of cells and then copies them into the arena. The
  copy grew each child list as it went, compared bytes to find out
  whether a string was a slice of the source, left the leaf's original
  text node behind dead, and ran even for a leaf whose text held
  nothing an inline construct could start with.
- **The renderer pushed a step per node.** Its work stack exists so
  that nesting cannot overflow the call stack, and it was used for
  text, breaks, and code spans, which nest nothing.
- **A link's fields were searched for.** Whenever a paragraph's text
  was a copy of its lines (behind a block quote marker or a list
  item's indentation, or with `\r\n` line endings), each destination,
  title, and label was looked for in the link's span with a substring
  search to see whether it could borrow the source.

## Decision

- **A text that is one stretch of the source maps by its start.**
  Lines are appended to a leaf's text by their source offsets, so
  whether a line follows on is a comparison of two numbers. A text
  that stayed one stretch has no map: a byte's source offset is the
  stretch's start plus its place. Only a text the source does not
  hold as one stretch gets a `TextMap`, taken from a pool.
- **A map is filed under the text node, not the leaf block.** Text
  that a close hook moves to another block (a description term's)
  keeps its mapping with no help from the hook, so
  `CloseCtx::take_text_map` and `set_text_map`, and the public
  `TextMap` type they traded in, are removed. This breaks the
  extension API before 1.0; the description-lists built-in was their
  only user here.
- **A line's first byte decides what is scanned for.** One table says
  which built-in block starts can begin with a byte, and a line that
  continues the open paragraph, or opens one in the document, a block
  quote, or a list item, and whose first byte can start no block,
  skips the walk over block starts. The last-line-blank pass clears
  only the blocks that can hold a set flag. Line ends are found a
  word at a time with one test per word.
- **A leaf of plain text skips the inline phase.** When a leaf's text
  holds no byte that can start an inline construct or call an
  extension, the text node the block phase made stays as the leaf's
  only child, less its trailing whitespace.
- **Inline nodes are attached with exact child lists.** The walk from
  the pool to the arena counts a node's children first, so each child
  list takes exactly its length, and the leaf's own text node is made
  over as the first inline node. A string that is a slice of the
  source is recognized by where it points. Cells are smaller: a
  link's fields sit in a side table, and an extension cell holds the
  tree node's own box.
- **The renderer writes inline nodes in a direct loop.** Text, breaks,
  code spans, emphasis, strong emphasis, and links are written by one
  loop over a leaf's children when no hook can claim them, and a step
  is pushed only to resume after a nested container. Escaping finds
  its four special bytes a word at a time.
- **A link's fields are found by their place.** A field cut from a
  copied text sits at a known offset in the copy, and the copy's map
  gives that offset's place in the source, so one comparison says
  whether the field borrows. A field an extension made is compared
  with the link's whole span and is not searched for.
- **An ASCII character is classed without the Unicode tables.** The
  characters on either side of a delimiter run are read directly when
  they are ASCII, and the range tables answer for the rest.

None of this changes a tree or a byte of output. A comparison harness
outside the repository held each step to it: HTML, the tree with every
span, the link definitions, and the problems of about 34,000 documents
(the battery's READMEs, the specification examples, the fuzz seeds,
and 30,000 generated documents) under the CommonMark, GFM, and
all-extensions sets, before and after.

## Consequences

Instructions for one parse and render of the 256 KiB document, on the
battery as it stands after its own audit of 2026-12-16:

| State | CommonMark | GFM |
|---|---|---|
| After decision 0076 | 20.4M | 27.5M |
| Text maps and the per-line path | 17.1M | 24.3M |
| Inline attachment and plain leaves | 15.0M | 22.1M |
| The renderer's loop | 14.4M | 21.4M |
| Decisions 0078 and 0079 | 14.4M | 18.1M |
| Link fields and ASCII classing | 14.3M | 17.8M |
| pulldown-cmark | 11.6M | 11.7M |
| comrak | 20.2M | 23.2M |

- zMark is 1.24 times pulldown-cmark on this document as CommonMark,
  where it was 1.77 times, and 1.52 times with GFM, where it was 2.35
  times. A plain one-line paragraph costs 1.04 times
  pulldown-cmark's instructions.
- On the battery's 120 timed READMEs, throughput goes from 166 to
  about 230 MiB/s as CommonMark and from 115 to about 174 MiB/s with
  GFM, on a machine where pulldown-cmark runs at 340 and comrak at
  160. A 98-byte comment takes 1.4 microseconds where it took 1.9,
  and 1.0 through a session where it took 1.4.
- Peak memory falls from 7.0 to 5.1 bytes per byte of input (7.8 to
  5.6 with GFM), level with pulldown-cmark's 5.0, which builds no
  tree: the line records are gone and child lists take exactly their
  length.
- A copy of the document with `\r\n` line endings takes 16.1M. Its
  multi-line paragraphs are still copies with line-by-line maps,
  because their text joins lines with `\n`. Keeping such text borrowed
  would put `\r\n` in the text every inline construct and every
  extension hook reads, so it is left as it is.
- What remains above pulldown-cmark is spread thin. By construct, the
  largest ratios are character references and escapes (2.1 times),
  list items with continuation lines (2.1), emphasis (1.7), and block
  quotes (1.7).
- The extension API loses `CloseCtx::take_text_map`,
  `CloseCtx::set_text_map`, and the `parser::textmap` module with its
  `TextMap` type. A close hook that moves
  text nodes needs no replacement: the mapping moves with them.
- The short ways are more code. With decisions 0078 to 0080 the full
  WebAssembly module grows from 1,006,193 to 1,015,514 bytes (418,188
  to 421,817 gzipped) and the HTML module from 418,863 to 426,995
  (181,708 to 185,064 gzipped), both inside their budgets.
- The instruction-count baseline in `bench/iai-baseline.txt` is
  refreshed from the pull request's CI counts: the specification goes
  from 20,643,244 to 14,300,103 instructions and the corpus from
  9,515,948 to 5,840,153, decisions 0072 to 0076 included.
