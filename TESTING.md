# Testing

The engine is meant to be absolutely reliable, so testing is a first-class part of the design, not a step at the end. This file describes every test suite, what it proves, and how to run it. Keep it true: when a suite is added, changed, or moved, update this file in the same commit.

## The Rules

1. **Every behavior has a test.** A rule from a spec has a spec example; a rule we decide ourselves has a unit test and a decision record.
2. **Every bug gets a regression test** in `tests/regressions/` before it is fixed, with a comment saying what it caught and which commit fixed it.
3. **Counts never go down.** The CommonMark pass count, each extension's pass count, and coverage are checked in and enforced by CI.
4. **Local and CI are the same.** `scripts/check.sh` runs exactly what CI runs. A change is pushed only after it passes there.
5. **No test is skipped to get green.** A test that fails is fixed, or the behavior it checks is changed by a decision record. Ignored tests need a reason in a comment and an issue.

## Suites

Each suite below says where it lives and how it runs. Paths and commands are the plan; fill in the real ones as each suite is built.

| Suite | Proves | Where | Runs |
| --- | --- | --- | --- |
| CommonMark spec | Exact conformance: all 652 examples | `spec/spec.txt`, harness in `crates/zmark-spec-harness`, run by `crates/zmark-core/tests/spec.rs` | every CI run |
| Raw HTML policies | The `escape` and `omit` policies on the 72 spec examples that hold raw HTML; no raw tag survives either on generated input; the nesting and size limits | `spec/raw_html/*.md`, run by `crates/zmark-core/tests/raw_html.rs`; `crates/zmark-ext/tests/raw_html_policy.rs` with extensions | every CI run |
| Extension specs | Each extension's own examples, plus examples showing plain Markdown is unchanged | `crates/zmark-ext/spec/*.md`, run by `crates/zmark-ext/tests/spec.rs` | every CI run |
| GFM spec | GFM extensions conform to the GFM spec's examples | `crates/zmark-ext/spec/` (the five GFM extension files include the GFM spec's examples) | every CI run |
| Unit tests | Each scanner, rule and edge case on its own | next to the code | every CI run |
| Property tests | No panic on any input; well-formed HTML; deterministic output; valid spans; inline trees whose nodes know their parents and take ids in document order; one-call HTML equal to the tree path's on generated Markdown, with and without GFM | `crates/zmark-core/tests/properties.rs`, `crates/zmark-ext/tests/one_call_gfm.rs`, `crates/zmark-incremental/tests/properties.rs` (`proptest`) | every CI run, more cases locally |
| Delimiter pairs | Emphasis, an extension's runs, and quotes pair as the rules written a second time in the plainest way say, for every short text over small alphabets | `crates/zmark-core/tests/delimiter_pairs.rs` | every CI run |
| Pathological inputs | Linear time on hostile input; limits behave as documented | `crates/zmark-core/tests/pathological.rs` and its like in `zmark-ext`, `zmark-incremental`, and `zmark-writer`; the check that work is linear is in `crates/zmark-testing` | every CI run |
| Differential tests | Same output as the reference C implementation on generated input, except documented differences, and the `omit` policy the same as its safe mode | `crates/zmark-core/tests/differential.rs`, `crates/zmark-incremental/tests/differential.rs` | every CI run |
| One-call HTML | The one-call path (decisions 0088 and 0089) gives the tree path's HTML byte for byte: every spec example under each raw HTML policy, every inline construct and leaf shape, deep nesting and the limits, through one reused session; with GFM, leaves that take the tree beside leaves that render from the scan, a reference budget spent out of order, and extensions that keep leaves in the tree; on generated Markdown; and in the `to_html` fuzz target, with and without GFM | `crates/zmark-core/tests/one_call_html.rs`, `crates/zmark-ext/tests/one_call_gfm.rs`, `crates/zmark-core/tests/properties.rs`, `fuzz/fuzz_targets/to_html.rs` | every CI run |
| Fuzzing | No crash, hang or limit breach on mutated input | `fuzz/` (`cargo-fuzz`) | a few minutes per target in CI; an hour per target locally per milestone |
| Vector searches | `zmark-simd` gives the byte-at-a-time answer on every placement of up to two hits around the vector width, and Miri finds no undefined behavior in it on x86-64 (SSE2, SSSE3) or AArch64 (NEON) | `crates/zmark-simd/tests/agree.rs`, the Miri jobs, the `simd_scan` fuzz target | every CI run |
| Cross-binding | JavaScript, Swift and Python render every case byte for byte as the core does, as HTML, the JSON tree, mdast and CommonMark; Swift drives the same C ABI the C contract test pins | `tools/cross_binding.py`, `tests/bindings/cases.jsonl` | every CI run |
| Binding parity | Every C ABI entry point has a counterpart in every binding, or a stated reason it needs none, and `docs/bindings.md` is the table generated from the check | `tools/parity.py` | every CI run |
| C ABI | The generated header matches the Rust ABI, and a C program linking the shared library gets the same contract (nulls, UTF-8, ownership, byte-exact HTML) as `tests/ffi.rs` | `crates/zmark-ffi/c-tests/`, and from Rust `crates/zmark-ffi/tests/c_host.rs` for the host tables | every CI run |
| Stability promises | The C header keeps every declaration of the frozen 1.0 ABI and records each addition; the tree schema, the extension world and the conformance kit's cases are unchanged; the Rust crates follow semver against the latest release; the libraries build with the declared minimum Rust version | `tools/check_abi.py`, `tools/check_frozen.py`, `tools/tests/`, `scripts/semver-check.sh`, the MSRV job | every CI run |
| Release artifacts | Each C library archive links and runs a program shared and static through its `pkg-config` file, and an app builds and runs against the Swift XCFramework through the release manifest | `scripts/c-library.sh`, `scripts/swift-xcframework.sh` | the Release workflow |
| Wasm binding | The checked-in JS glue and TypeScript types are current with the Rust source, the .wasm stays inside the size budget, and the real WebAssembly build gives JavaScript the same byte-exact contract as the C ABI, in Node, Deno with no permissions, Chromium, Firefox and WebKit (on the page and in a module Web Worker) and WKWebView on macOS and the iOS simulator | `crates/zmark-wasm/js-tests/`, `crates/zmark-wasm/node-tests/`, `tools/browser-tests/`, `tools/deno-tests/`, `bindings/swift/Tests/` | every CI run (browsers on Linux, WKWebView on macOS) |
| Swift binding | The Swift wrapper over the C ABI gives the same byte-exact contract (HTML, problem reporting, error behavior) as the C test, on macOS and on the iOS simulator, and the XCFramework assembles for macOS and iOS | `bindings/swift/` | every CI run (macOS runner) |
| Python binding | The wheel `pip` installs gives the same byte-exact contract (HTML, problem reporting, error behavior) as the C test | `crates/zmark-python/tests/` | every CI run |
| mdast export | The mdast tree equals the reference JavaScript implementation's tree byte for byte on every spec example and boundary probe, and on the GFM, footnotes, front matter and math spec files except differences listed with a label and a reason | `crates/zmark-mdast/tests/` | every CI run |
| micromark differential | zMark's HTML equals micromark's on the spec examples, the mdast probes and the GFM and front matter spec files, except differences listed with a label and a reason | `crates/zmark-ext/tests/micromark.rs`, `crates/zmark-ext/tests/micromark/` | every CI run |
| cmark-gfm differential | zMark's HTML with the GFM extensions equals cmark-gfm's on generated documents and the fuzz seed corpora, except differences listed with their causes, labels and reasons | `crates/zmark-ext/tests/cmark_gfm.rs`, `tests/cmark-gfm/`, `tools/cmark-gfm/` | every CI run |
| Host extensions from the bindings | The Rust battery, and its mirrors in Python, JavaScript and Swift, exercise the same host-extension contract (fenced blocks, claim+override, inline triggers, latched errors, validation) through each binding's callback surface | `crates/zmark-ffi/tests/host_extension.rs`, `crates/zmark-python/tests/test_host_extensions.py`, `crates/zmark-wasm/node-tests/run.mjs`, `bindings/swift` (`ZMarkContract`) | every CI run |
| Extension tiers | An extension's `spec.md` passes whichever tier implements it | `conformance/` (`conformance/run.sh`) | every CI run |
| Round trip | `format` is idempotent and keeps the rendered HTML the same, for the core and with built-in and loaded extensions: every CommonMark and built-in spec example (with its own extension, the GFM set, every built-in and none), the conformance kit's behavior packages, the fuzz seed corpus, and seeded generated documents under seven extension sets | `crates/zmark-writer/tests/` | every CI run |
| Written record | What the writer writes, byte for byte, for 4,200 generated documents under seven extension sets and a list of chosen ones; a change shows as a diff of `written.golden`, accepted with `ZMARK_WRITTEN_BLESS=1` | `crates/zmark-writer/tests/written.rs` | every CI run |
| JSON schema | Every JSON tree validates against the published schema | `crates/zmark-json/tests/schema.rs` | every CI run |
| Inline grammar | Raw HTML, autolinks, inline links, definitions and their labels agree with the specification's grammar, written a second time as patterns, on every short string over a small alphabet (decision 0096) | `crates/zmark-core/tests/inline_grammar.rs` | every CI run |
| Hostile hooks | An extension that answers every hook from random bytes and misuses every context method cannot make the parser or the renderers panic, or a span leave the source; what hooks repeat stays bounded (decision 0094) | `crates/zmark-core/tests/hostile_hooks.rs`, `hook_bounds.rs` | every CI run |
| Block start hooks | What a block-start hook is told about its line and the block it would open in, which hooks are asked and in what order, and where the blocks it makes sit in the source | `crates/zmark-core/tests/block_start_hooks.rs` | every CI run |
| Quoted places | A document put in a block quote has the same nodes, each at its place moved by the quote's marks, with every built-in extension but task lists | `crates/zmark-ext/tests/quoted_spans.rs` | every CI run |
| Shared options | Documents parsed and rendered with one set of options on several threads, and inside one another's hooks, get the output, problems, and line ids they get alone (decision 0093) | `crates/zmark-core/tests/run_instances.rs`, `crates/zmark-ext/tests/shared_options.rs`, `crates/zmark-ffi/tests/shared_options.rs` | every CI run |
| Extension answers | Every answer an extension may give (how much of a line a block takes, what a line does to an open block, what an inline byte becomes) does to the document what the format says, the same from a component and from a host | `crates/zmark-ext-loader/src/tests/adapter.rs` over `tests/fixtures/scripted.wat`, `crates/zmark-ffi/tests/host_decisions.rs` | every CI run |
| Extension sandbox | Hostile extensions are stopped by the fuel and memory limits of a call, of a component, and of a document | `crates/zmark-ext-loader/tests/sandbox.rs`, `crates/zmark-ext-loader/src/tests/hostile.rs` | every CI run |
| Benchmarks | Speed against the corpus and other engines | `crates/zmark-bench/benches/` (`criterion`, `iai-callgrind`), corpus and baseline in `bench/` | instruction counts every CI run; wall clock locally |
| Mutation testing | The tests notice when the code is changed | `cargo-mutants` | before each release, results below |
| Coverage | Which lines no test reaches | `cargo-llvm-cov` | every CI run, threshold enforced |

