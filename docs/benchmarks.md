# Benchmarks

Throughput comparisons between zmark and the other CommonMark
implementations, all run through the same criterion harness
(`cargo bench -p zmark-bench --bench compare`). The corpus is the
checked-in generated document set under `bench/corpus/` (40 documents,
checksums in `bench/corpus/MANIFEST.sha256`) plus `spec/spec.txt`.
Since 2026-12-16 every engine does the same work in each group:
`commonmark` is plain CommonMark with raw HTML passed through (no
pulldown-cmark extensions, comrak's `unsafe` render option, cmark's
`--unsafe`), and `gfm` turns on tables, strikethrough, autolinks and
task lists in each engine (pulldown-cmark has no autolinks, so its GFM
row does a little less). The runs recorded before that date compared
zMark's plain CommonMark with pulldown-cmark's `Options::all()` and
comrak's defaults, which omit raw HTML, so their ratios are only
indicative. `cmark` rows spawn the reference CLI per iteration, so
they are dominated by process spawn cost and serve only as a floor.

Results are medians over 100 samples per document; the summary number
is the geometric mean of the per-document throughputs.

## The Cross-Engine Battery

Several entries below cite the cross-engine battery. It is
[Markdown-Bench](https://github.com/BITS-Freeware/Markdown-Bench), a
separate public project that runs zMark and 21 other Markdown engines on
the same documents at like settings and measures conformance, agreement
on real documents, throughput, memory, startup, instruction counts, and
worst-case inputs. zMark's developers wrote it, and it is maintained
apart from zMark so that every engine is treated alike. Its README says
how to run it and what its numbers can and cannot show.

## Results

### 2026-11-13 — first recorded run (before M4 optimization)

- Machine: Apple M6, 12 cores, macOS 27.2
- Toolchain: rustc 1.99.1, release profile, criterion 0.7
- Repository state: `543f61d3`

| implementation   | geomean throughput |
| ---------------- | ------------------ |
| pulldown-cmark   | 517.3 MiB/s        |
| comrak           | 174.6 MiB/s        |
| zmark           | 131.5 MiB/s        |
| cmark (CLI)      | 2.7 MiB/s          |

zmark is 3.9x behind pulldown-cmark on this machine. The M4 work that
follows this baseline: profile-guided removal of per-node allocations,
byte-scanning with memchr, and branch-light hot paths, with the spec
suite required to stay at 652 of 652 after every change.

Per-document numbers for this run are in the criterion output; the
throughput gate for CI is the instruction-count benchmark
(`benches/iai.rs`), not these wall-clock numbers.

### 2026-11-13 — after the M4 optimization rounds

- Machine: Apple M6, 12 cores, macOS 27.2
- Toolchain: rustc 1.99.1, release profile, criterion 0.7
- Repository state: `c010b013`

| implementation   | geomean throughput |
| ---------------- | ------------------ |
| pulldown-cmark   | 540.8 MiB/s        |
| zmark           | 210.4 MiB/s        |
| comrak           | 192.7 MiB/s        |
| cmark (CLI)      | 2.8 MiB/s          |

The optimization rounds (arena pre-reserve, definition-scan guard,
inline buffer reuse with a generation-tagged memo, batched HTML
escaping, borrowed source slices, direct pool-to-arena attachment,
reusable label and join buffers) took zmark from 131.5 to 210.4
MiB/s — a 1.60x improvement, now ahead of comrak and 2.6x behind
pulldown-cmark. Decision 0013 records the approach and the reasons
the remaining gap is not closed.

### 2026-12-06 — before and after M21 (decision 0068)

- Machine: a shared Linux x86_64 virtual machine, 4 cores. Both
  states were measured on it back to back; compare the ratios, not
  the absolute figures with the runs above.
- Toolchain: stable rustc, release profile, criterion 0.7
- Repository state: `main` at `d52c57bc` (M20) before, M21's branch
  after

| implementation   | before M21   | after M21    |
| ---------------- | ------------ | ------------ |
| pulldown-cmark   | 273.0 MiB/s  | 271.4 MiB/s  |
| comrak           | 131.5 MiB/s  | 132.5 MiB/s  |
| zmark            | 71.9 MiB/s   | 129.6 MiB/s  |
| cmark (CLI)      | 2.6 MiB/s    | 2.5 MiB/s    |

zmark is 1.80x faster than before M21 and 2.09x behind pulldown-cmark,
where it was 3.80x behind; it is level with comrak. Counted in
instructions over the same corpus (callgrind, one parse and render of
every document), zmark went from 150.0M to 96.0M, against 47.3M for
pulldown-cmark and 103.7M for comrak.

The CI gate's own counts (`benches/iai.rs`, measured by CI's runner,
decision 0038) moved the same way: the spec parse and render from
27,540,069 to 20,643,244 instructions, and the gate's corpus from
17,292,643 to 9,515,948. `bench/iai-baseline.txt` holds the new
counts.

