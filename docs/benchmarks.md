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

### 2026-12-24 — opt-in native paths and multi-core scaling vs current `main` (`beb1c340`, `43f46f75` + hardening)

Interleaved ABBA measurements (`A1 -> B1 -> B2 -> A2`) comparing
`beb1c340` (`43f46f75` plus boundary hardening, `Session::to_html`
with `--features simd`) against `2495ef41` (`--features
simd,native-gfm,stage1`), alongside buffer-reusing `pulldown-cmark`
0.13.6 (`html` and `simd` enabled; no autolinks or tagfilter). Both
arms used `rustc 1.100.1`, `opt-level = 3`, `lto = true`, and
`codegen-units = 1`, and passed 174 `(workload × flavor)` byte-for-byte
HTML parity checks before timing. High-spread candidate rows (`IQR > 10%`) are
marked (on i7-4785T, the `beb1c340` `base_a2` half of `table_240x6_aligned`
GFM also had `IQR 10.1%`).

Apple M4 Max (NEON, `n = 7 × 2` rounds):

| workload | flavor | `beb1c340` `simd` | `2495ef41` `+native-gfm,stage1` | ratio | vs `pulldown-cmark` (`simd`) |
| --- | --- | ---: | ---: | ---: | ---: |
| `corpus_41_geomean` | CommonMark | 566.9 MiB/s | 846.4 MiB/s | 1.49x | 1.92x (441.6) |
| `note_1m` | CommonMark | 631.5 MiB/s | 996.9 MiB/s | 1.58x | 2.10x (474.5) |
| `spec.txt` | CommonMark | 405.6 MiB/s | 595.9 MiB/s | 1.47x | 1.41x (422.9) |
| `lists_quotes_64k` | CommonMark | 246.9 MiB/s | 422.8 MiB/s | 1.71x | 1.42x (298.2) |
| `crlf_64k` | CommonMark | 353.3 MiB/s | 610.1 MiB/s | 1.73x | 1.63x (373.8) |
| `corpus_41_geomean` | GFM | 524.4 MiB/s | 796.4 MiB/s | 1.52x | 1.80x (443.5) |
| `note_1m` | GFM | 584.4 MiB/s | 937.3 MiB/s | 1.60x | 1.91x (490.0) |
| `spec.txt` | GFM | 383.4 MiB/s | 563.4 MiB/s | 1.47x | 1.33x (422.2) |
| `tables_64k` | GFM | 103.3 MiB/s | 539.1 MiB/s | 5.22x | 2.43x (221.7) |
| `tables_plain_64k` | GFM | 75.0 MiB/s | 708.0 MiB/s | 9.44x | 2.78x (254.5) |
| `table_240x6_aligned` | GFM | 53.0 MiB/s | 475.5 MiB/s | 8.97x | 2.76x (172.4) |
| `table_240x6_sparse` | GFM | 14.4 MiB/s | 223.7 MiB/s | 15.53x | 3.00x (74.5) |
| `prose_64k` | GFM | 1,124.8 MiB/s | 4,071.5 MiB/s | 3.62x | 3.41x (1,192.4) |
| `gfm_mark_100pct` | GFM | 408.9 MiB/s | 1,234.0 MiB/s | 3.02x (IQR 10.3%) | 1.61x (768.0) |
| `lists_quotes_64k` | GFM | 238.0 MiB/s | 385.3 MiB/s | 1.62x | 1.35x (285.3) |
| `crlf_64k` | GFM | 339.4 MiB/s | 574.1 MiB/s | 1.69x | 1.54x (372.8) |

Intel Core i7-4785T (x86-64 AVX2, pinned with `taskset -c 0`, `n = 5 × 2` rounds):