## Running Everything

```sh
scripts/check.sh            # exactly what CI runs
```

### Fuzzing

The `fuzz/` crate holds the targets; it builds with nightly (a scoped
`fuzz/rust-toolchain.toml`) and is excluded from the workspace. Run
from inside `fuzz/`:

```sh
cd fuzz
cargo fuzz run to_html                 -- -max_total_time=3600  # the full pipeline, and the one-call path against it, with and without GFM
cargo fuzz run parse_document          -- -max_total_time=3600  # parser only
cargo fuzz run parse_with_extension    -- -max_total_time=3600  # every built-in registered
cargo fuzz run parse_manifest          -- -max_total_time=3600  # extension manifest parser
cargo fuzz run load_component          -- -max_total_time=3600  # WebAssembly component loader
cargo fuzz run round_trip              -- -max_total_time=3600  # the writer's round trip
cargo fuzz run edit_sequence           -- -max_total_time=3600  # incremental updates vs full parses
cargo fuzz run exports                 -- -max_total_time=3600  # JSON tree and mdast vs serde_json
cargo fuzz run safe_preset             -- -max_total_time=3600  # no raw tag or dangerous URL survives
cargo fuzz run load_package            -- -max_total_time=3600  # packages loaded from memory
cargo fuzz run host_boundary           -- -max_total_time=3600  # a C host answering every hook
cargo fuzz run simd_scan               -- -max_total_time=3600  # vector searches vs a byte at a time
cargo fuzz cmin to_html                                         # minimize the corpus
```

