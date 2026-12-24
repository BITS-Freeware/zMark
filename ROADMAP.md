# Roadmap

zMark is a CommonMark-conformant Markdown engine in Rust with a standard, loadable extension format. This roadmap ran from an empty repository to version 0.1.0 in nine milestones (M0 to M8, released), then continues past 0.1.0 with M9 onward. Each milestone ends with a **Done when** line, and a milestone is done only when that line is met and shown with real output from the same checks CI runs.

Priorities, in order, when they conflict: **correctness, then security, then speed, then features.** A faster engine that fails a spec example is a regression.

## Fixed Choices

These were set when the repository was created. Change one only with a decision record that explains why.

- **Language:** Rust, stable toolchain, edition 2024. The minimum supported Rust version is set in M0 and tested in CI.
- **License:** MIT OR Apache-2.0 (the Rust ecosystem's standard dual license), so the engine can be embedded anywhere.
- **Spec:** CommonMark 0.31.2 (`spec.txt`, 652 examples), vendored under `spec/` with its CC BY-SA 4.0 notice. When a newer spec is released, upgrading is a decision record and a milestone task, never a silent change.
- **No `unsafe` in the core.** Core crates use `#![forbid(unsafe_code)]`. If a later speed-up truly needs `unsafe`, it lives in a separate, optional crate with a decision record, Miri in CI, and its own fuzz target.
- **No regular expressions in parsing.** Hand-written scanners over bytes (with `memchr` allowed), so running time is predictable.
- **No network, file system or environment access from the core.** The core takes a `&str` and returns a document or output. Loading files is the CLI's job.
- **One engine for every platform.** The same core must run, with the same output, in browsers, JavaScript server runtimes (including edge runtimes with no threads and no file system), native apps on macOS and iOS, and scripting languages. So the core builds for `wasm32-unknown-unknown` with no extra features, keeps its WebAssembly size small (a budget is set in M0 and enforced in CI), and never depends on threads. Bindings are thin layers over one C-compatible API and one WebAssembly API; behavior never forks per platform.
- **Extensions are portable.** An extension written once in the standard format must work in every binding (see M6), so a document gives the same result whichever platform renders it.

## Architecture (Starting Point)

The design below is the starting point. Improve it where the work shows a better way, and record the change.

- **Parsing follows the spec's own two phases.** Phase 1 builds the block structure line by line; phase 2 parses inline content in each leaf block, using the delimiter-stack algorithm from the spec's appendix for emphasis and links.
- **The document is an arena tree.** Nodes live in one `Vec` and refer to each other by index, so there is no reference counting and no per-node allocation. Every node records its source span as byte offsets into the input, so tools can map output back to the source.
- **Text is borrowed.** Node text refers to slices of the input wherever possible (`Cow<'a, str>` only where the spec requires changes, such as entity and backslash handling).
- **Renderers walk the tree.** M2 ships the HTML renderer that matches the spec byte for byte. One exception, since decision 0088: one-call HTML renders each leaf block's inline content straight from the inline scan, held byte for byte to the tree path, with no extension registered or, since decision 0089, with extensions that declare they need no leaf's inline nodes (GFM's do), for every leaf they do not need in the tree. Later renderers: CommonMark (normalized Markdown out, so `format` is possible), a stable JSON form of the tree with a published schema, and an export to the widely used `mdast` tree format (unist), so existing JavaScript tree tooling can consume the engine's output during a migration.
- **Hooks for hosts.** Renderers accept per-node overrides from the caller (for example, rewrite a link, add a class, or render a node kind differently), so an application can customize output without forking the renderer.
- **Limits are part of the API.** Options include maximum nesting depth, maximum input size and maximum extension fuel, all with safe defaults. Hitting a limit gives a defined, documented result, never a panic.
- **Extensions hook into both phases** (block starts, block continuation, inline triggers, post-processing passes, and rendering of new node kinds). Built-in extensions use the same hooks as loaded ones.

### Crates

Names below are placeholders. Pick the final product name in M0 (check that it is free on crates.io and npm) and record it.

| Crate | Purpose |
| --- | --- |
| `core` | Parser, tree, options, limits, the extension API |
| `html` | HTML renderer and the URL and raw-HTML safety policy |
| `ext` | Built-in extensions (GFM and the rest) |
| `ext-loader` | Loading extensions in the standard format, including the WebAssembly sandbox (optional feature) |
| `cli` | The command-line tool: `render`, `check`, `ast`, `format`, `ext check` |
| `ffi` | A stable C-compatible API, the base for native bindings |
| `wasm` | Bindings for JavaScript through WebAssembly, with TypeScript types |
| `swift` (package) | A Swift package over `ffi`, shipped as an XCFramework for macOS and iOS |
| `python` | Python bindings (PyO3), built as wheels |
| `spec-harness` | Reads spec files in the CommonMark example format and runs them; used by the core, every extension, and third-party extensions |

## Milestones

### M0: Foundation

- Cargo workspace with the crates above as empty shells, `rust-toolchain.toml`, `rustfmt.toml`, `clippy.toml`, and `deny.toml` for `cargo-deny` (licenses, advisories, duplicate and banned crates).
- CI on GitHub Actions: `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-features` on Linux, macOS and Windows, the minimum Rust version build, `cargo deny check`, and `cargo doc` with warnings denied. Pin every action to a full commit SHA, and give workflows `permissions: contents: read`. Put the same checks in `scripts/check.sh`, and keep the script and CI identical.
- Vendor `spec.txt` for CommonMark 0.31.2 under `spec/`, with its license notice and the upstream commit it came from.
- The spec harness: parse spec files in the example format (the `example` fenced blocks with `→` for tabs), run each example through a render function, and report passed, failed and the failing example numbers by section. It must be usable by extensions and by outside projects, so give it a small public API and a test of its own.
- A spec test in the core that runs the harness and records the current pass count in a checked-in file (`spec/progress.json`), so CI fails if the count ever goes down.
- Decision records 0001-0005 (see [Decisions to Record](#decisions-to-record)).

**Done when:** CI is green on all three systems, and the harness runs all 652 examples and reports the pass count (zero is fine here).

### M1: Block Structure

- Phase 1 of the spec: thematic breaks, ATX and setext headings, indented and fenced code blocks, HTML blocks (all seven kinds), link reference definitions, paragraphs, blank lines, block quotes, list items and lists (tight and loose), with tab handling exactly as specified.
- The arena tree with source spans, and a debug printer for the tree used in tests.
- Unit tests for each block kind and each tricky rule (lazy continuation, list-item indentation, the end conditions of HTML blocks), separate from the spec examples.

**Done when:** every example in the block sections of the spec passes (inline content may still be rendered as plain text where an example has none), and `spec/progress.json` records it.

### M2: Inline Content and Full Conformance

- Phase 2: backslash escapes, entity and numeric character references (the full HTML5 entity table, generated at build time from a vendored JSON file, not hand-copied), code spans, emphasis and strong emphasis with the delimiter algorithm, links and images (inline, full, collapsed and shortcut references, with link label normalization by Unicode case fold), autolinks, raw HTML, hard and soft line breaks.
- The HTML renderer, matching the spec's output byte for byte, including its URL-escaping rules.

**Done when:** all 652 spec examples pass, with no example skipped or special-cased, on all three systems.

### M3: Hardening

- **Pathological inputs.** Port the reference implementation's pathological tests (deep nesting, many unclosed brackets and delimiters, long runs of backticks, nested block quotes and lists, huge link reference tables) and add more. Each runs under a time limit and must scale linearly; add a test that measures time at sizes n and 10n and fails if the ratio is far above 10.
- **Fuzzing.** `cargo-fuzz` targets for the parser, the HTML renderer, the CommonMark renderer once it exists, and the spec harness. A short fuzz run (a few minutes per target) in CI, and a long run you start locally after each milestone. Keep the corpus in the repository, minimized. Every crash becomes a regression test.
- **Property tests** with `proptest`: no input panics; output HTML is well-formed (balanced tags) for every input; rendering is deterministic; spans always lie inside the input and nest properly.
- **Differential tests** against the reference C implementation (`cmark`, installed from a package manager in CI and locally): generated and fuzzed inputs must render identically, except for documented, intentional differences.
- **Safety policy and limits.** Default URL policy that drops `javascript:`, `vbscript:`, `file:` and non-image `data:` URLs; a raw-HTML policy (`escape`, `omit` or `allow`) with a safe default; the nesting and size limits. Write `docs/security-model.md`: the threat model, each default and why, and what a caller must still do.
- **Regression corpus:** `tests/regressions/`, one file per bug found, each with a comment saying what it caught.

**Done when:** the pathological suite passes with linear scaling, every fuzz target has run for at least one hour locally with no findings (output recorded in `STATUS.md`), the property and differential suites pass in CI, and `docs/security-model.md` exists.

### M4: Speed

- A benchmark suite with `criterion` over a fixed corpus: the spec itself, a large real-world style document set you generate and check in (or fetch by a pinned script with a checksum), and the pathological inputs.
- Comparisons against `pulldown-cmark`, `comrak` and `cmark` in a benchmark-only crate, with results written to `docs/benchmarks.md` including the machine, toolchain and date.
- Instruction-count benchmarks (for example with `iai-callgrind` on Linux) in CI, so a change that makes the engine slower than a set threshold fails CI. Wall-clock numbers stay local, because shared CI machines are too noisy for them.
- Profile and optimize: avoid per-node allocations, scan with `memchr`, keep hot paths branch-light. Every optimization keeps the spec suite at 652 of 652.

**Done when:** throughput on the benchmark corpus is at least that of `pulldown-cmark` on the same machine (or the gap and its reason are recorded in a decision record), and the instruction-count check runs in CI.

### M5: Extension API and Built-In Extensions

- The extension API: hooks for block starts and continuation, inline triggers, post-processing passes over the tree, new node kinds with their own renderers, and options. Built-in extensions use only this public API.
- Built-in extensions, each with its own spec file in the example format and run by the harness: GitHub Flavored Markdown (tables, strikethrough, extended autolinks, task list items, the disallowed raw HTML filter; use the GFM spec's own examples), footnotes, front matter (YAML/TOML blocks kept as raw text; parsing them is out of scope), heading IDs, and definition lists.
- Extensions must never change how plain CommonMark parses: with no extensions enabled, the spec suite is still 652 of 652, and each extension's spec file includes examples showing that ordinary Markdown is unchanged.
- Start `docs/extensions/` with a guide to the API.

**Done when:** every built-in extension's spec file passes, the GFM spec examples for the GFM extensions pass, and the CommonMark suite is still 652 of 652 with all extensions off.

### M6: The Loadable Extension Format

This is what makes the engine more than a parser: one standard way to describe an addition to Markdown, so any tool using the engine can check, process and render it.

- **The format, versioned (v1)**, specified in `docs/extensions/format.md`. An extension is a directory or archive containing:
  - `extension.toml`: name, version, format version, description, license, the node kinds it adds (each with a schema for its attributes), which hooks it uses, its options, and which other extensions it conflicts with or must run after;
  - `spec.md`: its examples in the CommonMark example format, which are its conformance tests;
  - its behavior, in one of three tiers, chosen so an extension works everywhere the engine runs:
    1. a **declarative definition** in the manifest for the common patterns (delimited inline spans like `==highlight==` or `[[wiki links]]`, fenced or container blocks with a name like `:::note`, attribute blocks, inline and block math delimiters, simple replacements). The engine interprets these itself, so they work identically in every binding, including WebAssembly in a browser or edge runtime. Make this tier as expressive as it safely can be, since it is the portable one.
    2. a **WebAssembly component** with an interface defined in WIT, for logic the declarative tier can't express, where the host can run a sandbox (native builds and the CLI);
    3. a **host extension**: the same manifest and spec file, with the behavior supplied as callbacks from the binding's language (JavaScript, Swift or Python) through a defined interface, for hosts that can't run a sandbox (WebAssembly builds) or need application data (such as resolving a link to another document).
  - The same `spec.md` must pass whichever tier implements an extension, and the conformance kit checks that.
- **The sandbox.** WebAssembly extensions run in `wasmtime` (behind the `ext-loader` crate's optional feature, so the core stays small) with no imports beyond the defined interface: no file system, network, clock or randomness. Each call has a fuel limit and a memory limit; running out gives a defined error, not a hang. Record the `wasmtime` choice in a decision record, with its security track record.
- **Checking.** `cli ext check <path>` validates the manifest against the format's schema, checks for conflicts with other loaded extensions, and runs the extension's `spec.md`. `cli check <file> --ext <path>` parses a document with extensions and reports problems (unknown node kinds, broken references, limit hits) with source spans.
- **Examples** under `examples/extensions/`: at least two declarative extensions and two WebAssembly ones (one in Rust, one in another language that compiles to a component), each passing `ext check`.
- **A conformance kit:** the harness plus a set of format tests that any other implementation of the extension format could run.
- Fuzz the manifest parser and the WebAssembly boundary, and add hostile example extensions (infinite loops, memory hogs, malformed output) to the test suite, each stopped cleanly.

**Done when:** `docs/extensions/format.md` specifies v1 completely, all example extensions pass `ext check`, the hostile extensions are all stopped by their limits in tests, and the fuzz targets for the format have run for an hour with no findings.

### M7: Bindings Everywhere

- The C-compatible API (`ffi`): opaque handles, explicit ownership, UTF-8 in and out, no panics across the boundary (every entry point catches and returns an error code), a generated header with `cbindgen`, and its own tests in C.
- WebAssembly for JavaScript (`wasm-bindgen`) with TypeScript types, tested in CI in Node and in a headless browser, plus a test that it loads and runs in a WebAssembly-only environment with no threads, file system or Node APIs. Enforce the size budget.
- A Swift package over `ffi`, built as an XCFramework for macOS and iOS, tested on macOS in CI (and on the iOS simulator where CI allows).
- Python bindings (PyO3 with `maturin`), tested in CI.
- Host extensions (M6 tier 3) and render overrides working from JavaScript, Swift and Python, each with an example.
- **One output everywhere:** a cross-binding test runs the full CommonMark suite and every built-in extension's spec through each binding and compares the output with the Rust core's, byte for byte.
- The `mdast` export, with tests against the reference JavaScript implementation's trees for the spec examples (differences documented).

**Done when:** every binding passes the cross-binding suite in CI, and the WebAssembly build is within its size budget.

### M8: Tools and 0.1.0

- The CLI: `render` (HTML, CommonMark, JSON, mdast), `check`, `ast`, `format` (normalized CommonMark out; round-trip tests show `format` is idempotent and preserves the rendered HTML), `ext check`.
- The JSON tree format, with a published JSON Schema and tests that every output validates against it.
- A migration guide for projects moving from other engines (markdown-it, marked, micromark/remark, python-markdown, league/commonmark, cmark): option mappings, extension equivalents, and the known output differences.
- Mutation testing with `cargo-mutants` over the core; investigate surviving mutants and add tests until the survival rate is recorded and low, with the remaining survivors explained in `TESTING.md`.
- Line coverage over 95% for the core and HTML crates with `cargo-llvm-cov`, reported in CI.
- API docs for every public item (`#![deny(missing_docs)]`), `CHANGELOG.md`, and a complete `TESTING.md`.
- A security review of your own: read every public entry point and every limit again, and write what you checked in `docs/security-model.md`.

**Done when:** every check above passes in CI, `TESTING.md` describes every suite as it really runs, and the `v0.1.0` tag is pushed. Publishing to crates.io, npm, PyPI or a Swift package registry needs the maintainer's accounts, so stop and ask for that step in one line; don't publish yourself.

## Decisions to Record

Write these in M0 under `docs/decisions/`, numbered from 0001, one file each, in the shape: Context, Decision, Consequences.

- 0001 Language and license (Rust; MIT OR Apache-2.0), and why AGPL was not chosen for a library.
- 0002 Product and crate names.
- 0003 Spec version and how spec upgrades happen.
- 0004 Tree representation (arena, spans, borrowed text).
- 0005 Test strategy summary, pointing to `TESTING.md`.

Later decisions are numbered on from there.

## After 0.1.0

What was out of scope until 0.1.0 is now planned below: syntax highlighting is M10, incremental reparsing is M11, the editor surface is M12, the raw HTML policies and limits are M13, the known gaps are M14, and the beta release is M15. M16 to M22 complete what is already promised and lead to 1.0. A language server and any new language binding stay unplanned (see "After M22").

## M9+: Post-0.1.0 Roadmap

The 0.1.0 release is tagged. Work below runs under the same priorities
(correctness, then security, then speed, then features) and the same
rules as M0–M8: every behavior change gets tests, decisions get records
in `docs/decisions/`, and `scripts/check.sh` stays identical to CI.

### M9: Close the ext coverage gaps

TESTING.md, "Coverage" records the crates left below the core's bar at
the 0.1.0 release. The core/html gate itself does not change, but these
files should earn their way up:

- `zmark-ext/src/front_matter.rs` (~47%): the delimiter-scan and
  document-start paths are only partly exercised. Tests for: no front
  matter at all; front matter at byte 0 only; the YAML and TOML
  delimiters; an unclosed block; a delimiter line inside the block that
  looks like a closer but is not; interaction with options.
- `zmark-ext/src/tagfilter.rs` (84%), `autolink.rs` (~90%),
  `deflists.rs` (~87%): the missed lines are the edge branches — add
  targeted examples per branch from their spec files.
- `zmark-ext-loader/src/error.rs` (~48%) and `src/package.rs` (~55%):
  the error-display and package-edge paths.
- `zmark-ext-loader/src/sandbox.rs` and `src/adapter.rs` (0% in the
  default-features measurement): they are behind the `sandbox` feature,
  whose tests never ran in the coverage job. Decide and record (a
  decision record) whether CI measures with `--all-features` (compiles
  wasmtime on every coverage run, slower) or adds a separate lane;
  either way `tests/sandbox.rs`, `tests/adapter.rs` and
  `tests/hostile.rs` must show in the numbers.
- After the tests land: raise the gate in `tools/check_coverage.py`
  for `zmark-ext` once the achieved numbers are known (start at 90%),
  and update TESTING.md's coverage section.

**Done when:** every file above measures 90% or better (sandbox and
adapter under the chosen feature lane), the CI gate for `zmark-ext`
is raised to the achieved level, and TESTING.md quotes the new numbers.

### M10: Syntax highlighting

Highlight fenced code blocks in the HTML renderer, behind an option so
the default output stays byte-identical to the spec suite:

- Investigate `syntect` (the Rust standard) vs. a tree-sitter grammar;
  record the choice and its dependency/security review in a decision
  record. Prefer a solution that works on `wasm32-unknown-unknown`, or
  document why the wasm build opts out.
- API: `Options` gains a highlighting setting (off by default; theme
  and language-map overrides); the HTML renderer emits `<code>` spans
  with class-based tokens (no inline styles unless asked).
- Correctness rules: unknown languages render as plain code, never an
  error; highlighting never changes any other part of the document; a
  highlighted render is still safe HTML — everything the highlighter
  does not own is escaped as before.
- Tests: unit tests per token class, a differential check that with
  highlighting off nothing changes, and the wasm size budget
  re-checked if the wasm build includes the feature.

**Done when:** highlighting is on in the CLI with a flag, off by
default in the library API, the full battery stays green with it both
on and off, and the decision record names the chosen engine with its
wasm story.

### M11: Incremental reparsing for editors

The editor use case (the main consumer) re-renders on every keystroke:

- Parse-time incrementality: given the previous parse's block
  structure, reparse only the blocks whose source spans changed
  (line- or byte-diff based), keeping the arena tree and re-running
  inlines only inside changed leaves. The block structure above and
  below an edit must be provably unchanged — with tests that mutate
  random spans and compare full parses against incremental ones.
- Inline incrementality where profitable (one paragraph's delimiter
  stack, not the document's).
- The API shape must work from every binding: an update call taking
  (previous document, new source) and returning the new document plus
  a changed-spans list for renderer patching. No threads, no global
  state; the wasm size budget still holds.
- Benchmarks: edit-a-typical-document scenarios at 10 KiB–1 MiB with
  before/after numbers in `docs/benchmarks.md`.

**Done when:** for a fuzzed corpus of edit sequences, incremental
parses are byte-identical to full parses, the benchmark shows a
measured win (numbers recorded), and the API is exercised from at
least the JavaScript binding. *Status (2026-11-23, closed):* met for
the corpus and the benchmark — the fuzzed corpus is the proptest
battery in `crates/zmark-incremental/tests/properties.rs` (seeded,
regression file checked in; found and fixed two real fallback-path
bugs) plus the 24-case differential corpus, all asserting
value-identity with a full parse through a lockstep oracle; the
measured win is recorded in `docs/benchmarks.md` (update 2.24x/2.27x
faster than a full parse in the chained-edit benchmark). The
JavaScript-binding exercise is **not** in 0.2.0: the incremental
API stayed Rust-side (the wasm binding deliberately ships without
the engine, decision 0044), and the milestone's binding-shaped
`Editor::update` call is exercised from Rust instead. Extending the
C ABI and the JS glue to the update call became the first part of
M12.

### M12: Editor-ready (0.3.0)

Three parts, aimed at the main consumer — a Markdown editor whose
renderer runs as JavaScript in browsers and as JavaScriptCore inside
native apps — plus the shared-source users the C ABI serves:

- Editor update surface: expose `Editor::update` through the C ABI as
  `zmark_update` over a retained previous-document handle (the parse
  entry points keep their ownership rules; the update call reuses the
  handle's options and its retained source as the old source),
  returning the new document plus the changed spans, and through the
  JavaScript binding on wasm. Measure the wasm binary size against the
  budget in decision 0029 and record the measurement in a decision
  record. A JavaScript test applies edit sequences through the binding
  and compares every step's HTML against a full parse of the same
  source.
- Built-in extensions for math (`$…$` inline spans), wiki links
  (`[[target|label]]`), highlight marks (`==…==` → `<mark>`) and smart
  typography (curly quotes, dashes and ellipses), each following the
  declarative tier's semantics and each with a spec examples file in
  the same shape as the existing ones. (Smart typography follows the
  reference's smart punctuation instead, decision 0051.)
- A side-by-side differential test against micromark (parse events)
  and remark (mdast tree) output on a checked-in fixture corpus, with
  every difference from those tools documented in a decision record —
  differences that are spec-conformant interpretations, extensions,
  or bugs on either side are labeled as such.

**Done when:** the C ABI update entry and the JavaScript binding both
pass their edit-sequence tests (JS edits byte-identical to full
parses), the wasm size budget is re-measured and holds, the four
built-ins pass their spec files and leave the default output
byte-identical when disabled, the differential corpus runs against the
real tools in CI-adjacent form with every difference documented, and
`scripts/check.sh` stays identical to CI and green.

### M13: Raw HTML policy and limits

Decision 0010 planned `escape` and `omit` raw HTML policies and left
room for optional limits. This milestone delivers them without
changing any default:

- A raw HTML policy on the renderer: `allow` (the default, byte for
  byte as the specification requires), `escape` (raw HTML as visible
  text) and `omit` (each HTML block and inline literal replaced with
  `<!-- raw HTML omitted -->`), checked against comrak's and cmark's
  output for the same policies.
- An optional nesting limit, under which a container marker past the
  limit stays text, and an optional input size limit, which the
  entry points that can fail enforce.
- A one-call safe preset for untrusted Markdown.
- All of it in the C ABI, the Python, JavaScript and Swift bindings
  and the CLI, with spec files for both policies, property tests, a
  differential test against cmark's safe mode and cross-binding cases.

**Done when:** `spec/raw_html/escape.md` and `spec/raw_html/omit.md`
pass, every other spec example is unchanged under every policy, the
property tests show no raw tag survives `escape` or `omit` and the
nesting limit bounds the depth, every binding passes the cross-binding
cases for the policies and limits, the wasm size budget holds,
decision 0054 records the design, `docs/security-model.md` describes
it, and `scripts/check.sh` stays identical to CI and green.

### M14: Close the known gaps

Two gaps remain from the earlier milestones. The mdast export knows
only the core node kinds, so remark's GFM trees are not compared
(decision 0052), and footnotes send every incremental update to a full
parse (decision 0050). This milestone closes both:

- Extension nodes in the mdast export, mapped to remark's nodes where
  remark has them and to nodes that name their HTML where it does not.
- The mdast fixtures extended with the GFM, footnotes, front matter
  and math spec files run through remark, every difference listed
  with a label and a reason, as the micromark differential lists them.
- A fast incremental path for footnotes, proven against full parses by
  the update sweep and the property battery, with the benchmark
  measured.

**Done when:** the mdast fixtures pass with every difference labeled
and none labeled `zmark-bug`, the update sweep and property battery
pass with footnotes registered, the benchmark shows footnote updates
faster than a full parse, footnote HTML is unchanged, decisions 0055
and 0056 record the design, and `scripts/check.sh` stays identical to
CI and green.

### M15: Prepare the beta release

Nothing has been published yet. Versions 0.1.0 and 0.2.0 are only
tags. The first public release is a beta, `0.3.0-beta.1`, and this
milestone makes every package ready to publish without publishing
any, since publishing needs the maintainer's accounts and go-ahead.
It covers:

- A decision on the beta's version number in each registry and on
  what the beta promises to keep stable.
- Every published crate packages cleanly. That covers versioned
  workspace dependencies, metadata, a README for each crate, the
  license texts, docs.rs settings, and test fixtures and tooling left
  out of the package. `cargo package` runs over the workspace in
  `scripts/check.sh`.
- The Python package `zmark`: metadata, an sdist, and wheels for
  Linux, macOS and Windows.
- The npm package `@bits-freeware/zmark`, made from the wasm glue,
  with its own README and a test that loads it from the packed
  tarball.
- A release workflow that builds every artifact on a version tag and
  on pull requests that change it. It publishes nothing and keeps
  read-only permissions.
- `RELEASING.md`, which gives the publishing steps in order.
- README install instructions, and a CHANGELOG entry for the beta.

**Done when:** `cargo package` succeeds for every published crate,
the Python sdist and wheels build and pass the contract suite, the
npm tarball passes the binding tests, and the release workflow is
green on its pull request. The version is
`0.3.0-beta.1` everywhere, decision 0057 records the release shape,
and `scripts/check.sh` stays identical to CI and green. Publishing
itself waits for Mahler.

## M16+: Completing the Engine

M15 makes the engine ready for a public beta. The milestones below
complete what the Fixed Choices and the earlier milestones already
promise, and then freeze the result as 1.0. They add no new syntax,
no new output format and no new tool. Each one closes a gap that a
2026-12-01 review of `main` found between what this file promises and
what the code does:

- The CommonMark writer (`zmark-writer`) exists, but the CLI has no
  `format` command and no `render --format commonmark`, which M8
  promised, and the writer drops the syntax of every extension node.
- The Fixed Choices say an extension written once works in every
  binding. Only Rust and the CLI can load an extension package today:
  the C ABI, and so Swift, Python and JavaScript, can register
  built-ins and host callbacks but not a declarative package.
  Declarative, sandboxed and host extensions also send every
  incremental update to a full parse (decision 0050).
- The bindings expose HTML, problems, spans and updates. The JSON
  tree, the mdast export and the CommonMark writer are reachable only
  from Rust and the CLI, so an editor in the browser cannot read the
  tree. Decision 0044 tells browser pages to highlight code through a
  host hook against the `CodeHighlighter` contract, but no binding
  exposes that hook.
- M7 asked for the wasm binding to be tested in a headless browser.
  It is tested in Node only, and never in JavaScriptCore, where the
  main consumer's native apps run JavaScript. The Swift package is
  built for the iOS simulator but its contract suite runs on macOS
  only.
- The linear-time tests cover the core only, not the built-in
  extensions. No fuzz target covers the writer, incremental updates,
  the two exports, the raw HTML policies or the host extension
  boundary. The differential test on generated input runs against
  cmark for the core only; the GFM extensions are checked against
  their spec files and fixed batteries.
- The engine runs about 2.6 times slower than pulldown-cmark, and
  decision 0013 names where to start. The wasm module is 3,813 bytes
  under its gzip budget, so every milestone above that adds to the
  module will need the budget raised (decision 0029) unless the module
  shrinks.

Stale facts in the documentation (the migration guide, TESTING.md's
known differences and budget figures) belong to M15's documentation
review, not to these milestones.

### M16: The CommonMark writer, finished

M8 promised `format` and `render --format commonmark`, with round
trips that are idempotent and keep the rendered HTML. The writer
passes those tests for the seventeen core node kinds, but the CLI
never wired it in, and a document with a table or a footnote loses
that syntax when it is written back.

- `zmark format FILE` (normalized CommonMark to standard output, or
  `--write` to replace the file) and `zmark render --format
  commonmark`, with the same `--builtin` and `--ext` options as
  `render`.
- The writer emits every built-in extension's own syntax: tables
  (with alignment), strikethrough, task list items, footnote
  references and definitions, front matter (verbatim), description
  lists, math, wiki links and highlight marks. Autolinks, heading
  identifiers and smart typography add no syntax and need no change.
- For a loaded or host extension node the writer has no rule for, it
  copies the node's source span verbatim, so no text is lost. Record
  in a decision whether a declarative manifest may also describe how
  its node is written.
- Round-trip tests over the CommonMark spec, every built-in
  extension's spec file and the fuzz seed corpus: `format` is
  idempotent, and the HTML of the formatted document equals the HTML
  of the original, with the same extensions enabled.
- A cargo-fuzz target for the round trip with extensions on (the
  writer's seeded token test covers the core only).
- `zmark-writer` stays unpublished in the beta (M15) because of these
  gaps; publish it with the other crates once this milestone lands.

**Done when:** `format` and `render --format commonmark` run in the
CLI, the round-trip tests pass for every spec file with extensions on
and off, the round-trip fuzz target has run for an hour with no
findings, and `scripts/check.sh` stays identical to CI and green.

### M17: Portable extensions in every binding

The Fixed Choices make the declarative tier the portable one: an
extension written once in the standard format must work in every
binding, including WebAssembly in a browser. This milestone makes
that true, without giving the core any file system access.

- Load an extension package from memory in the C ABI, Swift, Python
  and JavaScript: the host passes the manifest and `spec.md` text,
  and the binding registers the declarative extension it describes.
  Wasm components stay native-only (the sandbox needs wasmtime).
- Size in the browser: the manifest parser is the cost. Measure it,
  and record in a decision whether the wasm module parses TOML or
  takes a compiled form of the manifest that `zmark ext compile`
  writes. Raise the budget per decision 0029 only with the
  measurement.
- Incremental updates with loaded extensions: declarative extensions
  declare the `Incremental` class their constructs allow (most are
  block-local by construction), and sandboxed components (in their
  manifest) and host extensions can declare one too, with full parse
  as the default. The update sweep and the property battery run with
  a declarative package, a sandboxed component and a host extension
  registered.
- Option values for host extensions, which decision 0035 left for
  this point.
- The conformance kit's six behavior packages run through every
  binding as cross-binding cases, so each binding is checked against
  the same `spec.md` the Rust loader passes.

**Done when:** every binding loads the conformance kit's declarative
packages from memory and passes their spec files byte for byte with
the Rust output, incremental updates with a declarative extension, a
sandboxed component and a host extension registered match full
parses, the wasm size budget holds
(or is raised in a decision with the measurement), and
`scripts/check.sh` stays identical to CI and green.

### M18: One surface in every binding

Bindings are thin layers over one API, and behavior never forks per
platform. Today the bindings reach only part of that API.

- The JSON tree, the mdast export and the CommonMark writer in the C
  ABI, Swift, Python and JavaScript, each returning a string, with
  the same options the CLI takes. Measure the wasm cost of the
  exporters and record it; if they cannot fit the budget, record
  which output the browser build leaves out and why.
- A code-highlighter callback in every binding, implementing the
  `CodeHighlighter` contract, so a browser page can highlight fenced
  code with its own highlighter as decision 0044 says it can. Native
  builds keep the built-in syntect engine.
- Type information for Python (`.pyi` stubs and `py.typed`), checked
  in CI against the compiled module, as the TypeScript types already
  are against the wasm glue.
- A parity check: a test that lists every C ABI entry point and fails
  if a binding has no counterpart, and a table in the docs generated
  from it.
- The cross-binding suite compares every output, not only HTML.

**Done when:** every binding produces the HTML, JSON tree, mdast and
CommonMark output for the full cross-binding suite byte for byte with
the Rust core (less any output a decision leaves out of the browser
build for size), a JavaScript test highlights a fenced block through the
callback, the parity check passes, and `scripts/check.sh` stays
identical to CI and green.

### M18a: The extension system carries an application's own rules

An application keeps its own syntax, markup and sanitizing through
extensions, never through features in the engine for it. Measured
against the first adopter's list (tags, variables, link rewriting,
embeds, its own footnote markup, a sanitizer allowlist, front matter),
the extension system had gaps (decision 0061).

- Render any core or extension node kind through a hook that may
  decline, with each node rendered once whatever the hooks decide.
- Claim a whole inline span from a trigger as one node.
- Hooks at the start and end of every render.
- All of it, and the front matter delimiter, for host extensions in
  C, Swift, Python and JavaScript, with offsets in each language's own
  string units.
- What belongs in any engine: an `id_prefix` option for heading and
  footnote ids, and UTF-16 change spans in JavaScript.

**Done when:** a neutral example of each adopter need passes through
the Rust API and every binding's contract suite, the C header and the
wasm package are regenerated within the size budget, and
`scripts/check.sh` stays identical to CI and green.

### M19: Tested where it runs

The main consumer renders in browsers and in JavaScriptCore inside
native apps. Those runtimes, not Node alone, are what must pass.

- Run the wasm contract and cross-binding suites in Chromium, Firefox
  and WebKit through Playwright, in CI.
- Run them in WebKit as a native app embeds it: a WKWebView on macOS
  and on the iOS simulator, where the main consumer's apps render. (Added
  from that consumer's review: it renders in a WKWebView, not a bare
  `JSContext`.)
- Establish whether WebAssembly is available in a bare `JSContext` (a
  small Swift harness on macOS and on the iOS simulator). Where it is
  not, record in a decision that native apps use the Swift binding, and
  prove with the cross-binding suite that both give the same output.
- Run the Swift contract suite on the iOS simulator, not only build
  for it.
- Run the wasm suite in a runtime with no file system, no network and
  no Node APIs (Deno with no permissions granted), standing in for
  edge runtimes. The module never starts threads, so it needs none.

**Done when:** the wasm suites pass in all three browser engines, in
WKWebView on macOS and the iOS simulator, and in Deno without
permissions, the JavaScriptCore question is answered
by a test and recorded in a decision, the Swift suite passes on the
iOS simulator, all of it runs in CI, and `scripts/check.sh` stays
identical to CI and green.

### M20: Hardening the newer surfaces

M3 hardened the core. The extensions, the incremental engine, the
exports, the raw HTML policies and the binding boundaries came later
and have not had the same treatment.

- Linear-time tests for every built-in extension, with the same n and
  10n rule as the core: wide and long tables, many footnote
  references and definitions, long runs of autolink candidates,
  quotes and dashes, dollar signs, `[[` and `==`, deep description
  lists, and many headings with the same text.
- Fuzz targets for incremental updates (random edit sequences checked
  against full parses), the JSON and mdast exports, the safe preset
  (no raw tag survives `escape` or `omit`), loading a package from
  memory (M17) and the host extension boundary in the C ABI. Each runs
  in the CI fuzz job and for an hour locally, with results recorded
  in `TESTING.md`.
- A differential test against cmark-gfm on generated and fuzzed input
  with the GFM extensions on, as M3 did against cmark for the core,
  with every difference labeled as decision 0052 labels them.
- Mutation testing extended to the HTML renderer, `zmark-ext` and
  `zmark-incremental`, with survivors explained in `TESTING.md`.
- A security review of every surface added since 0.1.0, written into
  `docs/security-model.md`.

**Done when:** the linear-time tests pass for every built-in, every
new fuzz target has run for an hour with no findings, the cmark-gfm
differential passes with every difference labeled and none labeled
`zmark-bug`, mutation results are recorded, the security model covers
every surface, and `scripts/check.sh` stays identical to CI and green.

### M21: Speed and size

Speed is the third priority, and the editor pays for it on every
keystroke. The wasm module pays for every byte on every page load.

- Re-profile, then work from decision 0013's starting points: the
  arena's node storage (kind, owned strings and child vectors per
  node) and paragraph line joining. Aim to halve the gap to
  pulldown-cmark, and record what remains and why.
- Measure updates on large documents with heading identifiers, whose
  whole-tree pass runs on every update, and with footnotes. Make them
  proportional to the edit where the measurement shows it matters.
- Shrink the wasm module without removing features, so it has room
  under the gzip budget again after M17 and M18.
- Every change keeps the spec suite at 652 of 652 and the
  instruction-count baseline is refreshed to lock the gains in.

**Done when:** `docs/benchmarks.md` shows the new throughput against
pulldown-cmark, comrak and cmark on the same machine, update times on
the large-document scenarios are recorded before and after, the wasm
module has measurably more headroom than before M21, and
`scripts/check.sh` stays identical to CI and green.

### M22: 1.0

The beta (M15) publishes the packages and says what may still change.
1.0 promises that nothing will, until 2.0.

- Review the public API of every published crate and binding once
  more, using what beta users reported, and make the last breaking
  changes before the freeze.
- Stability promises, each in a decision: the Rust API (semver,
  checked by `cargo-semver-checks` in CI), the C ABI (a versioned
  header and an ABI check in CI), the JSON tree format
  (`zmark/tree@1`), the extension format v1, and the MSRV policy
  from decision 0053.
- The C library as a release artifact: the header, static and shared
  libraries for Linux, macOS and Windows, and a `pkg-config` file, so
  other languages can bind to the C ABI without building from source.
- The Swift package as a binary XCFramework release, and listing it
  where Swift developers look for packages.
- `RELEASING.md` extended with the release cadence, how security
  fixes are released, and how long each release line is supported.

**Done when:** the API review is recorded, every stability promise is
checked in CI, the release workflow builds every artifact including
the C library and the XCFramework, and the `v1.0.0` tag is pushed.
Publishing 1.0 needs Mahler's go-ahead, as every release does.

### After M22

No new language binding is planned. The engine reaches Rust, C,
Swift, Python and JavaScript, which covers the main consumer on every
platform it runs on, and M22's C library lets any other language bind
to the C ABI without one. A binding (Go, PHP, Ruby, Kotlin or another)
is warranted when a named consumer needs it; add it then, with the
same milestone shape, and run it through the cross-binding suite.
Kotlin for Android is the first candidate if the editor ships there.

A language server, new syntax, and new output formats are new
features, not completion, and stay out of this roadmap.

## M23+: Toward the Top of the Charts

The cross-engine battery
([Markdown-Bench](https://github.com/BITS-Freeware/Markdown-Bench)) puts
zMark at 240 MiB/s on READMEs in CommonMark and 172 with GFM, against
375 and 364 for pulldown-cmark's SIMD build; a 98-byte comment takes
1.4 µs against 0.65. The 2026-12-16 audit removed the concentrated
costs, so what remains is spread out: 1.24 times pulldown-cmark's
instructions and about 1.8 times its mispredicted branches, with GFM
adding 25% where it adds 1% to pulldown-cmark. The milestones below
are ordered by the gain each is expected to bring to the chart it
targets. Every one is internal to the engine or an addition the 1.0
promises allow; none changes `Node`, the C ABI, or the bindings'
existing calls. They land after the `v1.0.0` tag, as 1.x releases.

Every milestone keeps the same gates: HTML byte-identical on the audit
harness's documents, the spec at 652 of 652, the incremental update
sweep, the extension hooks' behavior, the wasm budget, and
`scripts/check.sh` green. Each one ends with a measurement on the
battery harness (instruction counts on the fixed 256 KiB document,
simulated branch mispredictions, the 120 timed READMEs, the comment,
and the per-construct micro documents against pulldown-cmark), recorded
in its decision, and work stops there until Mahler has seen the
results.

### M23: Fixed cost and allocation shape

- Build each extension set's dispatch tables, kind declarations,
  stream lists, and block-start bytes once per `Options`, not on every
  parse and render.
- Cut a one-off call's allocations: one block of storage for the
  arena's parallel vectors, pools made only when needed, and small
  first capacities.
- Grow large buffers geometrically from a modest start, so a large
  one-off parse no longer maps and returns memory on every call, and
  size the arena and output reservations from measurements.
- A reusable session in the bindings, which decision 0074 deferred
  until a measurement asked for it.

**Done when:** the comment's one-off cost is within 1.2 times
pulldown-cmark's instructions, the GFM comment costs no more than 1.1
times the CommonMark one, and memory per input byte is below
pulldown-cmark's.

### M24: GFM at CommonMark cost

- Email autolinks found in the inline scan through a defaulted hook
  that lets a trigger claim text before its byte, replacing the pass
  that walks the finished tree.
- Tables tested only where one can begin (a paragraph's second line
  that can be a delimiter row), each row scanned once, and nothing
  allocated per cell beyond the node itself.
- Streamed extension rendering through a table indexed by kind, and
  triggers for `www.`, `http`, and `~` that let ordinary text pass.

**Done when:** a GFM parse and render costs at most 1.05 times the
CommonMark one on the 256 KiB document (1.25 before).

### M25: Block-phase fast paths

- Lines inside an open fenced code block check for the closing fence
  and append, with no walk over the containers.
- A line that repeats the previous line's container markers and
  indentation reuses that match (list items and block quotes cost 2.2
  and 1.8 times pulldown-cmark's instructions).
- Blank lines update the last-line-blank flags in constant time.

**Done when:** code, list, quote, and blank lines are each within 1.2
times pulldown-cmark's instructions in the micro documents.

### M26: An optional SIMD crate

- A separate, optional crate classifies line ends, inline triggers,
  and escapable bytes 16 or 32 bytes at a time (SSE2, AVX2, NEON),
  behind a feature, as the Fixed Choices require for `unsafe`: a
  decision record, Miri in CI, and a fuzz target that compares it with
  the safe scalar code, which stays the default and the wasm path.

**Done when:** the feature's throughput gain is recorded on READMEs
and prose, and the battery can list it as its own row.

### M27: One write per inline node

- Inline nodes go into the arena as they are scanned, linked through a
  temporary list, and a finished leaf writes only its child ranges;
  plain text joins as it is scanned (decision 0078). The copy from the
  inline pool goes away.

**Done when:** the copy is gone, the arena's dead slots are bounded,
and spans, change tracking, and incremental copies are unchanged.

Built after M29 as one walk from the pool to the tree (decision 0090).
M29 renders one-call HTML from the pool, so the pool stays and the
copy is what changed: each leaf's cells are copied in one walk, each
child list goes into the arena at once, and container spans widen as
their lists end. The tree path takes about 5% fewer instructions, and
trees, spans, change tracking and incremental copies are unchanged.

### M28: Branch-light scanning and escaping

- Exact per-word masks with a trailing-zero count instead of a
  byte-at-a-time finish, in every scan; table-driven entity and
  escape decoding; escaping that skips runs the inline scan already
  cleared.

**Done when:** simulated mispredictions on the 256 KiB document are
within 1.3 times pulldown-cmark's.

### M29: A fused HTML path, only if needed

Built only if zMark still trails the throughput leader after M28
(Mahler, 2026-12-17). When a caller asks for HTML in one call and no
loaded extension runs a whole-tree pass or claims inline kinds in a
render hook, each leaf's inline content renders straight from the scan
without entering the arena; every other call keeps the tree. It amends
the architecture's "renderers walk the tree" and decision 0074's one
code path, needs a byte-for-byte differential against the tree path
(on the harness and as a fuzz target), and is expected to need a wasm
budget amendment.

Built after M28 (decision 0088) for one-call HTML with no extension
registered, within the wasm budget. GFM followed (decision 0089):
extensions declare that they need no leaf's inline nodes, and only the
leaves holding an email's `@` or a strikethrough `~` still build their
trees.

### M30: Inline cells that own nothing

- A cell's text is a slice of the leaf's text or a range of one string
  kept for decoded and replaced text, and an extension's node waits
  beside the pool, so no cell has anything to drop and the pool
  empties without a walk.

**Done when:** dropping cells is gone from the profile of one-call
HTML and output is unchanged.

Built after M27 (decision 0091). Dropping cells was the largest
source of mispredicted branches that pulldown-cmark does not have (37K
of 543K on English prose). One-call HTML from a session takes 3.8%
fewer instructions and 5% fewer mispredictions on English prose, and
twenty timed READMEs take fewer instructions than pulldown-cmark. A
session converts the 120 timed READMEs 9% faster in CommonMark, ahead
of pulldown-cmark on this machine, and 7% faster with GFM.

### M31: GFM from the scan

- Strikethrough's nodes stream from the inline scan, and the autolink
  extension links email addresses in each run of text the scan
  gathers, so no GFM leaf goes through the tree for a `~` or an `@`.

**Done when:** one-call HTML with GFM takes fewer instructions and
mispredicts fewer branches on every measured document, and output is
unchanged.

Built after M30 (decision 0092). One-call HTML with GFM from a session
takes 4.3% fewer instructions and mispredicts 4.3% fewer branches on
the 256 KiB document, where GFM now costs 1.18 times CommonMark (from
1.24), 3.2% fewer instructions on twenty timed READMEs and 3.8% fewer
on English prose. A session converts the 120 timed READMEs about 3%
faster with GFM. A search that skipped a `w` or `:` not followed by
its pair cut mispredictions further but cost more instructions and
time, and was dropped.

### M32: Less for each leaf block and table cell

- One pass over the nodes, where it shows that the scan renders every
  leaf, stands in for the walk that chose the leaves; table rows scan
  into one list of cells; a session reuses its extension nodes'
  storage; and each leaf's inline parse works in the session's buffers
  where they are.

**Done when:** one-call HTML with GFM takes fewer instructions on every
measured document, the 3,000-row table at least 10% fewer, and output
is unchanged.

Built after M31 (decision 0097). One-call HTML from a session takes
4.4% fewer instructions with GFM on the 256 KiB document, where GFM
now costs 1.15 times CommonMark (from 1.19), and 1.3% fewer in
CommonMark, which the leaf parse's setup was costing too; the 3,000-row
table takes 15.5% fewer. A session converts the 120 timed READMEs 4%
faster with GFM, level with pulldown-cmark on this machine; CommonMark
stays level within the machine's noise.

### M33: Fewer steps for raw HTML, table cells, and every line

- Raw HTML through the tag filter in whole stretches, lines inside a
  top-level HTML block straight to the block, extension block starts
  by the bits of the line's first byte, scanned table cells rendered in
  place, one test a word for line ends, and URLs escaped eight bytes at
  a time.

**Done when:** one-call HTML takes fewer instructions per document on
the 120 timed READMEs in both flavors, converts them faster than M32
with the two taking turns on each document, and output is unchanged.

Built after M32 and the tag filter's fix (decision 0098). Per document
over the 120 timed READMEs, one-call HTML through a session takes 5.3%
fewer instructions in CommonMark and 5.8% fewer with GFM, 0.89 and
0.975 times pulldown-cmark's. Taking turns on each document, a session
converts them 3% faster in CommonMark and 5% faster with GFM, ahead
of pulldown-cmark on this machine in both: 338 MiB/s against 282 in
CommonMark and 305 against 284 with GFM.
