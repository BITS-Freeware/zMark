# Changelog

All notable changes to zMark are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
the project does not use Semantic Versioning's breaking-change discipline
before 1.0 (versioning lives in decisions 0002 and 0003).

## [Unreleased]

### Changed

- Renamed from Geist4 to zMark (decision 0048): crates `zmark-*`, the
  `zmark` binary, the `zmark_` C ABI and `zmark.h`, the `zmark` wasm and
  Python packages, the `ZMark` Swift package, and the
  `zmark:extension@1.0.0` WIT world. The repository moved to
  BITS-Freeware/zMark.

## [0.2.0] - 2026-11-23

The post-0.1.0 roadmap: ext coverage, syntax highlighting, incremental
reparsing.

### Added

- Syntax highlighting (`zmark-highlight`): fenced code blocks rendered
  to CSS class tokens via syntect's syntax definitions (decision 0043).
  A `CodeHighlighter` hook on `Options` (off by default, returning
  plain code when absent or when the language is unknown) and the
  `--highlight` CLI flag turn it on; the hook escapes its own text with
  the renderer's public `escape_html`, so hook and renderer escape
  byte-identically. The wasm binding ships without the engine (decision
  0044).
- Incremental reparsing (`zmark-incremental`, decision 0045):
  `Editor::update` reparses only the changed region of a document,
  rebuilding the tree from a metadata checkpoint of the previous parse
  plus one fragment reparse, falling back to a full parse whenever a
  soundness guard cannot prove the untouched blocks unchanged. The
  benchmark shows updates 2.24×–2.27× faster than a full parse.

### Changed

- Coverage is measured with `--all-features` in CI, and the
  `zmark-ext` crate is gated at 90% line coverage (decision 0042).

### Fixed

- Two fallback-path arithmetic bugs in the incremental engine found by
  the new property battery: a subtract-with-overflow in the hard-boundary
  check when the first block follows leading blank lines, and an
  out-of-bounds slice when an edit deletes the first block of a longer
  document. Both regression-tested (`tests/regressions.rs`); existing
  tests were never weakened (decision 0040).

[Unreleased]: https://github.com/BITS-Freeware/zMark/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/BITS-Freeware/zMark/compare/v0.1.0...v0.2.0

First release: the full engine per the roadmap's M0 through M8.

### Added

- The full CommonMark 0.31.2 engine: block and inline phases matching the
  specification byte for byte (652/652 examples), with source spans on
  every node.
- Built-in extensions, each with a reference-verified spec suite:
  `strikethrough`, `autolink`, `tables`, `tasklist`, `tagfilter`
  (cmark-gfm semantics), `footnotes`, `front_matter`,
  `heading_identifiers` (GitHub slug semantics), `description_lists`
  (comrak semantics).
- The loadable extension format (decision 0023): declarative packages
  (inline spans, wiki links, fenced block containers, replacements,
  attribute lists) and sandboxed Wasm components with fuel and memory
  limits, validated manifests, and a conformance kit in `conformance/`.
- Host extension hooks for Swift, Python, JavaScript and C
  (decision 0035).
- Bindings: C ABI (`zmark-ffi`, the safety boundary), wasm/JavaScript
  (`zmark-wasm`), Python (`zmark-python`), Swift (`bindings/swift`),
  each verified byte-for-byte against the core across the whole spec and
  extension corpus.
- The mdast export (`zmark-mdast`): the tree as
  `mdast-util-from-markdown` shapes it, with UTF-16 positions; 667
  fixtures compared byte for byte against the reference implementation.
- The JSON tree format (`zmark-json`, `zmark/tree@1`) with a published
  JSON Schema (`docs/schema/zmark-tree-v1.json`) validated against
  every cross-binding case.
- The CLI: `render` (HTML, JSON, mdast), `ast`, `check`, `ext check`,
  `ext manifest`, `format`.
- The CommonMark writer (`zmark-writer`, `zmark format`): normalized
  output with HTML round-trip and idempotence guarantees over the whole
  spec.
- The cross-binding comparison: 1158 cases every binding must render
  byte for byte like the core.
- The fuzz matrix (five libFuzzer targets), the property and differential
  suites, the pathological scaling suite, and the regression corpus
  (see `TESTING.md`).
- The instruction-count performance gate (iai-callgrind) and the wasm
  size budget (decision 0029).

[0.1.0]: https://github.com/BITS-Freeware/zMark/releases/tag/v0.1.0
