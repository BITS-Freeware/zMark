# 0048 — Rename to zMark

## Context
The engine was developed under the working name Geist4 (decision 0002). Before its first published release it needs its permanent name, and the repository moves to the BITS-Freeware organization with its full history.

## Decision
The product is **zMark**. Crates use the `zmark-` prefix (`zmark-core`, `zmark-html`, …, binary `zmark`); the C ABI uses `zmark_` functions, `ZMark` types and `ZMARK_` constants (header `zmark.h`); the WebAssembly package is `zmark`, the Python package `zmark`, the Swift package `ZMark` (C module `CZMark`); the extension WIT package is `zmark:extension@1.0.0`. The repository is `BITS-Freeware/zMark`. `zmark` was free on crates.io on 2026-11-28.

Nothing was published under the old name, so the rename is a clean break: no aliases or compatibility shims. The tags `v0.1.0` and `v0.2.0` keep their old names inside; history before this decision still says Geist4.

## Consequences
Every checked-in WebAssembly component (the loader's test fixtures, the fuzz seeds and the example extensions) is rebuilt against the renamed WIT world; components built for `geist4:extension` no longer load. Decision 0002 is superseded for names; its availability note is historical.
