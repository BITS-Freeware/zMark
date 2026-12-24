# Testing Results

What the long checks found, release by release, newest first. `TESTING.md`
says what each check is and how to run it; this file is its record, and an
entry stays as it was written. File names, line numbers, and counts are those
of the day of the run.

## Mutation Testing

### 2026-12-23: every crate, before 1.0.0

The Deep checks workflow ran every Rust crate's mutants three times, each run after the changes the one before led to:

| Run | Crates | Mutants tried | Missed |
| --- | --- | --- | --- |
| First | all | 8,448 | 1,234 |
| Second | all | 9,766 | 802 |
| Third | those changed since: core, writer, incremental, and part of the loader | 6,425 | 424 |

The second run tries more because the core's three searched files also ran with the `simd` feature, and mutants of code that differs only there are in both counts. In the third run, 5,489 were caught, 267 did not compile, 238 ran past the time limit, and 7 past the limit on memory; a mutant missed with one set of features and caught with another counts as missed here.

After the third run the misses were settled one at a time. 390 mutants the runs missed are still in the code, and each has its verdict in `docs/testing/mutation-survivors-1.0.0.json`: 339 are equivalent, 49 are killed by tests written since, one only takes more time, and one runs without end. That file replaces the killable ones of 0.1.0 and M20. The other misses are caught by tests written between the runs, or went with the code they were in: branches, state, and helpers that decided nothing.

What the misses led to, beyond tests:

- **Bugs.** A loaded extension's attribute values had their character references decoded twice, and a quotation mark written as one ended its value. The mdast export cost the cube of a nested list's depth before lines of quote marks. Empty list items, converted paragraphs, and blocks opened behind a prefix started at the wrong byte. The writer and `check` did not end a line at a lone carriage return.
- **Methods that found the most.** Writing a rule down a second time, straight from the specification, and comparing the two on every short text over a small alphabet; and comparing two ways of asking the same question, such as a quoted document against the same document unquoted.
- **A test that passed by luck.** Documents parsed on several threads caught a shared component instance only when the threads happened to meet. A document parsed inside another's parse hook now shows it every time.

### 2026-12-06: the renderer, `zmark-ext`, and `zmark-incremental` (M20)

M20 extended the runs to `basic_html.rs` (again, after the adopter
hooks rewrote much of it), every source file of `zmark-ext` and
`zmark-incremental`'s `lib.rs`, one file per run, under the same
policy. A file in `zmark-core` runs against the tests of `zmark-core`
and `zmark-ext`; a file in `zmark-ext` against `zmark-ext`'s; the
incremental crate against its own. Each run skips the wall-clock
scaling tests (`--skip scale_linearly --skip scales_linearly --skip
costs_the_same`), whose catches do not count:

```sh
cargo mutants --jobs 2 --timeout 60 --minimum-test-timeout 20 \
    --file crates/zmark-ext/src/tables.rs --test-package zmark-ext \
    --output mutants-out/tables \
    -- -- --skip scale_linearly --skip scales_linearly --skip costs_the_same
```

Results (2026-12-06; `autolink.rs` was run again after decision 0067
rewrote its email pass):

| File | Mutants | Caught | Missed | Unviable | Timeouts |
| --- | --- | --- | --- | --- | --- |
| `zmark-core` `basic_html.rs` | 165 | 149 | 6 | 8 | 2 |
| `autolink.rs` | 394 | 334 | 25 | 5 | 30 |
| `deflists.rs` | 61 | 56 | 2 | 3 | 0 |
| `footnotes.rs` | 156 | 137 | 9 | 8 | 2 |
| `front_matter.rs` | 18 | 14 | 0 | 4 | 0 |
| `heading_identifiers.rs` | 30 | 27 | 1 | 2 | 0 |
| `highlight.rs` | 15 | 13 | 0 | 2 | 0 |
| `lib.rs` | 46 | 30 | 0 | 16 | 0 |
| `math.rs` | 24 | 22 | 0 | 2 | 0 |
| `slug_table.rs` | 10 | 9 | 1 | 0 | 0 |
| `slugger.rs` | 11 | 11 | 0 | 0 | 0 |
| `smart_typography.rs` | 53 | 48 | 4 | 1 | 0 |
| `tables.rs` | 195 | 160 | 12 | 6 | 17 |
| `tagfilter.rs` | 31 | 29 | 1 | 1 | 0 |
| `tasklist.rs` | 75 | 68 | 2 | 1 | 4 |
| `wiki_links.rs` | 15 | 13 | 0 | 2 | 0 |
| `zmark-incremental` `lib.rs` | 284 | 231 | 25 | 11 | 17 |
| **Total** | **1583** | **1351** | **88** | **72** | **72** |