A three-minute run per target is what CI (`.github/workflows/fuzz.yml`)
executes on every push; the hour-long runs are for after each milestone,
with results recorded under Results below. The extension target
(`parse_with_extension`) parses and renders with every built-in
registered (the `all` bundle), so the inline trigger dispatch, the
extension delimiter machinery and quote cells, the bracket claim, the
output filter and the post-process tree surgery all get mutated input.
`round_trip` writes each input back with the CommonMark writer under
every built-in, the GFM set or none (the first byte picks) and fails
when the written text renders differently or writes differently a
second time. `parse_manifest` holds the manifest parser to its promise of a manifest
or a one-line error with a span inside the input, and `load_component`
holds the component loader to a working, capped sandbox or an error. The
five M20 targets are described in `docs/security-model.md`, under
the surfaces they cover.

The minimized corpus is not committed in full (it is tens of megabytes
of near-duplicate files); instead a deterministic subset is checked in
under `fuzz/seeds/`, produced by selecting one file per coverage edge
from the minimized corpus, so every local run starts from the fuzzer's
learned edges. `tests/differential.rs` runs the entire seed set against
cmark 0.31.2 on every `cargo test`, byte-identical output required, so
fuzzer-found inputs become a permanent differential fixture.

### Mutation testing

`cargo-mutants` (27.1.0) mutates the five core source files that carry
the parsing and rendering logic — `inline/mod.rs`, `parser/mod.rs`,
`parser/leaf.rs`, `extension.rs`, `basic_html.rs` — and runs the full
test battery of `zmark-core` and `zmark-ext` against each mutant
(`--test-package zmark-core --test-package zmark-ext`: the
extension-driven kill tests live in `zmark-ext`, so they must be in
scope). The policy is decision 0040: runs are serialized one at a time,
the wrapper clamps `--jobs 2 --timeout 60` and kills any test process
above 6 GB (the machine is shared), timeouts are treated as a hang
class, and every survivor gets a KILLABLE or EQUIVALENT verdict. The
kill tests themselves live in `crates/zmark-core/tests/mutants_*.rs`
and `crates/zmark-ext/tests/mutants_*.rs`; each carries a `// kills:`
comment naming its targets and asserts spec-correct behavior, never
"mutant dies" as such.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo mutants mutants \
    --file crates/zmark-core/src/inline/mod.rs \
    --file crates/zmark-core/src/parser/mod.rs \
    --file crates/zmark-core/src/parser/leaf.rs \
    --file crates/zmark-core/src/extension.rs \
    --file crates/zmark-core/src/basic_html.rs \
    --test-package zmark-core --test-package zmark-ext \
    --output mutants-out/final   # ~2 h wall clock
```

Release results (2026-11-22, working tree at the 0.1.0 content, pinned
proptest seed per decision 0041):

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

#### M20: the renderer, `zmark-ext` and `zmark-incremental`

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

### Coverage

`cargo-llvm-cov` measures line coverage over the whole workspace test
battery (the spec harness, CLI, and binding crates are excluded from the
measurement scope; the bindings are exercised byte for byte by the
cross-binding suite instead):

```sh
cargo install --locked cargo-llvm-cov@0.9.2   # once; matches CI
cargo llvm-cov --workspace \
    --exclude zmark-bench --exclude zmark-spec-harness \
    --exclude zmark-cli --exclude zmark-python \
    --exclude zmark-wasm --exclude zmark-ffi \
    --exclude zmark-testing \
    --json --output-path coverage.json   # ~4 min