| workload | flavor | `beb1c340` `simd` | `2495ef41` `+native-gfm,stage1` | ratio | vs `pulldown-cmark` (`simd`) |
| --- | --- | ---: | ---: | ---: | ---: |
| `corpus_41_geomean` | CommonMark | 195.9 MiB/s | 305.0 MiB/s | 1.56x | 1.67x (182.9) |
| `note_1m` | CommonMark | 210.8 MiB/s | 358.1 MiB/s | 1.70x | 1.82x (196.4) |
| `corpus_41_geomean` | GFM | 177.6 MiB/s | 291.1 MiB/s | 1.64x | 1.61x (180.7) |
| `note_1m` | GFM | 188.2 MiB/s | 333.3 MiB/s | 1.77x (IQR 10.1%) | 1.72x (193.8) |
| `tables_64k` | GFM | 32.3 MiB/s | 223.2 MiB/s | 6.91x | 3.48x (64.1) |
| `tables_plain_64k` | GFM | 25.6 MiB/s | 283.8 MiB/s | 11.08x | 4.14x (68.6) |
| `table_240x6_aligned` | GFM | 17.3 MiB/s | 208.2 MiB/s | 12.05x | 4.50x (46.3) |
| `table_240x6_sparse` | GFM | 4.5 MiB/s | 104.5 MiB/s | 23.28x (IQR 15.7%) | 4.67x (22.4) |
| `prose_64k` | GFM | 508.5 MiB/s | 1,912.5 MiB/s | 3.76x | 1.93x (992.0) |
| `gfm_mark_100pct` | GFM | 140.4 MiB/s | 482.6 MiB/s | 3.44x (IQR 17.2%) | 1.53x (314.6) |

AMD Ryzen 7 5800X3D (Zen 3, x86-64 AVX2, pinned with `taskset -c 8`, `cfa6a182` vs `beb1c340`, `n = 5 × 2` rounds):

| workload | flavor | `beb1c340` `simd` | `cfa6a182` `+native-gfm,stage1` | ratio | vs `pulldown-cmark` (`simd`) |
| --- | --- | ---: | ---: | ---: | ---: |
| `corpus_41_geomean` | CommonMark | 361.7 MiB/s | 561.4 MiB/s | 1.55x | 1.67x (335.4) |
| `note_1m` | CommonMark | 405.1 MiB/s | 676.0 MiB/s | 1.67x | 1.86x (363.5) |
| `spec.txt` | CommonMark | 250.8 MiB/s | 400.4 MiB/s | 1.60x | 1.38x (291.1) |
| `lists_quotes_64k` | CommonMark | 143.8 MiB/s | 234.6 MiB/s | 1.63x | 1.26x (186.1) |
| `crlf_64k` | CommonMark | 207.9 MiB/s | 349.4 MiB/s | 1.68x | 1.38x (252.8) |
| `corpus_41_geomean` | GFM | 327.2 MiB/s | 545.9 MiB/s | 1.67x | 1.65x (330.2) |
| `note_1m` | GFM | 370.8 MiB/s | 652.1 MiB/s | 1.76x | 1.81x (360.1) |
| `spec.txt` | GFM | 239.8 MiB/s | 376.8 MiB/s | 1.57x | 1.29x (292.4) |
| `tables_64k` | GFM | 57.7 MiB/s | 422.8 MiB/s | 7.33x | 3.49x (121.1) |
| `tables_plain_64k` | GFM | 44.7 MiB/s | 543.7 MiB/s | 12.16x | 4.11x (132.2) |
| `table_240x6_aligned` | GFM | 31.7 MiB/s | 370.6 MiB/s | 11.69x | 4.38x (84.5) |
| `table_240x6_sparse` | GFM | 8.2 MiB/s | 171.5 MiB/s | 20.85x | 4.06x (42.2) |
| `prose_64k` | GFM | 941.3 MiB/s | 4,222.1 MiB/s | 4.49x | 2.27x (1,858.4) |
| `gfm_mark_100pct` | GFM | 262.0 MiB/s | 1,013.4 MiB/s | 3.87x | 1.71x (592.8) |
| `lists_quotes_64k` | GFM | 140.4 MiB/s | 222.6 MiB/s | 1.59x | 1.21x (184.1) |
| `crlf_64k` | GFM | 201.9 MiB/s | 333.2 MiB/s | 1.65x | 1.33x (250.3) |