The work (decision 0068): text borrows the source instead of being
copied into each node, children share one list per arena instead of
a vector per node, line ends and escapable bytes are found eight bytes
at a time, extension names are shared instead of copied, and the
renderer writes constant tags and escaped text straight to its output.

This section first said that what remained of the gap was mostly the
tree, which pulldown-cmark never builds. That was wrong: pulldown-cmark
builds a `Tree<Item>` of the whole document in its first pass, and its
events walk it. The cross-engine battery's assessment (2026-12-15)
found the gap in allocator traffic, node size and repeated scans, which
decisions 0072 to 0074 address; the next section records the result.
The pulldown-cmark ratio above also compared unequal work (its
`Options::all()` against zMark's plain CommonMark); at equal options
the battery measured 2.41x to 2.48x on READMEs.

### 2026-12-16 — after the battery assessment's fixes (decisions 0070 to 0074)

Instruction counts (callgrind, one parse and render of every corpus
document and `spec.txt`, the same scratch harness on both states,
process start-up included):

| state                          | instructions |
| ------------------------------ | ------------ |
| `main` at `1983eff6`           | 32,357,656   |
| after decisions 0072 to 0074   | 29,915,029   |

Per document shape, from the decisions' own measurements: the 1 MiB
ladder document went from 114.2M to 97.7M instructions, 4 MiB of
READMEs with GFM from 618.9M to 518.8M, the table-heavy `wasabi.md`
from 11.1M to 7.7M, and a 98-byte comment from 28,320 to 18,984
through a `Session`. Peak memory on 4 MiB of READMEs fell from
46.3 MB to 32.0 MB (decision 0072). The cross-engine battery's rerun
holds the comparison with the other engines.

### 2026-12-16 — after the engine audit (decisions 0077 to 0080)

Measured on the cross-engine battery as it stands after its own audit
of 2026-12-16, with its Rust harness built against each state and
every engine at equal options. Instructions are for one parse and
render of its 256 KiB document of READMEs (cachegrind, the cost of
zero renders subtracted); throughput is over its 120 timed READMEs;
memory is the growth in peak resident memory per byte of input.

| engine                          | CommonMark | GFM   | CommonMark MiB/s | GFM MiB/s | memory per input byte |
| ------------------------------- | ---------- | ----- | ---------------- | --------- | --------------------- |
| zMark after decision 0076       | 20.4M      | 27.5M | 166              | 115       | 7.0                   |
| zMark after decisions 0077–0080 | 14.3M      | 17.8M | 230              | 174       | 5.1                   |
| pulldown-cmark                  | 11.6M      | 11.7M | 340              | 331       | 5.0                   |
| comrak                          | 20.2M      | 23.2M | 160              | 136       |                       |

zMark is at 1.24x pulldown-cmark's instructions as CommonMark, from
1.77x, and at 1.52x with GFM, from 2.35x. The throughput figures are
medians of three interleaved rounds on a shared machine, where rounds
differed by up to 6%. A 98-byte comment takes 1.4 microseconds, from
1.9 (1.0 through a `Session`, from 1.4; pulldown-cmark 0.66). The same
256 KiB document with `\r\n` line endings takes 16.1M as CommonMark.
By construct, on documents of one construct each, the ratio to pulldown-cmark runs from 0.80 (link reference
definitions) and 1.04 (one-line paragraphs) to 1.7 (emphasis, block
quotes) and 2.1 (character references and escapes, list items with
continuation lines); decision 0077 lists what remains.

## Incremental updates (M11)

What an editor keystroke costs in `zmark-incremental`, measured as a
chained editing session (`crates/zmark-incremental/benches/update.rs`):
16 single-paragraph rewrites in the middle of a paragraph-only
document, each update building on the previous document; the baseline
is a full `parse_with` over the same source chain. Criterion, 100
samples, medians. The differential corpus
(`tests/differential.rs`, 24 tests) proves the incremental result is
value-identical to the full parse; the benchmark measures only cost.

### 2026-11-23 — after the checkpoint stage (`a676b589`)

- Machine: Apple M6, 12 cores, macOS 27.2
- Toolchain: rustc 1.99.1, bench profile, criterion 0.7
- Design: full-subtree checkpoint clones per update, reparse from the
  first changed block to end-of-document

| benchmark          | median  |
| ------------------ | ------- |
| update-chain-200   | 1.0283 ms |
| full-chain-200     | 0.7550 ms |
| update-chain-2000  | 10.130 ms |
| full-chain-2000    | 7.5382 ms |

Per update (16 steps): 64.3 µs vs 47.2 µs (200-paragraph, ~10 KiB) and
633.1 µs vs 471.1 µs (2000-paragraph, ~100 KiB) — the incremental path
was 1.35x *slower* than a full parse. Blame: `checkpoint_from`
snapshot-cloned every top-level block's subtree on every call.

### 2026-11-23 — after the metadata-checkpoint + copied-tail stage (`9d1d7ffa`)

- Machine: Apple M6, 12 cores, macOS 27.2
- Toolchain: rustc 1.99.1, bench profile, criterion 0.7
- Design: metadata-only checkpoint (span, root id, continuation flag)
  built once per parse; blocks mount from the previous arena; the
  reparse window stops at the first hard block boundary after the
  edit, and the unchanged tail mounts with shifted spans

| benchmark          | median  | vs full |
| ------------------ | ------- | ------- |
| update-chain-200   | 0.3850 ms | 2.24x faster |
| full-chain-200     | 0.8623 ms | — |
| update-chain-2000  | 3.7486 ms | 2.27x faster |
| full-chain-2000    | 8.5201 ms | — |

Per update: 24.1 µs vs 53.9 µs and 234.3 µs vs 532.5 µs. The update
itself is 2.67x (200) and 2.70x (2000) faster than in the checkpoint
stage. The update-vs-full ratio flipped from 0.74x to ~2.25x between
the stages; the reparse-window change contributes more than the
checkpoint change at 2000 paragraphs because the window stops the
reparse at the first blank-line-bounded boundary after the edit while
the prefix copy shrinks to the same span. The instruction-count CI
gate (`benches/iai.rs`) is unchanged by this work.

### 2026-11-28 — with extensions registered (decision 0050)

- Machine: a shared Linux x86_64 virtual machine. Absolute times on
  it are noisy, so compare the ratios.
- Toolchain: stable rustc, bench profile, criterion 0.7
- Design: the 0045 fast path, now also with block-local extensions
  registered. The window is checked by parsing it with the next
  block's first line.

GFM documents built from sections of headings, prose with inline GFM
syntax, task lists, tables, fenced code and quotes. Each chain is one
full parse plus 16 updates, each retyping one paragraph past the
middle. The baseline is 17 full parses. The GFM bundle is
registered, and the chains are built outside the measurement.

| benchmark             | median    |
| --------------------- | --------- |
| gfm-10k/update-chain  | 3.7933 ms |
| gfm-10k/full-chain    | 9.3340 ms |
| gfm-100k/update-chain | 45.247 ms |
| gfm-100k/full-chain   | 130.77 ms |
| gfm-1m/update-chain   | 756.06 ms |
| gfm-1m/full-chain     | 2.6431 s  |

Per update, after taking out the chain's first full parse:

- 10 KiB: 0.20 ms against 0.55 ms for a full parse, 2.7x faster.
- 100 KiB: 2.35 ms against 7.69 ms, 3.3x faster.
- 1 MiB: 37.5 ms against 155.5 ms, 4.1x faster.

What remains grows with the document: the line diff, and copying the
unchanged blocks into the new arena.

The plain-document chains, measured on the same machine before and
after this change, did not regress:

| benchmark         | before    | after     |
| ----------------- | --------- | --------- |
| update-chain-200  | 1.4291 ms | 1.1360 ms |
| update-chain-2000 | 12.081 ms | 11.434 ms |

### 2026-11-29 — footnote documents (decision 0056)

- Machine: the same kind of shared Linux x86_64 virtual machine.
  Compare the ratios.
- Toolchain: stable rustc, bench profile, criterion 0.7
- Design: footnotes declare `Incremental::DocumentPass`, so an update
  copies the unchanged blocks and runs the footnote pass again over
  the assembled document. Before this, every footnote update was a
  full parse.

The GFM documents above, with a footnote reference in each section's
first paragraph and the note's definition after the section. The GFM
bundle and footnotes are registered. The chains are the same: one
full parse plus 16 updates, against 17 full parses.

| benchmark                   | median    |
| --------------------------- | --------- |
| footnotes-10k/update-chain  | 5.2267 ms |
| footnotes-10k/full-chain    | 14.063 ms |
| footnotes-100k/update-chain | 75.930 ms |
| footnotes-100k/full-chain   | 176.05 ms |
| footnotes-1m/update-chain   | 1.4873 s  |
| footnotes-1m/full-chain     | 3.3470 s  |

Per update, after taking out the chain's first full parse:

- 10 KiB: 0.28 ms against 0.83 ms for a full parse, 3.0x faster.
- 100 KiB: 4.10 ms against 10.36 ms, 2.5x faster.
- 1 MiB: 80.7 ms against 196.9 ms, 2.4x faster.

The footnote pass walks the whole assembled tree on every update, so
the gain is smaller than on GFM alone and shrinks with the document.

### 2026-12-06 — the large note, before and after M21 (decision 0068)

- Machine: the same kind of shared Linux x86_64 virtual machine, with
  both states built and measured back to back. Compare the ratios.
- Toolchain: stable rustc, release profile; Node for WebAssembly.
- Before: `main` at `d52c57bc` (M20). After: M21's branch, with the
  module built as `pkg/` is.

The note an editor holds open, as an early adopter sized it: 1 MiB in
about 25,000 top-level blocks (sections of a heading, short
paragraphs with a footnote reference, a list, a quote, code and
strikethrough, and the footnote's definition). GFM, footnotes and
heading identifiers are registered in that order. Each run types 64
characters one at a time, chaining every update on the last, and the
table gives the mean of the last 48. "Paragraph" types into a
paragraph in the middle, "heading" into the middle heading (so its
slug changes and the heading pass runs over the whole tree), and
"footnote" into the middle footnote's definition. The copying update
keeps the previous document, which the caller then drops; the in-place
update (`update_owned`, `updateInPlace`) hands it over.

Native, per keystroke:

| edit      | before: update + drop | after: update + drop | after: in place |
| --------- | --------------------- | -------------------- | --------------- |
| paragraph | 41.4 + 9.6 ms         | 6.0 + 2.1 ms         | 3.0 ms          |
| heading   | 54.2 + 13.3 ms        | 6.8 + 1.7 ms         | 4.3 ms          |
| footnote  | 49.4 + 10.9 ms        | 5.8 + 2.1 ms         | 2.6 ms          |

WebAssembly in Node, per keystroke:

| edit      | before: update + free | after: update + free | after: in place |
| --------- | --------------------- | -------------------- | --------------- |
| paragraph | 61.2 + 8.8 ms         | 7.7 + 1.1 ms         | 5.6 ms          |
| heading   | 58.7 + 9.0 ms         | 9.8 + 1.0 ms         | 9.4 ms          |
| footnote  | 47.8 + 7.0 ms         | 7.2 + 1.1 ms         | 6.1 ms          |

With no extensions, natively: 15.6, 14.7 and 18.3 ms before (plus
5 to 7 ms to drop), 3.6, 4.0 and 3.6 ms after (plus 0.6 to 0.7 ms),
and 3.1, 2.5 and 3.1 ms in place.

Every after figure is under the adopter's budget of one frame
(16.7 ms at 60 Hz). Before, the update was cheap next to everything
around it: copying every unchanged block into a new arena, dropping
the old one, and running the footnote and heading passes over the
whole tree. After, an update costs the reparsed window, one pass over
the nodes to move them to the new source, and, when a heading's slug
or a footnote's label changes, that extension's pass over the whole
tree. The `note-1m` group in `crates/zmark-incremental/benches/update.rs`
is this scenario under criterion, with a `keystroke-chain` and an
`in-place-chain`.

## WebAssembly module size

The module as `pkg/` ships it (decision 0029), built from both states
the same way:

| state             | raw       | gzip -9 |
| ----------------- | --------- | ------- |
| M20 (`d52c57bc`)  | 1,033,336 | 425,719 |
| M21               | 1,009,145 | 422,801 |
| no C exports      |   989,809 | 413,871 |
| decision 0076     |   994,709 | 415,364 |
| decision 0081     | 1,006,193 | 418,188 |
| decisions 0077–0080 | 1,015,514 | 421,817 |
| decision 0091     | 1,045,812 | 434,538 |
| decisions 0093–0096 | 1,047,553 | 438,495 |
| decision 0092     | 1,051,528 | 439,778 |
| decision 0097     | 1,053,736 | 441,844 |
| decision 0097, Rust 1.100 | 1,049,564 | 440,256 |
| decision 0096, amended | 1,049,531 | 440,370 |
| tag filter by first letter | 1,049,596 | 440,386 |
| decision 0098     | 1,052,304 | 441,771 |
| decision 0098, Rust 1.101 | 1,050,870 | 441,235 |
| budget            | 1,114,112 | 442,368 |
| HTML module       |   409,469 | 177,863 |
| decision 0076     |   414,370 | 179,277 |
| decision 0081     |   418,863 | 181,708 |
| decisions 0077–0080 |   426,995 | 185,064 |
| decision 0091     |   450,312 | 195,447 |
| decisions 0093–0096 |   444,443 | 192,640 |
| decision 0092     |   448,621 | 194,928 |
| decision 0097     |   450,450 | 195,860 |
| decision 0097, Rust 1.100 |   449,911 | 195,586 |
| decision 0096, amended |   449,793 | 195,734 |
| tag filter by first letter |   449,860 | 196,153 |
| decision 0098     |   452,560 | 196,566 |
| decision 0098, Rust 1.101 |   451,856 | 196,060 |
| its budget        |   458,752 | 196,608 |

The rows from "HTML module" on are the page-load module in
`pkg/html/` (decision 0075): Markdown to HTML with every built-in extension, the options and
limits, problems and a highlighter callback, without packages, host
extensions, incremental updates or the other output formats. The
"no C exports" row is the full module once it stopped exporting the C
ABI's 27 entry points, which it never called. The engine audit's
short ways for common lines and nodes (decision 0077) cost 14 KiB raw
in the full module and 9 KiB in the HTML module. The performance
milestones after it, through the one-call path's cells that own
nothing (decision 0091), cost 30 KiB raw in the full module and 23 KiB
in the HTML module. The security review (decisions 0093 to 0096) added
2 KiB to the full module and took 6 KiB from the HTML module, and
rendering GFM from the inline scan (decision 0092) 4 KiB more in each,
which took the full module past its raw budget, amended then. The
work for each leaf block and table cell (decision 0097) added 2 KiB
raw to the full module and 1 KiB to the HTML module, which leaves each
within a kilobyte of its gzipped budget. The rows from "Rust 1.100" on
are built with that compiler, where those before them were built with
Rust 1.97: the newer one takes 4 KiB raw from the full module, and the
fixes of decision 0096's amendment leave both modules where they were.
Ruling out tags by their first letter in the tag filter adds under
0.1 KiB raw to each module and 0.4 KiB gzipped to the HTML module,
which leaves it 0.4 KiB under its gzipped budget. Fewer steps for raw
HTML, table cells, and every line (decision 0098) add 3 KiB raw to
each module and 1.4 KiB gzipped to the full one and 0.4 KiB to the
HTML one, which leaves the HTML module within 0.1 KiB of its gzipped
budget. Rust 1.101 takes 1.4 KiB raw and 0.5 KiB gzipped from each
module, so the checked-in HTML module, built with it, is 0.5 KiB under.
Every row is measured with binaryen 133, the version the modules are
built with; an older wasm-opt makes them larger (decision 0029's
amendment).

Packing the entity table into two strings and building the JSON and
mdast exports without `serde` took the module to 992,633 raw / 414,440
gzip, about 41 KB raw under M20. The in-place update in every
binding, with the change tracking behind it, took back about 19 KB,
and exact JSON numbers (a `Number` holding an `i64` or a `u64`
instead of an `i128`) gave about 3 KB of that back again.