python3 tools/check_coverage.py coverage.json 95
```

(The subcommand token is supplied automatically when cargo is the
driver — writing `cargo llvm-cov llvm-cov` passes it twice and fails
with "unrecognized subcommand llvm-cov".)

The roadmap's gate is line coverage over 95% for the core and HTML
crates, enforced by the `coverage` job in CI through
`tools/check_coverage.py`, which aggregates the JSON report per crate.
The run deliberately covers the whole workspace battery — the
ext/mdast/writer tests exercise core code, so a core-scoped run would
under-measure it — but only the core and HTML crates are gated: the
workspace total (84% lines at the release) sits lower because
`zmark-ext` and `zmark-ext-loader` still have deliberate gaps, led by
`front_matter.rs` (~47%). The binding crates are out of scope entirely:
their behavior is pinned by the byte-exact contract suites, not by
line counts.

Release numbers (2026-11-22): `zmark-core` **96.35%** (190 of 5211
lines missed; the weakest file, `parser/textmap.rs`, sits at 82.46%).
`zmark-html` is a documentation shell with no instrumentable lines —
the HTML renderer lives in `zmark-core::basic_html` (96.21%
covered).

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

### Syntax highlighting (M10)

The highlighter lives in `zmark-highlight` (syntect 5.3,
default-fancy, decision 0043) and hangs off
`zmark_core::extension::CodeHighlighter`, registered through
`Options::highlighter` (off by default). The engine's own behavior is
pinned by 7 token tests (`crates/zmark-highlight/tests/tokens.rs`:
scope-to-class mapping, adjacent-token merging, escaping, unknown
language → `None`, trailing newline placement) and 7 renderer
integration tests (`crates/zmark-highlight/tests/render_integration.rs`:
the differential check that an off-mode render is byte-identical to a
plain one, the `language-…` wrapper keeping the first info word, a
declining hook falling back to plain code, nested fences). The
bindings' surfaces are pinned in their own suites: the ffi safe module
(`tests/safe.rs`, 3 highlight tests — off renders plain, on emits
class spans, unknown language stays plain and escaped), the C ABI
(header regeneration pins `zmark_options_enable_highlighting` and
status 7), the Python contract suite (2 highlight tests), and the
wasm module, which deliberately ships without the engine (decision
0044; `enableHighlighting` exists there as a no-op and the size-budget
gate in `scripts/check.sh` proves the pack never enters the artifact —
415,020 raw / 170,665 gzipped against 0029's 524,288 / 180,224).

A host highlighter (decision 0060) replaces the engine wherever a
binding supplies one: `zmark-ffi/tests/outputs.rs` pins the safe
surface (highlighting, declining, a failure rendering plain code and
reaching the problems, replacement, a document keeping its
highlighter), the C test pins the C struct and `free_ctx`, and the
Python, JavaScript and Swift suites each highlight a fenced block
through their own callback. `zmark-core/tests/highlight_budget.rs`
pins the highlighting budget (a block over it renders plain and is
never offered, counted in UTF-8 bytes), and each binding's suite and
the CLI test check it once more through their own setter.

### Incremental reparsing (M11)

The editor crate `zmark-incremental` turns a previous parse and the
new source into a new parse that reuses the unchanged blocks
(decision 0045); the full parse is always its oracle. Its testing is
the differential kind, all in `crates/zmark-incremental/tests/`, and
it runs on every CI run as part of `scripts/check.sh`:

- `diff.rs` — 9 tests pinning the line-diff contract: one region per
  edit, whole-line boundaries, empty sides for pure insertions or
  deletions, CRLF line endings, edits at both ends.
- `differential.rs` — 24 corpus tests over edit shapes (intra-line
  rewrites, line insert/delete/replace, paragraph insert/delete,
  CRLF sources, lists and fenced code at the boundary), every one
  asserting the incremental document is value-identical to a full
  parse through a lockstep oracle: kinds, attributes, child counts,
  definitions, the definition map and problems compared node for
  node, never arena sizes (a full parse legitimately keeps
  unreachable block-phase text nodes an assembled tree drops).
- `extensions.rs` — the same comparison with extensions registered
  (decisions 0050 and 0056): every single edit of eight seed
  documents, and 24-step edit chains, under 18 option sets, every
  built-in alone, the GFM and `all` bundles and footnotes among them.
  At least a third of the 52,200 updates must take the fast path.
- `zmark-ffi/tests/incremental_loaded.rs` — the same comparison with
  loaded extensions registered (decision 0059): each conformance
  package loaded from memory, the `rot13` and `shout` example
  components and a host extension with an option, alone and with
  GFM. Every set that declares a block-local class must take the
  fast path for at least a third of its single edits; the attribute
  lists, which declare a full parse, must take none. A `proptest`
  edit chain (64 cases, fixed seed) mixes the packages', components'
  and host extension's syntax with CommonMark blocks, one line
  inserted or deleted per step, under every one of those sets.
- `regressions.rs` — 3 tests for the two arithmetic bugs the
  property battery found on its first run (the `blocks[first - 1]`
  underflow with leading blank lines, the unbounded
  `old_source[..prefix_end]` slice when an edit deletes the first
  block of a longer document) plus the shrunken minimal case.
- `properties.rs` — a `proptest` battery (2 tests × 256 cases,
  pinned seed 2026_1123, regression file checked in) generating
  paragraph documents and applying single edits and edit chains:
  every incremental result must match a full parse through the same
  lockstep oracle, or the update must have taken the fallback (which
  matches by construction). This is the "fuzzed corpus of edit
  sequences" the roadmap's done-when names, plus the engine-side
  fuzz targets (`to_html`, `parse_document`) that keep the underlying
  parser panic-free on the sources such edits produce.

The `Editor::update` API (previous document, old source, new source
→ new document + changed spans) is the roadmap's binding-shaped
call; the FFI exposes the one-shot `zmark_render_html` today, and
the incremental surface is Rust-side this milestone (0.2.0's scope
note in ROADMAP.md "After 0.1.0").

### The C ABI header and tests

`crates/zmark-ffi` is the one place Rust meets C. Its header
`crates/zmark-ffi/include/zmark.h` is generated from the Rust source
by `cbindgen` and checked in, and CI verifies it is current: regenerate
and `diff` after any change to `zmark-ffi`'s public ABI.

```sh
cargo install --locked cbindgen@0.29.0
cbindgen --config crates/zmark-ffi/cbindgen.toml --crate zmark-ffi \
    --output crates/zmark-ffi/include/zmark.h
