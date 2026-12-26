# Testing

zMark is meant to be reliable on any input, so testing is part of the design and not a step at the end. This file says what each check proves, where it lives, and how to run it. Change it in the commit that adds, changes, or moves a check. What the long checks found in each release is in [docs/testing/results.md](docs/testing/results.md).

## The Rules

1. **Every behavior has a test.** A rule from a specification has its example; a rule zMark decides for itself has a test and a decision record.
2. **Every bug gets a regression test before it is fixed**, with a comment that says what it caught. A document that rendered wrong goes into `crates/zmark-core/tests/regressions/` as a `.md` file and its expected `.html`.
3. **Counts never go down.** The specification pass counts, the instruction counts, and line coverage are checked against recorded limits.
4. **Local and CI are the same.** `scripts/check.sh` runs what CI runs, and a change is pushed after it passes there.
5. **No test is skipped to get green.** A failing test is fixed, or a decision record changes the behavior it checks. A test that cannot run on a machine says so, and CI makes the reference comparisons' skip a failure.
6. **A list of known differences holds both ways.** A difference that is not listed fails, and so does a listed one that is gone.

## Running the Checks

```sh
scripts/check.sh                         # everything CI runs on this platform
cargo test --workspace --all-features    # the Rust tests alone, native fast paths on
cargo test -p zmark-core -p zmark-ext    # the same crates as a default build has them
cargo test -p zmark-core --test spec     # one suite
```

`check.sh` names each tool it needs and how to install it. Some checks run only where they can: the Swift binding on macOS, the Playwright browsers on Linux. Other CI jobs run beside it:

| Job | What it runs |
| --- | --- |
| Line coverage gate | [Coverage](#coverage) |
| Instruction-count gate | [Speed](#speed) |
| Miri | `zmark-simd`'s tests on x86-64 (SSE2, SSSE3, and AVX2) and AArch64 (NEON), and the tests of the C interface and its safe wrapper in `crates/zmark-ffi/tests/`, for undefined behavior |
| MSRV check | The libraries build with the oldest supported Rust |
| Rust API semver | [Stability promises](#stability-promises) |
| Fuzz | [Fuzzing](#fuzzing), three minutes for each target |
| Release | The crates, wheels, npm package, C libraries, and Swift XCFramework, built and used as a user would |
| Deep checks | [Mutation testing](#mutation-testing) and an hour of fuzzing for each target, started by hand |

## The Suites

Every test file opens with a comment that says what it proves. The tables name the suites to know; the rest of a crate's `tests/` pins one construct or one rule each.

### Conformance

| Suite | What it proves | Where |
| --- | --- | --- |
| CommonMark | All 652 examples of the 0.31.2 specification, byte for byte | `spec/spec.txt`, run by `crates/zmark-core/tests/spec.rs` |
| Extension specifications | Each built-in extension's own examples, the GFM specification's among them, and plain Markdown unchanged beside them | `crates/zmark-ext/spec/`, run by `crates/zmark-ext/tests/spec.rs` |
| Raw HTML policies | `escape` and `omit` on every specification example that holds raw HTML; no raw tag survives either on generated input; the nesting and size limits | `spec/raw_html/`, run by `crates/zmark-core/tests/raw_html.rs`; `crates/zmark-ext/tests/raw_html_policy.rs` with extensions |
| Inline grammar | Raw HTML, autolinks, inline links, definitions, and labels agree with the specification's grammar, written a second time as patterns, on every short string over a small alphabet (decision 0096) | `crates/zmark-core/tests/inline_grammar.rs` |
| Delimiter pairs | Emphasis, an extension's runs, and quotes pair as the rules, written a second time in the plainest way, say they do, on every short text over small alphabets | `crates/zmark-core/tests/delimiter_pairs.rs` |
| Bracket pairs | Links and images form where the specification's "look for link or image" procedure, written a second time, says they do, on every text of up to eight pieces of brackets, `!`, a destination, and a letter: no link holds a link (decision 0096) | `crates/zmark-core/tests/bracket_pairs.rs` |
| Extension format | An extension's `spec.md` renders the same whichever kind of extension implements it, and a manifest is accepted or refused as recorded | `conformance/`, run by `conformance/run.sh` |

### Agreement With Other Implementations

| Suite | Compared with | Where |
| --- | --- | --- |
| cmark | cmark 0.31.2's HTML, on generated documents and every fuzz seed, and its safe mode for the `omit` policy | `crates/zmark-core/tests/differential.rs` |
| cmark-gfm | cmark-gfm's HTML with the GFM extensions | `crates/zmark-ext/tests/cmark_gfm.rs` over `tests/cmark-gfm/` |
| micromark | micromark's HTML, plain and with its extensions | `crates/zmark-ext/tests/micromark.rs` |
| remark | The mdast tree, node for node with its positions | `crates/zmark-mdast/tests/mdast_fixtures.rs` |
| github-slugger | The slugs of headings | `crates/zmark-ext/tests/slugger_oracle.rs` |

[Reference comparisons](#reference-comparisons) says how each is made, and [Known Differences](#known-differences) counts what is listed.

Before 1.0.0 the same comparisons ran once on far more input than the suites hold, with tools outside the repository that link five other engines: the inputs of other engines' test suites, every short document over small alphabets, and real documents. `docs/testing/results.md` has what they were and what they found.

### Hostile Input

| Suite | What it proves | Where |
| --- | --- | --- |
| Properties | On generated input: no panic, well-formed HTML, the same output each time, spans inside the source, and one-call HTML equal to the tree's | `crates/zmark-core/tests/properties.rs`, `crates/zmark-ext/tests/one_call_gfm.rs`, `crates/zmark-incremental/tests/properties.rs` |
| Pathological input | Time grows with the input and not with its square, and the documented limits hold. `crates/zmark-testing` has the check that work is linear, which measures again on a busy machine before it fails | `pathological.rs` in `zmark-core`, `zmark-ext`, `zmark-incremental`, and `zmark-writer`; `crates/zmark-mdast/tests/scaling.rs` |
| Hostile hooks | An extension that answers every hook from random bytes cannot make the engine panic or a span leave the source, and what its hooks repeat stays bounded (decision 0094) | `crates/zmark-core/tests/hostile_hooks.rs`, `crates/zmark-core/tests/hook_bounds.rs` |
| Extension sandbox | A hostile component is stopped by the limits of a call, of a component, and of a document (decision 0095) | `crates/zmark-ext-loader/tests/sandbox.rs`, `crates/zmark-ext-loader/src/tests/hostile.rs` |
| Fuzzing | No crash, hang, or broken promise on mutated input | `fuzz/`; see [Fuzzing](#fuzzing) |

### The Engine's Own Promises

| Suite | What it proves | Where |
| --- | --- | --- |
| Regressions | Bugs that were fixed stay fixed | `crates/zmark-core/tests/regressions.rs` over `crates/zmark-core/tests/regressions/` |
| One-call HTML | The one-call path gives the tree path's HTML byte for byte, through one reused session, with and without GFM (decisions 0088 and 0089) | `crates/zmark-core/tests/one_call_html.rs`, `crates/zmark-ext/tests/one_call_gfm.rs` |
| Quoted places | A document put in a block quote has the same nodes, each at its place moved by the quote's marks | `crates/zmark-ext/tests/quoted_spans.rs` |
| Block start hooks | What a hook is told about its line, which hooks are asked and in what order, and where the blocks it makes sit in the source | `crates/zmark-core/tests/block_start_hooks.rs` |
| Extension answers | Every answer an extension may give does to the document what the format says, the same from a component and from a host | `crates/zmark-ext-loader/src/tests/adapter.rs` over `crates/zmark-ext-loader/tests/fixtures/scripted.wat`; `crates/zmark-ffi/tests/host_decisions.rs` |
| Shared options | Documents handled with one set of options on several threads, or inside one another's hooks, get what they get alone (decision 0093) | `crates/zmark-core/tests/run_instances.rs`; `shared_options.rs` in `zmark-ext` and `zmark-ffi` |
| Incremental updates | An update gives the full parse's document and reparses no more than it must | `crates/zmark-incremental/tests/`; see [Incremental updates](#incremental-updates) |
| CommonMark writer | A written document reads back as the same document, and what is written is normalized | `crates/zmark-writer/tests/`; see [The CommonMark writer](#the-commonmark-writer) |
| JSON tree | Every tree validates against the published schema, and the streamed text equals the tree's | `crates/zmark-json/tests/` |
| Highlighting | Scopes become classes, and a highlighter that declines, fails, or meets a block over its budget leaves plain code (decisions 0043 and 0060) | `crates/zmark-highlight/tests/`, `crates/zmark-core/tests/highlight_budget.rs` |
| Vector searches | `zmark-simd` gives the byte-at-a-time answer across SSE2, SSSE3, AVX2, NEON, and `wasm32` `simd128` for searches, 64-byte Stage-1 classifiers, and fused HTML escaping (decisions 0087, 0100, 0103, and 0104) | `crates/zmark-simd/tests/agree.rs`, `crates/zmark-simd/tests/escape.rs`, `tools/wasm-simd-cliff/run.mjs` |
| Stage-1 block tape | The opt-in arena-free block tape and native GFM path match `parse_with` and `render_with` byte for byte across tile sizes, raw-HTML policies, delegated-token spoof rejection, and deep nesting (decisions 0099 and 0100) | `crates/zmark-core/tests/stage1_tape.rs`, `crates/zmark-ext/tests/one_call_gfm.rs` |
| Parallel rendering | `zmark-parallel` matches independent tree rendering (`parse_with` and `render_with`) across thread counts, forced chunk cuts, and reference-budget replay (`parity.rs`, `forced_cuts.rs`), and tests panic recovery and re-entrancy against serial one-call rendering (`lifecycle.rs`, decision 0101) | `crates/zmark-parallel/tests/parity.rs`, `crates/zmark-parallel/tests/forced_cuts.rs`, `crates/zmark-parallel/tests/lifecycle.rs` |

### Bindings

| Suite | What it proves | Where |
| --- | --- | --- |
| Cross-binding | JavaScript, Swift, and Python give the core's output byte for byte, in all four formats; Rust, C, JavaScript, Python, and Swift match byte for byte across multi-edit `IncrementalDoc` sequences (UTF-8/UTF-16, splices, lazy viewport, snapshot/restore, and rollback) | `tools/cross_binding.py` over `tests/bindings/cases.jsonl`; `tools/cross_incremental.py` over `tests/bindings/incremental_cases.jsonl` |
| Parity | Every C entry point has a counterpart in every binding, or a stated reason it needs none | `tools/parity.py`, which writes `docs/bindings.md` |
| C ABI | The header matches the Rust source, and a C program gets the documented contract, including allocation-header and out-slot soundness checked under Miri | `crates/zmark-ffi/c-tests/`, `crates/zmark-ffi/tests/`, `crates/zmark-ffi/tests/soundness.rs` |
| WebAssembly | The contract in every JavaScript runtime, current glue, size and SIMD opcode budgets, exact `WebAssembly.Memory` page-boundary (`gap == 0`) read/write cliff trap verification (`tools/wasm-simd-cliff/run.mjs`), shipped near-boundary parity (`crates/zmark-wasm/node-tests/wasm-simd-cliff.mjs`), differential fuzz replay, and 32-mask GFM parity across the full, HTML, and `html-simd` modules (decisions 0029, 0075, and 0104) | `crates/zmark-wasm/js-tests/`, `tools/wasm-simd-cliff/run.mjs`, `crates/zmark-wasm/node-tests/wasm-simd-cliff.mjs`, `crates/zmark-wasm/node-tests/wasm-diff-replay.mjs`, `crates/zmark-wasm/node-tests/gfm-32mask.mjs` |
| Swift | The contract on macOS and the iOS simulator | `bindings/swift/` |
| Python | The contract from the wheel that `pip` installs | `crates/zmark-python/tests/` |

## Reference Comparisons

### cmark

The comparison needs cmark 0.31.2: another version follows another edition of the specification. Without it the tests print that they skip, and with `ZMARK_REQUIRE_CMARK` set they fail. CI builds the release's commit on Linux and macOS and sets the variable. Where the outputs differ, `explained` in `differential.rs` must recognize the cause from the input itself.

```sh
ZMARK_REQUIRE_CMARK=1 cargo test -p zmark-core --test differential
```

### Recorded references

The other references are not run by the tests. A pinned generator records their output, the record is checked in, and a differences file beside it lists each case that differs under a group with a label and a reason. The label `zmark-bug` fails the test until the bug is fixed.

| Reference | Record | Generator |
| --- | --- | --- |
| cmark-gfm 0.29.0.gfm.13 | `tests/cmark-gfm/cases.jsonl`: 4,511 cases, from two fixed-seed generators and three targets' fuzz seeds | `tools/cmark-gfm/gen_cases.py`, in an environment made from `tools/cmark-gfm/requirements.txt` |
| micromark | `crates/zmark-ext/tests/micromark/cases.jsonl`: 1,755 cases, from the specification, the mdast probes, and the extensions' examples | `crates/zmark-ext/tools/micromark/gen-micromark-cases.mjs`, after `npm ci` there |
| remark (`mdast-util-from-markdown`) | `crates/zmark-mdast/tests/fixtures/`: 667 trees for CommonMark and the probes, and 393 `ext-*` trees; `crates/zmark-mdast/tests/generated.jsonl`: outlines of 1,600 generated documents | `crates/zmark-mdast/tools/gen-mdast-fixtures.mjs`, after `npm ci` there |

`tools/cmark-gfm/triage.py` finds a case's causes one at a time: it shrinks the input to the least that still differs, names the cause, removes it from the case, and repeats until the outputs agree.

The 1,600 generated documents were picked from 97,000, on 95,000 of which zMark and remark agreed. The shortest of the rest were read one by one; there zMark agrees with cmark, or the difference is a quirk of remark's.

## Known Differences

Against cmark, every specification example matches byte for byte, and so does every differential case but for these, each with a regression file:

- a link to a dangerous URL, which zMark's renderer empties (decision 0010);
- the places where cmark 0.31.2 departs from the specification's text and commonmark.js does not, where zMark follows the specification: a title with text after it on its line, and a line ending after a backslash in an angle-bracket destination (decision 0065); a lazy continuation line's leading whitespace, and a whitespace-only line after an empty list item's first line (decision 0066); code spans after an unmatched backtick run (decision 0082); and the closers of comments, instructions, and CDATA sections, whitespace at the ends of an angle-bracket destination, the order of escapes and character references, and a link around a link after a bracket (decision 0096);
- whitespace-only brackets after a shortcut reference link or image (`[a][ ]`), where cmark 0.31.2 drops the brackets as collapsed and commonmark.js 0.31.2 suppresses the link, while zMark follows the specification prose and leaves the brackets literal (decision 0066, amended).

Against the recorded references:

- cmark-gfm: 220 cases in 21 groups, in `tests/cmark-gfm/differences.json` (decision 0064). cmark-gfm follows CommonMark 0.29, so most are changes in the core rules since then.
- micromark: 188 cases in 24 groups, in `crates/zmark-ext/tests/micromark/differences.json` (decision 0052).
- remark: 51 cases in 17 groups, in `crates/zmark-mdast/tests/differences.json` (decision 0055). One is a CommonMark example, a setext heading after definitions (decision 0036).

None is labeled a zMark bug. `docs/migration-guide.md`, "Known output differences", lists the reference that each built-in extension follows.

## Fuzzing

The targets are in `fuzz/`, outside the workspace, and build with nightly Rust:

| Target | What it holds to |
| --- | --- |
| `to_html` | The whole pipeline, and the one-call path against it, with and without GFM |
| `parse_document` | The parser alone |
| `parse_with_extension` | Every built-in extension registered |
| `parse_manifest` | A manifest, or a one-line error with a place inside the input |
| `load_component` | A working, limited component, or an error |
| `load_package` | Packages loaded from memory, and their specifications rendered |
| `round_trip` | Written text that renders the same and is written the same a second time |
| `edit_sequence` | Incremental updates (`Editor`) equal to full parses |
| `incremental_doc` | Persistent B-tree `IncrementalDoc` eager byte/UTF-16, lazy viewport, snapshot/restore, splices, and problems equal to full parses |
| `exports` | The streamed JSON and mdast equal to the trees that `serde_json` writes |
| `safe_preset` | No raw tag or dangerous URL in the output |
| `host_boundary` | A C host that answers every hook from the input |
| `simd_scan` | Vector searches equal to a byte at a time |

```sh
cd fuzz
mkdir -p corpus/to_html && cp seeds/to_html/* corpus/to_html/
cargo fuzz run to_html -- -max_total_time=3600 -max_len=4096
cargo fuzz cmin to_html          # keep the inputs that reach something new
```

The Fuzz workflow gives each target three minutes on every pull request and every push to `main`, and the Deep checks workflow an hour on four cores. `fuzz/seeds/` holds one input for each path the fuzzer learned, so a run starts from what earlier ones found, and the cmark comparison reads the same files. An input that found a bug becomes a regression test and a seed.

## Mutation Testing

`cargo-mutants` changes the code one small place at a time and runs the tests: a change that no test notices is a gap in them, or code that does nothing. The policy is decision 0040. In short:

- Every survivor gets a verdict with its reason: killed by a new test, fixed because it showed a bug, removed because the code did nothing, equivalent because no input can show it, killable but left, or a hang.
- A test written for a mutant asserts what the specification or the design says, never "the mutant dies". The `mutants_*.rs` files hold many of them, each with a `// kills:` comment.
- A catch by a clock does not count, so the scaling tests are left out.
- A change that makes the code run without end is its own class.

The Deep checks workflow (`.github/workflows/deep.yml`) runs the crates in parts on GitHub's machines, with limits on memory, because a mutant can make a test allocate without bound. Start it from the Actions page, for all groups or for those named. One file at a time runs well locally:

```sh
cargo mutants --jobs 2 --timeout 240 --package zmark-ext \
    --file crates/zmark-ext/src/tables.rs --test-package zmark-ext \
    -- -- --skip scale_linearly --skip scales_linearly --skip costs_the_same
```

The WebAssembly and Python bindings are left out: tests in their own languages judge them. The verdicts are in `docs/testing/`, a file for each run.

## Coverage

`cargo-llvm-cov` measures the lines that the workspace's tests reach, with every feature on (decision 0042). `tools/check_coverage.py` fails when `zmark-core` is under 95% or `zmark-ext` under 90%, and prints the other crates. The bindings and the command line are left out, because tests outside the measurement judge them.

```sh
cargo install --locked cargo-llvm-cov@0.9.2
cargo llvm-cov --workspace --all-features \
    --exclude zmark-bench --exclude zmark-spec-harness \
    --exclude zmark-cli --exclude zmark-python \
    --exclude zmark-wasm --exclude zmark-ffi \
    --exclude zmark-testing \
    --json --output-path coverage.json
python3 tools/check_coverage.py coverage.json 95
```

The tool counts some lines that hold only a brace or a comment, so a file can read lower than its code is covered.

## Speed

`crates/zmark-bench/benches/iai.rs` counts instructions under Valgrind, which gives the same number on every run; it needs Valgrind and the `iai-callgrind-runner` version that CI installs. CI compares each benchmark with `bench/iai-baseline.txt` and fails at 10% above it. After a change that is meant to cost or save instructions, `tools/update_iai_baseline.py` records the new counts. Times against other engines come from `crates/zmark-bench/benches/compare.rs`, on a quiet machine, and are recorded in `docs/benchmarks.md`.

```sh
cargo bench -p zmark-bench --bench iai | tee iai.log
python3 tools/check_iai.py iai.log bench/iai-baseline.txt
cargo bench -p zmark-bench --bench compare
```

## Incremental Updates

`zmark-incremental` makes a new parse from the last one and the new source, and the full parse is always its judge (decision 0045). The suites compare the two in step, node by node: kinds, attributes, children, definitions, and problems.

- `differential.rs` and `diff.rs` go through the shapes an edit can have, and what counts as one edit.
- `extensions.rs` makes every single edit of its seed documents, and chains of edits, under each built-in extension and the bundles. At least a third of the updates must take the fast path.
- `crates/zmark-ffi/tests/incremental_loaded.rs` does the same with packages, components, and a host extension.
- `properties.rs` makes random documents and chains of edits.
- `windows.rs` records how much each of its updates reparsed, in `crates/zmark-incremental/tests/windows.golden`. A window may narrow, and must not widen without a reason; `ZMARK_WINDOWS_BLESS=1` rewrites the record.
- `incremental_doc.rs` pins the persistent B-tree `IncrementalDoc` engine (decision 0105): cold-open lazy HTML, eager UTF-8/UTF-16 `EagerEditReport` splice reconstruction, lazy viewport `render_block_range`, `OrderTree` & `LinkDefIndex` two-phase cascades, `HeadingIdentifiers` ownership-transfer slugs, `Footnotes` `FooterCache` & cross-index cascades, unclaimed-prologue / parser-closure boundary protection and transitive heading/footnote cascade invalidation, dual probe cap + linear streaming fallback, `O(1)` `snapshot()`, monotonic-revision `restore()` (resynchronizing global indexes), and atomic rollback on every `EditError`.

## The CommonMark Writer

- `round_trip.rs`, `fuzz.rs`, and `extensions.rs` write every specification example, the fuzz seeds, and generated documents, under the extension sets a user would choose, and require the same HTML from the written text and the same text when it is written again (decision 0058).
- `loaded.rs` does it for the conformance kit's packages, whose nodes the writer copies from the source.
- `written.rs` records what is written, byte for byte, in `crates/zmark-writer/tests/written.golden`. A change shows as a difference in that file; `ZMARK_WRITTEN_BLESS=1` rewrites it.

After a change to what the writer escapes, run more documents from another seed. `ZMARK_WRITER_SHOW` prints those that needed the writer's own check:

```sh
ZMARK_WRITER_FUZZ=60000 ZMARK_WRITER_SEED=12345 \
    cargo test --release -p zmark-writer --test extensions seeded
```

## The Bindings

### The C interface

`cbindgen` writes `crates/zmark-ffi/include/zmark.h` from the Rust source, and `check.sh` fails when the checked-in header is not what it writes. After a change to the interface:

```sh
cbindgen --config crates/zmark-ffi/cbindgen.toml --crate zmark-ffi \
    --output crates/zmark-ffi/include/zmark.h
sh crates/zmark-ffi/c-tests/run.sh
```

The C program checks nulls, UTF-8, ownership, and HTML byte for byte, and the header compiles as C++ too. `crates/zmark-ffi/tests/ffi.rs` and `c_host.rs` pin the same from Rust, for a machine without a C compiler. `outputs.rs` pins that each format through the interface is what the exporter crates give.

### WebAssembly

`crates/zmark-wasm/pkg/` is checked in and holds three modules: the full one (with baseline-compatible `native-gfm` and persistent B-tree `IncrementalDoc`, SIMD-free, decisions 0029 and 0105), the page-load HTML module in `crates/zmark-wasm/pkg/html/` (SIMD-free, decision 0075), and the opt-in `wasm32` `simd128` + Stage-1 HTML module in `crates/zmark-wasm/pkg/html-simd/` (decision 0104). The glue and types must be what the source generates. The `.wasm` files differ from machine to machine, so the contract runs against both a fresh build and the checked-in one. `check.sh` holds the size budgets (decisions 0029, 0075, and 0104) and enforces zero `simd128` opcodes in the full and HTML modules (and positive `simd128` presence in `html-simd`), runs the standalone exact `WebAssembly.Memory` upper-page-boundary (`gap == 0`) read/write cliff trap harness (`tools/wasm-simd-cliff/run.mjs`, which keeps shipped Wasm free of test-only exports while proving 1-byte out-of-bounds read/write traps at the exact page edge) and the shipped near-boundary `renderHtmlWith` parity suite (`crates/zmark-wasm/node-tests/wasm-simd-cliff.mjs`, which packs 1,087 cases to `minGap <= 64 B`, measured `49 B`, and verifies parity against scalar `crates/zmark-wasm/pkg/html/` — not a `gap == 0` overread trap test because `dlmalloc` metadata sits at the top of the heap and 16-byte vector overreads of 1–15 B cannot trap at a 49 B gap), replays `fuzz/seeds/` plus 128 generated documents through `html-simd` vs scalar HTML (`crates/zmark-wasm/node-tests/wasm-diff-replay.mjs`, 7,808 SHA-256 checks), verifies all 32 (`2^5`) GFM extension subsets across all three bundles (`crates/zmark-wasm/node-tests/gfm-32mask.mjs`, 280 checks), then packs the npm package, installs it into an empty project, and runs all three contracts against that (decision 0057).

```sh
sh scripts/build-wasm.sh crates/zmark-wasm/pkg
node crates/zmark-wasm/node-tests/run.mjs
node crates/zmark-wasm/node-tests/run.mjs html
node crates/zmark-wasm/node-tests/run.mjs html-simd
```

The checks use no runtime's own API, so the same ones run everywhere (decision 0062):

| Runtime | Driver | Where `check.sh` runs it |
| --- | --- | --- |
| Node | `crates/zmark-wasm/node-tests/` | everywhere |
| Deno, with no permission granted | `tools/deno-tests/run.mjs` | everywhere |
| Chromium, Firefox, and WebKit, on the page and in a module Web Worker | `tools/browser-tests/run.mjs` | Linux |
| WKWebView, on macOS and the iOS simulator | `bindings/swift/Tests/ZMarkTests/WebKitTests.swift` | macOS |

```sh
(cd tools/browser-tests && npm ci && npx playwright install --with-deps chromium firefox webkit)
node tools/browser-tests/run.mjs contract              # all three engines
node tools/browser-tests/run.mjs contract firefox      # one of them
(cd tools/deno-tests && npm ci)
node tools/deno-tests/run.mjs contract npm
```

### Swift

The XCFramework is built and never checked in. The contract is a library that an executable and the XCTest suite share, so it also runs without Xcode (decisions 0033 and 0062):

```sh
sh bindings/swift/make-xcframework.sh          # for this machine alone
cd bindings/swift
swift run ZMarkContract                        # needs only the Command Line Tools
swift test                                     # needs Xcode
```

`scripts/ios-simulator.sh` picks the newest iPhone simulator for `check.sh` and waits until it has started, because a first start keeps every core busy for minutes.

### Python

`maturin` builds the wheel, and the tests run against what `pip` installed from it, never against the source tree (decision 0034). `test_stubs.py` checks the type information against the compiled module, in both directions.

```sh
(cd crates/zmark-python && maturin build --release --out ../../target/wheels)
python3 -m venv target/py-venv
target/py-venv/bin/pip install --no-index --find-links target/wheels zmark
target/py-venv/bin/python -m unittest discover -s crates/zmark-python/tests
```

### Cross-binding

`tools/gen_cross_cases.py` makes the case list from the checked-in specifications: CommonMark, every built-in extension, the raw HTML policies, the safe preset, the nesting limit, and the conformance kit's packages. It is 1,412 cases, and `check.sh` requires the list to be current. Each binding's runner writes the HTML, JSON tree, mdast, and CommonMark of each case, and `tools/cross_binding.py` requires each to equal what `cross_reference` writes through the Rust interface below every binding (decisions 0059 and 0060).

```sh
cargo build --release -p zmark-ffi --features cross-reference --bin cross_reference
python3 tools/cross_binding.py --reference target/release/cross_reference \
    --node node --python target/py-venv/bin/python --deno npm \
    --browser chromium --browser firefox --browser webkit
```

### Host extensions

An extension written in the host's language has the same contract in each: `crates/zmark-ffi/tests/host_extension.rs` and `host_decisions.rs` pin it in Rust, and the C, Python, JavaScript, and Swift suites repeat it through their own callbacks, a hook that fails among them. `examples/bindings/notes.py`, `examples/bindings/notes.mjs`, and Swift's `ZMarkHostNotes` make the same extension and print the same HTML.

## Stability Promises

Decision 0069 lists what 1.0 promises. Each promise has a check:

```sh
python3 -m unittest discover -s tools/tests   # the checkers' own tests
python3 tools/check_abi.py                    # the C header against crates/zmark-ffi/abi/zmark-abi-1.txt
python3 tools/check_frozen.py                 # the files that docs/frozen.txt lists
sh scripts/semver-check.sh                    # the Rust crates against the latest release
```

A new C declaration, or a new conformance case, is recorded with `--update`, which refuses to change what is frozen.