That is 93.9% of the mutants that compiled and finished (1351 of
1439). Every one of the 160 survivors has its own verdict and
rationale in `docs/testing/mutation-survivors-M20.json`:

- **19 killed** by tests written after the run, each confirmed by a
  targeted run against its mutants. They live in the `mutants_*.rs`
  files, `footnote_nesting.rs`, `email_runs.rs` and the incremental
  crate's `extensions.rs` and `windows.rs`, with `// kills:` comments.
- **1 fixed.** The survivor at `basic_html.rs` 493:13 showed that a
  hook declining a list item an extension had moved out of its list
  changed how the item rendered. A second survivor, in smart
  typography's check for its own replacements, led to a bug in
  autolink's email pass, which merged the text nodes smart typography
  looks for inside math (decision 0067). Both have regression tests.
- **67 equivalent**, mostly bounds that the values reaching them never
  test (a block's start is always inside the source; a table row never
  ends in a line feed), capacity hints, window-end choices in the
  incremental planner that change only how much is reparsed, and
  merges of a single node.
- **1 killable**: `zmark-incremental` 452:22 stops counting window
  attempts, so a long edit reparses quadratically with the same
  output. `tests/pathological.rs` catches it in 30 seconds against
  0.3, but timing catches do not count.
- **72 hangs**, decision 0040's class: each stops a scan position from
  advancing.

### 2026-11-22: five core files (0.1.0)

`cargo-mutants` 27.1.0 over `inline/mod.rs`, `parser/mod.rs`,
`parser/leaf.rs`, `extension.rs`, and `basic_html.rs`, with the tests of
`zmark-core` and `zmark-ext` against each mutant, at the 0.1.0 content with
the proptest seed pinned (decision 0041):

| Mutants | Caught | Missed | Unviable | Score (viable) |
| --- | --- | --- | --- | --- |
| 2308 | 1991 | 247 | 70 | **88.96%** (1991 of 2238) |

Per file: `inline/mod.rs` 124 missed, `parser/mod.rs` 76,
`parser/leaf.rs` 33, `extension.rs` 12, `basic_html.rs` 2. Zero
timeouts: the parser-loop hang class that earlier runs excluded by name
(now-retired `.cargo/mutants.toml` excludes) completes in seconds after
the M4 performance work, so the score needs no hang-class footnote.
"Unviable" mutants do not compile and test nothing.

The 247 survivors, explained:

- **137 have an individual verdict** from per-mutant analysis (80
  KILLABLE — a test could distinguish them, with 32 concrete kill-test
  candidates drafted; 57 EQUIVALENT — behaviorally identical on every
  reachable input, each with a dataflow rationale in its record). The
  full per-mutant verdicts and candidates are checked in at
  `docs/testing/mutation-survivors-0.1.0.json`.
- **The remaining 110 are explained by mutation class**, which the run
  data supports directly: 69 arithmetic-op swaps, 61 comparison-op
  swaps, 50 compound-assign swaps, 17 boolean-op swaps, 8 match-guard
  swaps, 5 negation deletions, 3 bitwise/other. The dominant patterns,
  confirmed by the individually triaged samples of each class: scanner
  position/accumulator arithmetic absorbed by the loop that re-derives
  the position from the mutated one (no output difference), boundary
  comparisons on caps no test fixture reaches (off-by-one at limits
  like a 63-character email label or a 32-character scheme), and
  guard/flag writes whose values nothing downstream reads.