sh crates/zmark-ffi/c-tests/run.sh   # builds the lib, compiles and runs the C test
```

The C test compiles `c-tests/test_ffi.c` against the generated header,
links the shared library the way a native binding would, and runs the
same contract `crates/zmark-ffi/tests/ffi.rs` pins from Rust: null
rejection, UTF-8 rejection with byte offsets, ownership and free
discipline, and byte-exact HTML. It needs a C compiler; on platforms
without one the script skips the C program and the Rust tests still
pin the contract. Where a C++ compiler exists, the script also
compiles the header as C++ (`c-tests/header.cpp`).

### The stability promises (M22)

Decision 0069 lists what 1.0 promises and the check behind each:

```sh
python3 -m unittest discover -s tools/tests   # the checkers' own tests
python3 tools/check_abi.py                    # the header against crates/zmark-ffi/abi/zmark-abi-1.txt
python3 tools/check_frozen.py                 # the files docs/frozen.txt lists
sh scripts/semver-check.sh [REV]              # cargo-semver-checks against the latest release tag, or REV
```

`check_abi.py` fails when the header changes or drops a frozen
declaration, and also when it adds one: record a deliberate addition
with `--update`, which refuses to write a baseline that breaks the
frozen one. `check_frozen.py --update` records new conformance kit
cases the same way. `check.sh` runs the first three and the Swift
release manifest's check; CI runs the semver check as its own job,
with the full history it needs.

### The wasm binding glue and Node tests

`crates/zmark-wasm` builds the engine for WebAssembly. Its glue and
TypeScript types in `crates/zmark-wasm/pkg/` are generated by
`wasm-bindgen` and checked in, and CI verifies the text parts are
current — same rule as the C header. The `.wasm` itself cannot be
compared byte for byte across machines (rustc embeds platform-specific
paths in panic locations), so the harness runs twice per `check.sh`:
once against the freshly built glue (`ZMARK_PKG_DIR` points it at the
scratch directory) and once against the checked-in `pkg/` — the fresh
run proves the source behaves, the checked-in run proves the committed
artifact does. The CLI and the `wasm-bindgen` crate must stay
version-paired (decision 0029).

```sh
cargo install --locked wasm-bindgen-cli@0.2.130
rustup target add wasm32-unknown-unknown
sh scripts/build-wasm.sh crates/zmark-wasm/pkg
node crates/zmark-wasm/node-tests/run.mjs
node crates/zmark-wasm/node-tests/run.mjs html
```

`pkg/` holds two modules (decision 0075): the full one, and the
page-load HTML module in `pkg/html/`. The contract runs on each:
`run.mjs html` runs the checks the HTML surface reaches and checks that
the full module's other entry points are absent from it. The
cross-binding suite runs the HTML module too, comparing its HTML for
every case that loads no package.

The Node harness imports the checked-in glue, initializes the real
WebAssembly, and asserts the same contract the C ABI pins: byte-exact
HTML for plain and GFM rendering, one problem per author mistake,
unknown-extension rejection listing the valid names, NUL bytes as
replacement characters, and empty documents. `scripts/check.sh` also
enforces the size budget from decision 0029: the full `.wasm` stays
under 1 MiB raw and 432 KiB (442,368 bytes) gzipped (amended by
decision 0059 when the manifest parser joined the module, by decision
0060 when the JSON, mdast and CommonMark exporters did, and in M20 when
the deep-nesting fixes made them iterative), and the HTML module under
448 KiB raw and 192 KiB (196,608 bytes) gzipped (decision 0075). It then packs the npm
package from the same glue, installs the tarball into an empty project,
imports it by name and runs the harness against the installed copy
(`scripts/pack-npm.sh`, decision 0057). There are no Rust unit tests inside
`zmark-wasm`: wasm-bindgen's shims for exported types cannot run off
WebAssembly, so the contract is pinned where it actually runs.

### The wasm binding where it runs (M19)

The contract checks and the cross-binding runner live in
`crates/zmark-wasm/js-tests/` and use no runtime's own API (decision
0062). Each driver loads the glue its own way and passes in the
conformance packages and case list:

| Runtime | Driver | Where check.sh runs it |
| --- | --- | --- |
| Node | `crates/zmark-wasm/node-tests/run.mjs`, `cross.mjs` | everywhere |
| Deno, no permissions granted | `tools/deno-tests/run.mjs` | everywhere |
| Chromium, Firefox, WebKit: the page and a module Web Worker | `tools/browser-tests/run.mjs` (Playwright) | Linux |
| WKWebView on macOS and the iOS simulator | `bindings/swift/Tests/ZMarkTests/WebKitTests.swift` | macOS |

The browser driver serves the glue over local HTTP, so `init()`
fetches the module as it does on a page. The Deno driver writes the
glue, the suites and their inputs as plain modules and runs them with
`--no-prompt` and no `--allow-*` flag, after checking that Deno reports
no permission granted. Each runs the 74 contract checks. The browsers
and Deno also run the cross-binding cases, which `tools/cross_binding.py`
compares with the core. The WKWebView test compares them with the Swift
binding's output.

```sh
(cd tools/browser-tests && npm ci && npx playwright install --with-deps chromium firefox webkit)
node tools/browser-tests/run.mjs contract              # all three engines
node tools/browser-tests/run.mjs contract firefox      # one engine
(cd tools/deno-tests && npm ci)
node tools/deno-tests/run.mjs contract npm             # the pinned Deno
python3 tools/cross_binding.py --reference target/release/cross_reference \
    --node node --deno npm --browser chromium --browser firefox --browser webkit
```

### The Swift binding, its contract and the XCTest suite

`bindings/swift` is a Swift package that links the C ABI's static
library (decision 0033). The XCFramework is a build artifact, never
checked in: `make-xcframework.sh` rebuilds it deterministically and
assembles the layout by hand — slice directories, per-slice and
top-level `Info.plist` files — with no `xcodebuild`, so it runs under
the Command Line Tools alone. With no arguments it builds the host
triple only; passed iOS triples it builds the device and simulator
slices (the simulator architectures merge into one slice with `lipo`).
The libraries are built with `cargo rustc --crate-type staticlib`: a
static library is archived, never linked, so no Apple SDK is needed —
not even for the iOS triples.

```sh
sh bindings/swift/make-xcframework.sh aarch64-apple-darwin \
    aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios  # full framework
cd bindings/swift && swift run ZMarkContract    # the contract, Command Line Tools only
cd bindings/swift && swift test                 # the XCTest suite on macOS (needs Xcode)
cd bindings/swift && xcodebuild test -scheme ZMark-Package \
    -destination "platform=iOS Simulator,name=iPhone 16"   # on the simulator
