# 0091 — Inline cells that own nothing

## Context

The inline phase scans each leaf block's text into a pool of cells.
A cell's text was a `Cow<str>`: borrowed from the leaf's text almost
always, owned where a character reference was decoded or an extension
replaced text. An extension's node was a `Box` in its cell. So every
cell had something to drop, and emptying the pool after each leaf
asked every cell which kind it was before freeing nothing. That
question has a different answer from one cell to the next (text, a
line break, text, emphasis), and the processor guessed it wrong often:
on English prose, dropping cells was 37K of the 543K mispredicted
branches of a one-call render, the largest single source zMark has and
pulldown-cmark does not, and 0.5M of its 46.9M instructions. Decision
0090 named cells with nothing to drop as the next step for the inline
phase.

## Decision

- **A cell's text is a `Txt`:** a slice that lives as long as the
  leaf's text (a stretch of it or a fixed string such as `[`), or the
  byte range of one string the parser keeps for the leaf, `owned`,
  which holds every decoded and replaced text one after another.
  Shortening a text for an emphasis match, unwriting it for an
  extension's link, and splitting it at a bracket claim move the
  slice's or the range's ends; none copies or allocates.
- **An extension's node waits in the parser's `exts`,** and its cell
  holds its number, as a link's cell already held its number in
  `links`. Attaching the cell moves the box into the tree, as before.
- **A cell is plain data,** `Copy` and without drop glue, which a
  compile-time assertion holds. The pool, `owned` and `exts` empty in
  constant time apart from the few owned strings and unattached
  extension nodes, and keep their capacity in the session.
- **Text reads through `owned`** where a cell is written out: the
  one-call walk, the attach walk, and the extension contexts that read
  a bracket group's text. Attaching an owned text that is not the
  source's bytes copies it into its node, where the owned string used
  to move; owned texts are few (character references and extensions'
  replacements), so the tree path allocates about as often as before.

## Consequences

- One-call HTML from a session takes 3.8% fewer instructions and 5.0%
  fewer simulated mispredicted branches on English prose (45.1M and
  515K, from 46.9M and 543K; pulldown-cmark 46.8M and 397K), 2.7% and
  4.2% fewer on Chinese prose (34.3M, from 35.3M; pulldown-cmark
  36.0M). On the 256 KiB README document, 10.84M instructions in
  CommonMark where it took 11.19M (pulldown-cmark 11.60M) and 13.49M
  with GFM where it took 13.80M; on twenty timed READMEs 8.03M, below
  pulldown-cmark's 8.17M, where it took 8.26M. The parse-then-render
  path takes about 2% fewer, and a 98-byte comment from a session
  9.5K where it took 10.0K.
- Time falls further than the counts: on the battery's 120 timed
  READMEs, medians of three interleaved rounds, a session converts at
  328 MiB/s in CommonMark where it converted at 300 (pulldown-cmark
  302) and 273 with GFM where it converted at 254 (293); the tree path
  251 where it was 235, and 226 where it was 212; the Rust book's
  chapters 405 where they were 353 (333). Smaller cells and a pool
  that is never walked to be emptied touch less memory.
- Output does not change: on the battery's 2,582 documents, 1,958
  held-out and line-ending variants, 237 pathological inputs and the
  fuzz corpus, in CommonMark, with GFM and with every built-in
  extension, every node of the tree, every problem, and the HTML of a
  one-off parse and render, a one-off `to_html`, a session's `to_html`
  and a session's parse and render are what they were.
- A cell that reads its text needs the parser's `owned` beside it,
  which the walks and contexts that read text take as an argument.
- The WebAssembly modules grow by 0.7 KiB gzipped (full, 434,538
  bytes) and 1.1 KiB (HTML, 195,447), which leaves the HTML module 1.1
  KiB under its budget.
- The arena's nodes still drop one by one when a session recycles a
  document, about 10K mispredicted branches on the prose; `Node` is
  public and stays as it is.