- **`extension.rs`'s 12 are all default-trait-method no-ops**: they
  stub a hook (`inline_trigger`, `render_override`, …) that a host
  which never registers that hook never calls; the hook contract
  itself is pinned by `crates/zmark-ext/tests/mutants_extension.rs`
  probe extensions for the hooks hosts do use.

Known non-kills worth naming: `widen_container_spans` `392:28` is
KILLABLE but was once "caught" only by a wall-clock scaling test
(`tests/pathological.rs`), which run data showed is not reproducible at
the same tree — timing catches do not count as kills (decision 0040).
`DelimList::push` `115:13`/`114:13`-style field-deletion mutants are
absorbed by struct-update syntax that re-supplies the field.

## Hour-Long Fuzzing

### 2026-12-23: before 1.0.0

An hour for each target on four cores, with the inputs tried:

| Target | Inputs |
| --- | --- |
| `simd_scan` | 224.0 million |
| `parse_manifest` | 126.0 million |
| `load_component` | 23.3 million |
| `load_package` | 13.2 million |
| `safe_preset` | 11.4 million |
| `parse_with_extension` | 7.8 million |
| `parse_document` | 3.5 million |
| `round_trip` | 2.9 million |
| `edit_sequence` | 1.9 million |
| `exports` | 1.6 million |
| `host_boundary` | 1.2 million |
| `to_html` | 0.9 million |

The final hour of each found nothing. On the way, `round_trip` and `edit_sequence` each stopped on an input: a document the writer did not write back the same, and an update that did not match a full parse. Both are fixed, have regression tests, and ran their hour again, as `edit_sequence` did once more after the update's last change.

### Earlier runs

- M20 (2026-12-06), the five new targets, one hour each with
  `-max_len=4096`, each finishing with no crash, hang, slow input or
  out-of-memory:
  - `edit_sequence`: 578,819 executions.
  - `safe_preset`: 3,869,314 executions.
  - `load_package`: 4,363,148 executions.
  - `host_boundary`: 928,487 executions. The first hour ran only
    72,239, because two 47-byte inputs took 15 and 20 seconds each: a
    host's block-start count of `u32::MAX` was walked one step at a
    time past the end of the line. Counts now stop at the line's end
    (regression test in `extension_boundaries.rs`), and the rerun
    hour is the one recorded.
  - `exports`: 656,869 executions. The first hour crashed after 18
    minutes on a wiki link in the text a table keeps in front of its
    header, which had no source map (fixed, regression tests in
    `spans.rs` and `untrusted_spans.rs`). The second stopped on the
    harness itself: `serde_json`'s reader refuses JSON nested past
    128 levels, which a few kilobytes of block quotes exceed, so the
    target now reads back with the limit off and a growing stack.
    The third hour is the one recorded.

  `edit_sequence`, `safe_preset` and `load_package` ran on the code
  before the count fix, which only stops a walk at the end of its
  line; the two reruns ran on the final parser.

  The adopter hooks (decision 0061) then added fields to the C vtable,
  which `host_boundary` did not mirror, so CI's three-minute run found
  the engine reading past the target's shorter struct. The target now
  mirrors every field, fuzzes `render_kind`, `begin_render`,
  `document_suffix` and the front matter delimiter, and checks each
  copied struct's size against `zmark_ffi`'s at compile time. Its
  first hour on the new hooks crashed within seconds: a node decision
  reached `emit_node` with a count ending inside a character, and the
  next text scan panicked slicing there (fixed for every trigger count,
  regression test in `extension_boundaries.rs`). The rerun hour ran
  718,293 executions with no finding.

  The final fixes (decision 0067's email pass and the renderer's path
  for a misplaced list item) touch what four of the targets cover, so
  those four ran another hour together on the final code, four cores
  shared, with no finding: `edit_sequence` 507,944 executions,
  `exports` 364,113, `safe_preset` 2,146,439 and `host_boundary`
  554,511.