```

The contract executable mirrors the C contract test's byte-exact
expectations: the same HTML for plain and GFM rendering, one problem
per author mistake, unknown-extension rejection listing the valid
names, and documents that outlive their options. The C-only cases
(null input, invalid UTF-8) are unreachable from Swift, where a
`String` is always valid UTF-8 and never null. The checks live in the
`ZMarkChecks` library, which the executable and the `ZMarkTests`
XCTest suite share (decision 0062). The suite also runs the WebAssembly
binding in WKWebView and probes whether a bare `JSContext` can run
WebAssembly, printing the answer for each platform. `scripts/check.sh`
builds the full framework (macOS plus the iOS device and simulator
slices) and runs the suite on macOS and on the newest available iPhone
simulator. It skips the suite elsewhere. CI runs the same script.

### The Python binding and its contract suite

`crates/zmark-python` is a PyO3 extension module over the same safe
module as the other bindings (decision 0034), packaged as a wheel
named `zmark` with maturin and installed as `zmark._zmark` behind a
thin `zmark` package. The wheel is a build artifact and never checked
in.

```sh
cargo install --locked maturin@1.16.0
cd crates/zmark-python && maturin build --release --out ../../target/wheels
python3 -m venv target/py-venv
target/py-venv/bin/pip install --no-index --find-links target/wheels zmark
target/py-venv/bin/python -m unittest discover -s crates/zmark-python/tests
```

The contract suite mirrors the C contract test: byte-exact HTML for
plain and GFM rendering, a NUL byte rendering as the replacement
character, empty documents, unknown-extension rejection listing the
valid names, bundle/single composition and idempotence, documents that
outlive their options, and problem spans as byte offsets. It runs
against the wheel pip installed, so it tests exactly what a pip user
gets, not a source-tree import. A Python string is always valid
Unicode, so the C-only cases (null input, invalid UTF-8) are
unreachable from Python, as from Swift. `scripts/check.sh` builds the
wheel, installs it into a throwaway venv, and runs the suite on every
platform CI runs the gate on.

`test_stubs.py` checks the package's type information against the
installed module (decision 0060): `py.typed` and `_zmark.pyi` ship in
the wheel, and every public name, parameter, parameter kind and default
position in the stub matches the compiled module, in both directions.
It uses the standard library only, so the release workflow runs it on
every wheel and on the sdist with the rest of the suite.

### The mdast export fixtures

`crates/zmark-mdast` exports the zMark tree as an mdast (unist) tree
(decision 0037). Its test parses every fixture's input, exports,
serializes with `serde_json`, and requires the bytes to equal the
reference implementation's tree:

```sh
cargo test -p zmark-mdast
```

The fixtures under `tests/fixtures/` cover every CommonMark 0.31.2
spec example plus boundary probes (667 files), and the examples of the
tables, strikethrough, autolink, task list, footnotes, front matter
and math spec files (393 `ext-*` files, decision 0055). Their expected
trees were generated from `mdast-util-from-markdown@2.1.0`, with
remark's matching micromark and mdast extensions for the `ext-*`
files, by the checked-in generator:

```sh
cd crates/zmark-mdast/tools && npm ci && node gen-mdast-fixtures.mjs
```

The generator runs the reference over the spec examples and over the
probe inputs in `tools/probes/`, writing one JSON file per case, and
writes the outlines in `tests/generated.jsonl` again; the
reference version is pinned in `tools/package.json` and bumped
together with the fixtures. A legitimate, understood difference must
be recorded in `tests/differences.json` with a reason — the test
asserts both directions (a differing fixture must be listed there, and
every listed fixture must actually differ), so the list can neither
hide drift nor survive drift that is gone. Each listed case names a
group with a label and a reason, in the micromark differential's
format. Every CommonMark fixture but one matches byte for byte (a setext heading
after definitions, decision 0036); 50 of the extension fixtures are
listed, none labeled `zmark-bug`.

`tests/generated.jsonl` holds 1,600 documents strung together from pieces
of Markdown, each with an outline of remark's tree: every node with its
fields and its source offsets. The generator writes the outlines again
from the sources. They were picked from 97,000 generated documents, on
95,000 of which zMark and remark agreed. The shortest of the rest were
read one by one; there zMark agrees with cmark or the difference is a
quirk of remark's, such as an empty item inside an item after other text,
delimiter runs of three, and where an unclosed fence in a quote ends.

### The micromark differential

micromark is the parser behind remark, and its HTML compiler is a
direct function of its parse events, so its HTML stands in for the
events (zMark has no event stream to compare). The corpus
(`crates/zmark-ext/tests/micromark/cases.jsonl`, 1,755 cases) holds
micromark's HTML for every CommonMark spec example, plain and with
the GFM bundle, for the mdast probes, and for every example in the
tables, strikethrough, autolink, task list, tag filter, footnotes and
front matter spec files, each with the matching micromark extension.
It is generated by the checked-in, pinned generator:

```sh
cd crates/zmark-ext/tools/micromark && npm ci && node gen-micromark-cases.mjs
```

`cargo test -p zmark-ext --test micromark` renders every case with
zMark. Each difference is listed in `tests/micromark/differences.json`
under a group whose label says what kind of difference it is
(`interpretation`, `extension`, `reference-quirk`, `micromark-bug`,
or `zmark-bug`, which fails the test until fixed) and whose reason
says why. As with the mdast fixtures, the test holds both directions.
Decision 0052 records the groups.

### The cmark-gfm differential (M20)

cmark-gfm is the reference implementation of the GFM extensions. The
corpus (`tests/cmark-gfm/cases.jsonl`, 4,511 cases) holds the HTML that
cmark-gfm 0.29.0.gfm.13 (through `cmarkgfm` 2025.10.22, pinned in
`tools/cmark-gfm/requirements.txt`) renders with the tables,
strikethrough, autolink, task list and tag filter extensions on and raw
HTML allowed: 2,000 documents from a fixed-seed generator over a GFM
vocabulary (a quarter with footnotes on), the seed corpora of the
`to_html`, `parse_document` and `round_trip` fuzz targets, and 1,000
line-structured documents from a second fixed seed, each line an
indentation or container prefix, a block start or text, and a line
ending, which reach blank lines, lazy lines and definitions inside
nested lists and quotes (decision 0071). It is
generated by the checked-in generator:

```sh
python3 -m venv .venv && .venv/bin/pip install -r tools/cmark-gfm/requirements.txt
.venv/bin/python tools/cmark-gfm/gen_cases.py
```

`cargo test -p zmark-ext --test cmark_gfm` renders every case with
zMark's matching built-ins. cmark-gfm forks cmark at CommonMark 0.29
where zMark follows 0.31.2, so the two differ in places. Each
differing case is listed in `tests/cmark-gfm/differences.json` with
every cause it differs for, and each cause is a group with a label
(`interpretation`, `spec-version`, `reference-quirk`, `extension`,
`cmark-gfm-bug`, `reference-bug`, or `zmark-bug`, which fails the test
until fixed)
and a reason. As with the micromark differential, the test holds both
directions.

`tools/cmark-gfm/triage.py` finds a case's causes one at a time: it
shrinks the input to a minimal one that still differs, names the cause,
removes it from the case, and repeats until the outputs agree. Every
cause was then checked by hand against CommonMark 0.31.2, the GFM
specification, cmark 0.31.2 and commonmark.js 0.31.2. The first run
found four zMark bugs, all fixed with regression tests (the autolink
triggers changed emphasis flanking, a domain scan stopped at the end of
a line, a one-character URL host, a leading byte order mark), and one
place where zMark is deliberately stricter than cmark-gfm: the tag
filter checks every `<` in inline raw HTML, because cmark-gfm's
start-only check lets a `<script>` through after a comment's `--!>`.

### The CommonMark writer (M16)

`crates/zmark-writer/tests/` holds four suites. `round_trip.rs` and
`fuzz.rs` cover the core-only writer, `to_common_mark`. The other two
cover `to_common_mark_with`, the writer that keeps extension syntax
(decision 0058):

- `extensions.rs` runs every example of the CommonMark spec and of
  every built-in's spec file with its own extension, the GFM set,
  every built-in and none, through the unverified writer, so a spec
  example never leans on the writer's check. It runs the fuzz seed
  corpus through the checked writer, and generated documents from a
  pool of extension and core tokens under seven extension sets.
  `ZMARK_WRITER_FUZZ` sets how many documents each set gets (3,000 by
  default), `ZMARK_WRITER_SEED` picks another seed, and
  `ZMARK_WRITER_SHOW` prints the documents that needed the check. The
  test reports how many did.
- `loaded.rs` runs every example of the conformance kit's six
  behavior packages, whose nodes the writer copies from the source.

Each round trip renders the written text and compares it with the
original's HTML, then writes it again and requires the same text. A
long local run after changing the escaper:

```sh
ZMARK_WRITER_FUZZ=60000 ZMARK_WRITER_SEED=12345 \
  cargo test --release -p zmark-writer --test extensions seeded