In the Apple M4 Max warm `Session` allocation run on `2495ef41`,
`spec.txt`, `comment_98b`, `tables_64k`, `tables_plain_64k`,
`table_240x6_aligned`, `table_240x6_sparse`, `prose_64k`,
`gfm_mark_100pct`, `lists_quotes_64k`, `lf_64k`, and `crlf_64k`
performed zero heap allocations. On non-canonical `gfm_no_auto` and
`zmark_tree` paths when `native-gfm` and `stage1` were compiled in,
`2495ef41` trailed `beb1c340` by 7–12% on tables because
`CanonicalTables::try_continue` allocated a fresh row `Vec` per body
row; reusing `TreeTableState::cells` in the follow-up fix recovered
M4 Max `gfm_no_auto` tables to `0.94x–0.99x` on `Session` and
`0.96x–1.00x` on `zmark_tree` (non-canonical `corpus_41_geomean`
remained `0.96x–0.97x` on M4 Max and `0.94x` on i7-4785T on
`2495ef41`; default `zmark-core` builds and WebAssembly compile none
of `native-gfm` or `stage1`).

Multi-core scaling (`zmark-parallel`, `2495ef41` on M4 Max / i7-4785T and `cfa6a182` on Ryzen 7 5800X3D vs `beb1c340` 1T
`simd` and opt 1T, direction-balanced sweeps passing 192 timed parity
checks on M4 Max, 144 on Ryzen 7 5800X3D, and 96 on i7-4785T; `to_html` / `to_html_chunks`, candidate peaks with `IQR > 10%` marked):

| machine (ISA, swept workers) | `batch_410_docs` (CM / GFM) | `doc_4m` (CM / GFM) | `tables_1m` GFM | `prose_1m` GFM |
| --- | --- | --- | --- | --- |
| Apple M4 Max (NEON, 1–12 workers, `n = 7`) | 4.21 GiB/s @ 12T (7.01x opt, 10.40x base) / 4.02 GiB/s @ 12T (6.94x, 10.01x) | 3.81 (IQR 37.6%) / 2.91 (IQR 23.4%) GiB/s @ 12T / 3.62 / 2.79 GiB/s @ 12T (6.08x, 8.60x) | 3.11 (IQR 14.7%) / 3.44 GiB/s @ 10T (7.31x opt, 41.85x base) | 8.09 / 9.97 GiB/s @ 6T (2.26x opt, 7.21x base) |
| AMD Ryzen 7 5800X3D (AVX2, 1–8 physical cores, `n = 5`) | 2.22 GiB/s @ 8T (5.42x opt, 8.22x base) / 2.09 GiB/s @ 8T (IQR 13.7%; 5.35x, 8.37x) | 1.88 (IQR 11.6%) / 2.24 GiB/s @ 8T (4.30x, 6.61x) / 1.83 (IQR 10.9%) / 2.15 GiB/s @ 8T (4.39x, 6.85x) | 1.60 @ 6T (IQR 42.1%) / 2.44 GiB/s @ 8T | 6.51 @ 4T / 8.83 GiB/s @ 6T (1.64x opt, 7.13x base) |
| Intel Core i7-4785T (AVX2, 1–4 physical cores, `n = 5`) | 0.60 GiB/s @ 4T (IQR 15.0%; 2.78x, 4.11x) / 0.65 GiB/s @ 4T (3.18x, 4.97x) | 0.56 / 0.59 GiB/s @ 4T (2.44x, 3.67x) / 0.46 (IQR 31.7%) / 0.56 GiB/s @ 4T | 0.48 / 0.53 (IQR 39.9%) GiB/s @ 3T (2.16x opt, 22.42x base) | 2.27 / 2.90 GiB/s @ 3T (1.24x opt, 4.51x base) |

