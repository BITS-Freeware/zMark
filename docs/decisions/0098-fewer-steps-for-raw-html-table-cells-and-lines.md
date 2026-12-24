# 0098 — Fewer steps for raw HTML, table cells, and every line

## Context

After decision 0097 and the tag filter's fix, one-call HTML through a
session took, per document over the battery's 120 timed READMEs, 0.94
times pulldown-cmark's instructions in CommonMark and 1.035 times with
GFM, and GFM cost 1.115 times CommonMark. Profiles over those READMEs,
counting each render after the first so that a session's one-time
setup stays out, showed where the work went:

- Raw HTML with GFM went out through the tag filter in pieces: each
  `<` the filter kept was written on its own, between two copies of the
  text around it. A README of HTML blocks paid the whole block phase
  for every line inside a top-level HTML block, where a line inside a
  top-level fenced code block already went straight to the block.
- Every line that could open an extension block asked each extension
  in turn whether the line's first byte named it.
- A table cell that the inline scan renders pushed three work steps
  that ran one after another.
- The search for each line's end tested every word of the document for
  each of `\n`, `\r`, and NUL, about 6% of the instructions, and read
  each word with a bounds check of its own.
- A link's or image's URL was escaped a byte at a time, with a branch
  on each byte, about 3% of the instructions on READMEs full of badges.

## Decision

- **Raw HTML through the tag filter in whole stretches.** The renderer
  writes the literal between the `<`s the filters reject, so raw HTML
  whose tags are all kept is one copy.
- **Lines inside a top-level HTML block take the short way.** When the
  document holds one open block and it is an HTML block, the line goes
  straight to it, ends it where its end condition holds, or closes it
  on a blank line where its kind ends there, as a line inside a
  top-level fenced code block does. The open block's kind is read once
  for the three short ways.
- **Extension block starts by the set bits of the line's first byte.**
  The extensions a first byte names are asked by iterating the bits of
  that byte's set, not by asking every extension whether it is named.
- **A scanned leaf renders in place.** A streamed leaf that the inline
  scan renders, such as a table cell, opens, renders, and closes where
  the renderer schedules it.
- **One test a word for line ends.** A line ending and a NUL are all
  below `0x0E`, so one test passes a word with no byte that low, which
  is most words; only a word with one, a line's last or one holding a
  tab, is tested for each of the three. The word searches read whole
  words without a bounds check each.
- **URLs escape eight bytes at a time.** The escape finds the next byte
  to encode with the table search the inline scan uses, eight bytes a
  test, which moves to the scan module; a code span asks whether it
  holds a line ending a word at a time.

## Consequences

- Output does not change: every node, span, attribute, owner, problem,
  and HTML string, through a one-off parse and render, a one-off
  `to_html`, a session's `to_html`, and a session's parse and render,
  on the battery's 2,582 documents and the fuzz corpus, in CommonMark,
  with GFM, and with every built-in extension. A new test holds the URL
  escape to a byte-at-a-time copy of it around the word size.
- Per document over the 120 timed READMEs, one-call HTML through a
  session takes 5.3% fewer instructions in CommonMark and 5.8% fewer
  with GFM, where it now takes 0.89 times pulldown-cmark's in CommonMark
  and 0.975 times with GFM; GFM costs 1.109 times CommonMark. A README of
  HTML blocks takes 1.21M instructions in CommonMark where it took
  1.53M; one of nearly 3,000 tags 1.27M with GFM where it took 1.61M
  (pulldown-cmark, which has no tag filter, 0.80M); one full of badges
  8% fewer in CommonMark. The 256 KiB document takes 10.15M in
  CommonMark where it took 10.65M and 11.55M with GFM where it took
  12.14M (pulldown-cmark 11.64M and 11.81M), and the 3,000-row table
  25.99M where it took 27.05M (pulldown-cmark 11.87M).
- With main before this work, this work, and pulldown-cmark taking
  turns on each of the 120 READMEs for three rounds, pinned to one
  core, a session converts at 338 MiB/s in CommonMark where it
  converted at 327 (pulldown-cmark 282), and at 305 with GFM where it
  converted at 291 (284), the best of the three rounds; this work was
  faster than both in every round of both. An earlier run of the same
  kind, on a slower stretch of this machine, had it 8% and 7% faster.
- Tried and dropped: ending the inline scan's search on a mask of the
  eight bytes that hold a stop, where it finishes a byte at a time.
  Cachegrind's simulated predictor counted 10% fewer mispredicted
  branches in CommonMark for 4% more instructions, but with the two
  builds taking turns on each README the time was level or slower.
  Exact room for a table cell's one text child, where a first child
  gets room for four, took 0.6% from the 3,000-row table and 0.1 KiB
  gzipped from the HTML module's budget, more than the rest of this
  work.
- Built with Rust 1.100, the WebAssembly modules grow by 1.4 KiB
  gzipped (full, 1,052,304 bytes raw and 441,771 gzipped, 0.6 KiB under
  its budget) and 0.4 KiB (HTML, 452,560 raw and 196,566 gzipped,
  within 0.1 KiB of its budget). Rust 1.101, which CI now uses and the
  checked-in modules are built with, makes them 1,050,870 and 441,235,
  and 451,856 and 196,060, 0.5 KiB under the HTML module's budget. A
  change that grows the HTML module by more than that needs its budget
  raised (decision 0075).
- CI's Linux job had measured the modules with Ubuntu's binaryen 120,
  whose wasm-opt makes the HTML module 1.1 KiB gzipped larger than the
  version 133 the checked-in modules are built with, and so failed
  this work's budget check on a module that does not ship. It now
  downloads version 133, pinned to its published checksum, and
  `scripts/build-wasm.sh` refuses an older wasm-opt (decision 0029's
  amendment).