```

### Cross-binding

Every binding must render the same documents byte for byte as the Rust
core. The case list (`tests/bindings/cases.jsonl`) holds the CommonMark
spec's 652 examples rendered plain, every built-in extension's spec
file rendered with that one extension enabled, the raw HTML spec files
rendered with their policy, and a few cases for the safe preset and
the nesting limit, and the conformance kit's six behavior packages
(each example rendered with its package loaded from memory) — 1411
cases, generated
from the checked-in spec files by `tools/gen_cross_cases.py` (the gate
regenerates in memory and requires the checked-in list to match, so a
spec change cannot leave stale cases).

A case can carry `settings` (`safe`, `raw_html`, `max_nesting`), which
every runner applies the same way: the safe preset first, then each
explicit setting. A case can also carry `packages`, the names of
conformance packages under `conformance/behavior/`: each runner reads
the package's `extension.toml` and `spec.md` and loads them from
memory, and such a case carries `expected`, its example's HTML, which
the driver requires the core's output to equal before comparing the
bindings with the core (decision 0059). The reference is `zmark-ffi`'s `cross_reference`
binary, which renders each case through the same safe surface every
binding calls. Each
binding's runner reads the cases, parses each one into a document, and
writes one JSON line per case with all four outputs: `html`, `json`
(the tree format), `mdast` and `commonmark` (decision 0060).
`tools/cross_binding.py` requires every binding's output in every
format for every case to equal the reference's:

```sh
cargo build --release -p zmark-ffi --bin cross_reference
python3 tools/cross_binding.py \
    --reference target/release/cross_reference \
    --node node \
    --python target/py-venv/bin/python \
    --swift bindings/swift/.build/debug/ZMarkCross