On M4 Max, `batch_410_docs` and `doc_4m` both showed `6T -> 7T = 1.14x`
across the two 6-core P-clusters (while `batch_41_docs` and GFM
`prose_1m` measured `0.99x`). On the Ryzen 7 5800X3D (`Cpus_allowed_list: 8-15`,
one hardware thread per physical core), oversubscribing 16 threads across
those 8 cores regressed throughput to `0.18x–0.68x` of 8 threads.

Bare-metal Linux `perf stat` hardware counters on AMD Ryzen 7 5800X3D
(`beb1c340` 1T `simd` vs `cfa6a182` 1T and 8T `simd+native-gfm+stage1+parallel`):

| workload (flavor, iters) | 1T instructions (vs `beb1c340`) | 1T branch-misses | 1T L1d load-misses | 1T cache-misses | 8T insn vs opt 1T |
| --- | --- | ---: | ---: | ---: | ---: |
| `tables_1m` (GFM, 80) | -83.7% (22.95B → 3.74B, IPC 3.45 → 4.03) | -80.4% | -90.6% | -89.4% | +2.6% |
| `doc_4m` (GFM, 25) | -32.5% (5.79B → 3.91B, IPC 2.86 → 2.88) | -20.5% | -28.9% | -36.7% | +3.5% |
| `note_1m` (GFM, 80) | -38.9% (3.53B → 2.16B, IPC 3.45 → 3.58) | -9.0% | -34.7% | -52.3% | +36.6% |
| `spec_205k` (CM, 200) | -36.3% (2.15B → 1.37B, IPC 2.93 → 2.85) | -16.2% | -25.4% | -46.6% | +18.5% |

### 2026-12-23 — historical pre-rebase opt-in native paths (`simd` + `native-gfm` + `stage1`, decisions 0098–0099)

These historical measurements compare the pre-rebase `59361676`
baseline (`Session::to_html` with `--features simd`) against the
pre-rebase `3fac97ac` candidate (`--features simd,native-gfm,stage1`),
plus a buffer-reusing `pulldown-cmark` arm, in a standalone interleaved
ABBA harness (`A1 -> B1 -> B2 -> A2`). They predate M31 (decision
0092), M32 (decision 0097), and the reconciled submission on `7225e306`,
so they do not measure the delta over current `main`. Within each
measured build, 174 `(workload × flavor)` HTML parity checks passed
before timing. Compare ratios within each machine's table, not against
`criterion` or the cross-engine battery.

Apple M4 Max (NEON, `n = 7 × 2` rounds):

| workload | flavor | `59361676` `simd` | `3fac97ac` `+native-gfm,stage1` | ratio | vs `pulldown-cmark` |
| --- | --- | --- | --- | --- | --- |
| `corpus_41_geomean` | CommonMark | 570.8 MiB/s | 856.2 MiB/s | 1.50x | 1.94x (441.6) |
| `note_1m` | CommonMark | 632.5 MiB/s | 1,008.1 MiB/s | 1.59x | 2.09x (482.8) |
| `spec.txt` | CommonMark | 390.3 MiB/s | 596.2 MiB/s | 1.53x | 1.42x (420.4) |
| `lists_quotes_64k` | CommonMark | 240.3 MiB/s | 393.1 MiB/s | 1.64x | 1.35x (291.6) |
| `crlf_64k` | CommonMark | 343.5 MiB/s | 602.0 MiB/s | 1.75x | 1.59x (378.0) |
| `corpus_41_geomean` | GFM | 517.7 MiB/s | 801.6 MiB/s | 1.55x | 1.81x (442.4) |
| `tables_64k` | GFM | 84.4 MiB/s | 533.5 MiB/s | 6.32x | 2.45x (218.0) |
| `tables_plain_64k` | GFM | 64.5 MiB/s | 725.3 MiB/s | 11.24x | 2.90x (250.5) |
| `table_240x6_aligned` | GFM | 45.4 MiB/s | 527.8 MiB/s | 11.62x | 2.88x (183.3) |
| `table_240x6_sparse` | GFM | 11.6 MiB/s | 223.9 MiB/s | 19.34x | 2.89x (77.4) |
| `prose_64k` | GFM | 1,126.1 MiB/s | 4,015.7 MiB/s | 3.57x | 3.37x (1,191.8) |
| `gfm_mark_100pct` | GFM | 228.0 MiB/s | 1,246.2 MiB/s | 5.46x | 1.66x (750.1) |

