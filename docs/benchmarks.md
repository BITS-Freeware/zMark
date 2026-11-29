# Benchmarks

Throughput comparisons between zmark and the other CommonMark
implementations, all run through the same criterion harness
(`cargo bench -p zmark-bench --bench compare`). The corpus is the
checked-in generated document set under `bench/corpus/` (40 documents,
checksums in `bench/corpus/MANIFEST.sha256`) plus `spec/spec.txt`.
The competitor numbers use each library's default feature set
(`pulldown-cmark` with all extensions on, `comrak` with default
options); `cmark` rows spawn the reference CLI per iteration, so they
are dominated by process spawn cost and serve only as a floor.

Results are medians over 100 samples per document; the summary number
is the geometric mean of the per-document throughputs.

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