- M16 (2026-12-01): `round_trip` (the writer's round trip, every
  built-in, the GFM set or none): 1 hour, 875,499 executions, 0
  crashes, 0 hangs, 0 OOMs, on the final code. Earlier runs found four
  bugs, each fixed with a regression test: a list item span past the
  end of the input after a tab, a code span of spaces and a line
  ending rendered two spaces short of cmark, a multi-line definition
  label written over two lines, and a nested emphasis marker chosen
  from the wrong neighbor.

- 2026-11-13: `to_html` (full pipeline): 1 hour, 8.27M executions, 0 crashes, 0
  hangs, 0 OOMs. One real panic found in an earlier run (title
  post-processing slicing past a one-byte quoted title) fixed and made a
  regression test.
- 2026-11-13: `parse_document` (parser only): 1 hour, 11.67M executions, 0 crashes,
  0 hangs, 0 OOMs.
- Corpora after `cargo fuzz cmin`: 9,334 files (`to_html`), 8,919 files
  (`parse_document`), from ~35k raw files per target.
- Seed subset committed: 490 files (`to_html`), 472 files
  (`parse_document`), one per coverage edge; all 962 pass the
  differential test.

## Past the Suites

### 2026-12-24: other engines' inputs, every short document, real documents, and Miri

Run on main at `6b95a2c` with the fixes of decisions 0096 and 0028 as amended, by tools kept outside the repository: they link pulldown-cmark 0.13.6, comrak 1.4.0, markdown-rs 1.0.0, cmark 0.31.2, and cmark-gfm 0.29.0.gfm.13 beside zMark. Where zMark differed from a reference, commonmark.js 0.31.2 and micromark judged a question of the core rules, and `tools/cmark-gfm/triage.py` named a difference from cmark-gfm.

What the runs found, all fixed: a link around a link after a bracket, a code block's language that ended at a space or tab only, one-call HTML that missed a text mark written as a character reference, and a writer that wrote an escaped email address two ways (decision 0096, amended). Every other difference below is on a list of known differences, or is one where commonmark.js agrees with zMark and cmark does not.

**zMark against itself.** One-call HTML, a session's HTML, the tree's HTML, the writer's output written twice, and an incremental update from each prefix and each suffix must agree:

| Inputs | Documents | Findings |
| --- | --- | --- |
| Other engines' test inputs, in CommonMark, GFM, GFM with footnotes, and every built-in extension | 14,142, four ways | 0 |
| Project descriptions from the Python package index, the same four ways | 5,095, four ways | 0 |
| Every document of up to six pieces over nine alphabets (five for the bare-link alphabet) | 15.4 million | 0 |

Before the fixes, the first row found the one-call and writer faults.

**Other engines' test inputs.** 14,142 distinct inputs from the test suites of 18 engines (cmark, cmark-gfm, commonmark.js, commonmark-hs, commonmark-java, commonmarker, comrak, goldmark, league/commonmark, Markdig, markdown-it, markdown-rs, marked, md4c, mdast-util-from-markdown, micromark, pulldown-cmark, and Redcarpet; two of them held no input that another did not). Inputs only: what each engine expects is not used.

| Compared with | zMark differs | commonmark.js agrees with zMark | Known difference |
| --- | --- | --- | --- |
| cmark 0.31.2 | 89 | 65 | 24: an emptied dangerous URL (decision 0010), `---` after definitions (decision 0071) |
| pulldown-cmark, comrak, and markdown-rs where the three agree | 25 | 4 | 21: the same two |
| cmark-gfm | 208 | 156 | 52: the groups of `tests/cmark-gfm/differences.json`, and the same two |
| cmark-gfm with footnotes | 231 | 157 | 74: the same, and an empty footnote (decision 0018) |

**Real documents.** The Markdown descriptions of 5,095 of the most downloaded Python packages, none in any corpus here:

| Compared with | zMark differs | commonmark.js agrees with zMark | Known difference |
| --- | --- | --- | --- |
| cmark 0.31.2 | 5 | 5 | 0 |
| pulldown-cmark, comrak, and markdown-rs where the three agree | 0 | | |
| cmark-gfm | 17 | 8 | 9: a tag alone on a lazy line, code spans after an unmatched run, a strong in a strong, an empty title, a fence indented by a tab |
| comrak and markdown-rs where the two agree, with GFM | 4 | 2 | 2: a tag alone on a lazy line, where both end the list item |

**Every short document.** Every document of up to the given number of pieces, against the reference, and against the other engines where they agree with each other. `␠` is a space, `⏎` a line feed, `␍` a carriage return, `⇥` a tab:

| Alphabet | Pieces | Reference | Up to | Documents, millions | Differ | Others, up to | Documents, millions | zMark alone |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Strikethrough | `~` `a` `␠` `⏎` `*` `_` `\` `` ` `` `[` `]` | cmark-gfm | 8 | 111.1 | 5,016 | 7 | 11.1 | 0 |
| Email addresses | `a` `.` `@` `-` `_` `+` `&#64;` `\` `␠` `⏎` `*` `~` | cmark-gfm | 6 | 3.3 | 70 | 6 | 3.3 | 2,596 |
| Bare links | `www.` `http://` `a` `.` `@` `<` `>` `(` `)` `&` `;` `~` `_` `-` `␠` `/` | cmark-gfm | 6 | 17.9 | 25 | 6 | 17.9 | 8,602 |
| Tables | `\|` `-` `:` `a` `␠` `⏎` `\` `` ` `` `>` `*` | cmark-gfm | 7 | 11.1 | 3,111 | 7 | 11.1 | 87 |
| Footnotes | `[^` `]` `:` `a` `␠` `⏎` `[` `^` `1` `␠␠␠␠` `>` `-` | cmark-gfm | 6 | 3.3 | 20,482 | 6 | 3.3 | 0 |
| Emphasis and links | `*` `_` `a` `␠` `⏎` `` ` `` `[` `]` `(` `)` `!` `\` | cmark | 7 | 39.1 | 276 | 6 | 3.3 | 1 |
| Quotes and lists | `>` `-` `1.` `␠` `⏎` `a` `⇥` `#` `+` `2.` | cmark | 8 | 111.1 | 9,268 | 7 | 11.1 | 0 |
| Task lists | `-` `␠` `[` `]` `x` `X` `⏎` `a` `1.` `>` `⇥` | cmark-gfm | 7 | 21.4 | 368 | 6 | 1.9 | 0 |
| Bare links, schemes | `www.` `https://` `a` `.` `@` `+` `:` `?` `!` `'` `"` `*` `mailto:` `xmpp:` `&amp;` `⏎` | cmark-gfm | 6 | 17.9 | 70 | 5 | 1.1 | 0 |
| Definitions | `[` `]` `:` `a` `␠` `⏎` `"` `(` `)` `<` `>` `\` | cmark | 7 | 39.1 | 4,440 | 6 | 3.3 | 0 |
| Fences and headings | `` ` `` `~` `=` `-` `#` `␠` `⏎` `a` `*` `_` | cmark | 8 | 111.1 | 1,576 | 7 | 11.1 | 26 |
| Raw HTML | `<div>` `</div>` `<pre>` `</pre>` `<!--` `-->` `<?` `?>` `<a>` `</a>` `⏎` `␠` `a` `>` `-` `*` | cmark | 6 | 17.9 | 35,170 | 5 | 1.1 | 58 |
| Tabs | `⇥` `␠` `␠␠` `-` `>` `a` `⏎` `1.` | cmark | 8 | 19.2 | 7,352 | 7 | 2.4 | 0 |
| Line endings | `␍` `⏎` `a` `-` `>` `␠` `` ` `` `#` `\` | cmark | 8 | 48.4 | 47,535 | 7 | 5.4 | 12 |
| Character references | `&` `#` `x` `1` `;` `a` `\` `⏎` `amp` `0` `X` `` ` `` `<` `>` | cmark | 7 | 113.5 | 1 | 6 | 8.1 | 0 |
| Tables, escapes and tabs | `\|` `-` `:` `a` `␠` `⏎` `\\` `` ` `` `⇥` `[` | cmark-gfm | 7 | 11.1 | 231 | 6 | 1.1 | 100 |

793 million comparisons. The documents that differ were sorted by their pair of outputs, one of each kind. Every kind that differs from cmark is one where commonmark.js agrees with zMark: the line endings, raw HTML, quotes, and tabs are decisions 0065, 0066, and 0096 many times over. Every kind that differs from cmark-gfm involves no extension and has commonmark.js on zMark's side, but for 511: 490 in the emphasis-search group, 20 in email-restart, and 1 lazy line after a hard break. Where zMark stands alone against comrak and markdown-rs, or against those two and pulldown-cmark, cmark-gfm or commonmark.js agrees with zMark every time.

**Cost against length.** Every pattern of up to three pieces, and every pair with one piece on one side and up to two on the other as `open` × n then `close` × n, repeated to 16 KiB and to 64 KiB with every built-in extension: 16,452 patterns over three alphabets (inline marks, block marks, and the extensions' marks), each timed through one-call HTML, the writer, the mdast export, and an incremental update of one byte typed in the middle. None costs more than in proportion to its length: the largest ratios were measured again with more runs and at sizes up to 1 MiB, and stayed near 4 for each step of 4.

**Miri.** The suites of the C interface and its safe wrapper (`ffi.rs`, `c_host.rs`, `update.rs`, `shared_options.rs`, `outputs.rs`, `safe.rs`, `host_extension.rs`, `host_decisions.rs`) ran under Miri for the first time: two violations of the Stacked Borrows rules, both fixed (decision 0028, amended), and none after. CI runs them now.

## Line Coverage

### 2026-12-23: before 1.0.0

Lines reached, with every feature on:

| Crate | Lines | Reached |
| --- | --- | --- |
| `zmark-core` | 8,635 | 97.97% |
| `zmark-ext` | 2,847 | 96.73% |
| `zmark-ext-loader` | 3,414 | 92.59% |
| `zmark-highlight` | 63 | 92.06% |
| `zmark-incremental` | 978 | 98.06% |
| `zmark-json` | 231 | 99.13% |
| `zmark-mdast` | 1,437 | 98.12% |
| `zmark-simd` | 132 | 100.00% |
| `zmark-writer` | 2,217 | 93.91% |

### 2026-11-23: every feature, after M9

Since the release, the M9 work closed the ext coverage gaps and the
measurement moved to `--all-features` (decision 0042): the loader's
tier-2 sandbox is the security-critical tier, and a measurement that
compiled it out reported 0% there — invisible, not tested. With the
feature on, the sandbox suites (`sandbox.rs`, `adapter.rs`,
`hostile.rs`) run inside the same report.

Post-M9 numbers (2026-11-23, all-features): `zmark-core` **96.35%**,
`zmark-ext` **92.51%** (gate: 90%), `zmark-ext-loader` **91.76%**
(`sandbox.rs` 89.5%, `adapter.rs` 83.9%, `package.rs` 97.1%),
`zmark-json` 94.78%, `zmark-mdast` 88.31%, `zmark-writer` 91.21%.
The gate in `tools/check_coverage.py` now enforces core/HTML ≥ 95% and
`zmark-ext` ≥ 90%. The line-percent denominators llvm-cov reports
include comment, blank and brace lines, so a file whose only zero-hit
lines are structural can show a lower percent than its executed code:
`front_matter.rs` reads 64.9% while every one of its zero-hit lines is
a brace, a blank line or a doc comment — the executable code is fully
exercised.

### 2026-11-22: 0.1.0

`zmark-core` **96.35%** (190 of 5211
lines missed; the weakest file, `parser/textmap.rs`, sits at 82.46%).
`zmark-html` is a documentation shell with no instrumentable lines —
the HTML renderer lives in `zmark-core::basic_html` (96.21%
covered).