Intel Core i7-4785T (x86-64 AVX2, 4C/8T, `n = 5 × 2` rounds):

| workload | flavor | `59361676` `simd` | `3fac97ac` `+native-gfm,stage1` | ratio | vs `pulldown-cmark` |
| --- | --- | --- | --- | --- | --- |
| `corpus_41_geomean` | CommonMark | 197.0 MiB/s | 310.8 MiB/s | 1.58x | 1.86x (167.1) |
| `note_1m` | CommonMark | 213.2 MiB/s | 364.4 MiB/s | 1.71x | 2.06x (177.0) |
| `corpus_41_geomean` | GFM | 172.7 MiB/s | 296.1 MiB/s | 1.71x | 1.75x (168.9) |
| `note_1m` | GFM | 178.6 MiB/s | 346.1 MiB/s | 1.94x | 1.89x (183.2) |
| `tables_64k` | GFM | 26.1 MiB/s | 227.4 MiB/s | 8.70x | 3.27x (69.5) |
| `tables_plain_64k` | GFM | 20.5 MiB/s | 289.8 MiB/s | 14.10x | 3.67x (79.0) |
| `table_240x6_sparse` | GFM | 3.6 MiB/s | 106.1 MiB/s | 29.47x | 4.90x (21.6) |

In the Apple M4 Max warm `Session` allocation run on `3fac97ac`,
`spec.txt`, `tables_64k`, `lists_quotes_64k`, and `crlf_64k` performed
zero heap allocations.

### 2026-12-23 — historical pre-rebase multi-core scaling (`zmark-parallel`, decision 0100) and PMU counters

Measured on the pre-rebase `e3358469` candidate against the pre-rebase
`59361676` 1-thread `simd` baseline and against `e3358469`'s own
1-thread optimized path (`P2c 1T`), using direction-balanced sweeps
that asserted byte-for-byte HTML parity against serial
`Session::to_html` at every tested worker count before timing.
`batch_410_docs` returns one `Vec<String>` per batch; single-document
entries report peak `to_html` (`String`) / `to_html_chunks` (ordered
shards without final concatenation). Ratios against `59361676` combine
single-thread algorithmic changes with parallel execution and are shown
separately from pure thread scaling against `e3358469` 1T.