```

The runners are `crates/zmark-wasm/node-tests/cross.mjs` (the checked-in
WebAssembly build), `crates/zmark-python/tests/cross_binding.py` (the
installed wheel, the same venv the contract suite uses) and the Swift
`ZMarkCross` executable (built with the package the Swift binding gate
builds). `scripts/check.sh` runs the whole loop on every platform:
JavaScript and Python everywhere, Swift on macOS. The C ABI itself is
pinned by the C contract test's byte-exact cases, and the Swift runner
exercises that same ABI directly, so the native path is covered without
a second C driver; the reference binary is also the ABI's own render
path.

### Binding parity

`tools/parity.py` reads every entry point from the generated
`zmark.h` and requires a counterpart in every binding, or a stated
reason it needs none (decision 0060). It reads JavaScript's surface
from the generated `zmark.d.ts`, Python's from the stub the Python
suite checks, and Swift's from the public declarations, argument
labels included. It writes the table in `docs/bindings.md`;
`scripts/check.sh` runs it with `--check`, which also fails when the
table is stale:

```sh
python3 tools/parity.py          # check, and rewrite docs/bindings.md
python3 tools/parity.py --check  # check, and require the table current
```

`zmark-ffi/tests/outputs.rs` pins the outputs beneath every binding:
each format through the safe surface is byte for byte what the
exporter crates (and so the CLI) produce, after a parse and after an
update, and one-shot and document renders agree.

## Host extensions from each binding (m7-5)

The host-extension contract — declaring kinds and attrs, claiming
fenced blocks with `whole_line`/`columns` consumes and closing with
`close_line`, inline triggers, bracket triggers, render overrides and
post-processing, latched errors surfacing through `problems()` — is
pinned from Rust first
(`crates/zmark-ffi/tests/host_extension.rs`, nine tests), then
mirrored through each binding so the callback surfaces stay in step:

```sh
cargo test -p zmark-ffi --test host_extension          # Rust battery (9)
target/py-venv/bin/python -m unittest crates.zmark-python.tests.test_host_extensions  # Python (28)
node crates/zmark-wasm/node-tests/run.mjs              # JavaScript: 13 host checks of 28
cd bindings/swift && swift run ZMarkContract           # Swift: 9 host checks of 19
```

Python, JavaScript and Swift each expose a `HostExtension` plus
`Options.enable_host`; a hook that raises (Python exception, thrown
JavaScript exception, returned problem in Swift) latches and surfaces
through `problems()` exactly like every other hook failure.

Runnable examples render the same document — a `:::note` fenced block
plus a claimed `- TODO:` item — through each binding's surface:

```sh
python3 examples/bindings/notes.py       # needs the wheel in the venv
node examples/bindings/notes.mjs         # reads crates/zmark-wasm/pkg
cd bindings/swift && swift run ZMarkHostNotes
```

All three print byte-identical HTML; that is the m7-5 acceptance
demonstration.

## Known Differences

Against cmark, the reference implementation for plain CommonMark, every spec example matches byte for byte, and so does every differential case except in the ways that `crates/zmark-core/tests/differential.rs` checks case by case:

- a link to a dangerous URL, which zMark's renderer empties (decision 0010; the safe forms are compared instead);
- the places where cmark 0.31.2 departs from the specification's text and commonmark.js does not, where zMark follows the specification: a title with text after it on its line, and a line ending after a backslash in an angle-bracket destination (decision 0065); a lazy continuation line's leading whitespace, and a whitespace-only line after an empty list item's first line (decision 0066); code spans after an unmatched backtick run (decision 0082); and the closers of comments, instructions and CDATA sections, whitespace at the ends of an angle-bracket destination, and the order of escapes and character references (decision 0096).

Each has a regression fixture. The differences against the other references are listed case by case, each with a label and a reason, in files the tests read, so an unlisted difference fails the build:

- micromark's HTML: 188 cases in 24 groups, in `crates/zmark-ext/tests/micromark/differences.json` (decision 0052).
- remark's mdast trees for the GFM, footnote, front matter and math spec files: 49 cases in 16 groups, in `crates/zmark-mdast/tests/differences.json` (decision 0055).
- cmark-gfm's HTML with the GFM extensions: 220 cases in 21 groups, in `tests/cmark-gfm/differences.json` (decision 0064). cmark-gfm follows CommonMark 0.29, so most are core rule changes since then.

None of them is labeled a zMark bug. The built-in extensions' own choices of reference (cmark-gfm, comrak, GitHub's slugger) are listed in `docs/migration-guide.md`, "Known output differences".

## Results

All twelve targets run for three minutes each in the Fuzz workflow on
every pull request and every push to `main`, from their committed
seeds. The hour-long runs recorded so far:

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
- M16 (2026-12-01): `round_trip` (the writer's round trip, every
  built-in, the GFM set or none): 1 hour, 875,499 executions, 0
  crashes, 0 hangs, 0 OOMs, on the final code. Earlier runs found four
  bugs, each fixed with a regression test: a list item span past the
  end of the input after a tab, a code span of spaces and a line
  ending rendered two spaces short of cmark, a multi-line definition
  label written over two lines, and a nested emphasis marker chosen
  from the wrong neighbor.
- M11 (2026-11-23): no fuzz-target additions; the edit-sequence
  fuzzing the incremental milestone needed is the proptest battery
  in `crates/zmark-incremental/tests/properties.rs` (see the
  "Incremental reparsing (M11)" section above), whose first run
  found two real fallback-path bugs, both regression-tested.

Mutation testing, 2026-11-22 (release run; see "Mutation testing" above
for method and policy):

- 2308 mutants across the five core source files, full battery of
  `zmark-core` + `zmark-ext` tests per mutant, pinned proptest seed,
  zero timeouts: **1991 caught / 247 missed / 70 unviable — kill score
  88.96% of viable mutants**.
- Per file missed: `inline/mod.rs` 124, `parser/mod.rs` 76,
  `parser/leaf.rs` 33, `extension.rs` 12, `basic_html.rs` 2.
- Every survivor is explained: 137 by individual KILLABLE/EQUIVALENT
  verdicts (checked in with rationales at
  `docs/testing/mutation-survivors-0.1.0.json`), the remaining 110 by
  mutation class with the run-data patterns given above. 32 concrete
  kill-test candidates are recorded there for follow-up after 0.1.0.

Mutation testing, 2026-12-06 (M20; see "M20: the renderer, `zmark-ext`
and `zmark-incremental`" above):

- 1583 mutants across `basic_html.rs`, every `zmark-ext` source file
  and `zmark-incremental`'s `lib.rs`: **1351 caught / 88 missed / 72
  unviable / 72 timeouts**.
- All 160 survivors have individual verdicts in
  `docs/testing/mutation-survivors-M20.json`: 19 killed by new tests,
  1 fixed, 67 equivalent, 1 killable only by timing, 72 hangs. Two
  survivors led to bugs, both fixed with regression tests.