| machine (ISA, swept workers) | `batch_410_docs` (CM / GFM) | `doc_4m` (CM / GFM) | `tables_1m` GFM | `prose_1m` (CM / GFM) |
| --- | --- | --- | --- | --- |
| Apple M4 Max (NEON, 1–12 workers) | 4.08 GiB/s (6.21x vs opt 1T, 9.60x vs old 1T) / 4.10 GiB/s (6.61x, 10.88x) | 3.69 / 4.10 GiB/s (5.43x, 8.37x) / 3.37 / 3.61 GiB/s (5.33x, 8.55x) | 3.15 / 3.52 GiB/s (5.80x vs opt 1T, 38.00x vs old 1T) | 10.33 / 12.42 GiB/s / 8.32 / 9.43 GiB/s |
| AMD Ryzen 7 5800X3D (AVX2, 1–8 pinned physical cores; 16 SMT tested separately) | 2.25 GiB/s (5.70x, 8.43x) / 2.06 GiB/s (5.49x, 8.87x) | 1.86 / 2.15 GiB/s (4.45x, 6.60x) / 1.78 / 2.08 GiB/s (4.46x, 7.12x) | 1.58 / 2.39 GiB/s (3.90x vs opt 1T, 31.21x vs old 1T) | 6.89 / 8.69 GiB/s / 6.53 / 8.73 GiB/s |
| Intel Core i5-12500T (AVX2, 1–5 workers on 5 permitted cores) | 1.42 GiB/s (4.56x, 6.47x) / 1.02 GiB/s (3.43x, 5.32x) | 0.83 / 0.91 GiB/s (2.38x, 3.52x) / 0.66 / 0.76 GiB/s (2.06x, 3.34x) | 0.82 / 0.97 GiB/s (2.26x vs opt 1T, 34.94x vs old 1T) | 4.41 / 6.54 GiB/s / 3.73 / 5.25 GiB/s |
| Intel Core i7-4785T (AVX2, 4C/8T, 1–8 workers) | 0.59 GiB/s (2.68x, 4.09x) / 0.50 GiB/s (2.41x, 4.01x) | 0.55 / 0.48 GiB/s (2.55x, 3.86x) / 0.48 / 0.46 GiB/s (2.18x, 3.95x) | 0.59 / 0.67 GiB/s (2.61x vs opt 1T, 42.17x vs old 1T) | 2.50 / 3.13 GiB/s / 2.22 / 2.84 GiB/s |

Notes: on the Apple M4 Max, recorded 6T→7T ratios varied by workload
(0.96x on GFM `prose_1m` and 1.01x on CommonMark `prose_1m`, up to
1.14x–1.16x on `doc_4m` and `batch_410_docs`). On the AMD Ryzen 7
5800X3D, running 16 SMT threads regressed throughput to 0.31x–0.69x of
8 pinned physical cores, which is why `PoolConfig::batch()` targets
physical cores.

Bare-metal Linux `perf stat` hardware counters on the AMD Ryzen 7
5800X3D (8 pinned physical cores, comparing 1T `59361676` `simd`
against 1T and 8T `e3358469` `simd+native-gfm+stage1+parallel`; the
rightmost column is 8T instructions relative to optimized `e3358469`
1T):

| workload (flavor, iters) | 1T instructions (vs `59361676`) | 1T branch-misses | 1T L1d load-misses | 1T cache-misses | 8T insn vs opt 1T |
| --- | --- | --- | --- | --- | --- |
| `tables_1m` (GFM, 80) | -85.3% (25.67B → 3.76B, IPC 3.32 → 4.04) | -85.2% | -91.3% | -90.0% | +2.2% |
| `doc_4m` (GFM, 25) | -34.9% (6.07B → 3.95B) | -23.1% | -40.7% | -41.9% | +3.2% |
| `note_1m` (GFM, 80) | -41.6% (3.66B → 2.13B) | -32.3% | -43.0% | -54.0% | +36.1% |
| `spec_205k` (CM, 200) | -35.5% (2.16B → 1.39B) | -12.0% | -25.8% | -33.2% | +18.1% |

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
| decisions 0099–0101 + hardening | 1,034,903 | 436,470 |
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
| decisions 0099–0101 + hardening |   450,844 | 194,730 |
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
Decisions 0099 to 0101 are gated out on WebAssembly; hardening and
code-size compaction alongside them move the checked-in full module to
1,034,903 raw bytes and 436,470 named-file gzipped bytes (-15,967 raw /
-4,765 stdin-gzipped vs `e32644d9`), and the HTML module to 450,844 raw
bytes and 194,730 named-file gzipped bytes (-1,012 raw / -1,330
stdin-gzipped, both well under budget).

Packing the entity table into two strings and building the JSON and
mdast exports without `serde` took the module to 992,633 raw / 414,440
gzip, about 41 KB raw under M20. The in-place update in every
binding, with the change tracking behind it, took back about 19 KB,
and exact JSON numbers (a `Number` holding an `i64` or a `u64`
instead of an `i128`) gave about 3 KB of that back again.
