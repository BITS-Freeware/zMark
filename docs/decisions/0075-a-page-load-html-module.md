# 0075 — A page-load HTML module

## Context

The browser build is one module with everything: extension packages and
their manifest parser, host extensions written in JavaScript, the
incremental editor, and the JSON, mdast and CommonMark outputs. It is
the right module for an editor. A page that only shows Markdown, such
as comments or a documentation site, needs Markdown to HTML and pays
for the rest on every load: 430,023 bytes gzipped at the start of this
work.

The benchmark battery's assessment built a core-only module to measure
the floor: 102,747 bytes gzipped for CommonMark and 125,337 with the
GFM extensions, without any binding layer.

Profiling the module also showed that it exported the C ABI: the 27
`zmark_*` entry points of `include/zmark.h`, compiled in because
`zmark-wasm` depends on `zmark-ffi`, and kept because every
`#[no_mangle]` function is exported from a `cdylib`. Nothing in the
browser calls them. The Python extension module exported them too.

## Decision

Split by features, and ship two modules from one crate.

- `zmark-ffi` gains features for the parts of its safe API that bring
  their own crates: `packages` (the extension loader), `exporters` (the
  JSON, mdast and CommonMark outputs) and `incremental`, and `c-abi` for
  the C entry points, which needs all three because the header is one
  contract. All are on by default, so the published crate, the C
  library and the Swift XCFramework are unchanged, and the header is
  byte for byte the same. The cross-binding reference renderer moves
  behind a `cross-reference` feature with the `serde_json` it alone
  uses.
- `zmark-wasm` and `zmark-python` depend on `zmark-ffi` without
  `c-abi`, so neither module exports C symbols.
- `zmark-wasm` gains a `full` feature with everything beyond HTML, and
  its host extensions move to their own module behind it.
  `scripts/build-wasm.sh` builds the full module into `pkg/` and the
  HTML module, without `full`, into `pkg/html/`; it is the one recipe
  `check.sh`, the release steps and a developer use.
- The HTML module's API is a strict subset of the full module's, with
  the same names and the same behavior: `Options` (built-ins, extension
  options, the safe preset, the raw HTML policy, the limits, a
  highlighter callback), `Document.parse`, `parseWith`, `html` and
  `problems`, `renderHtml`, `renderHtmlWith` and `version`. A page moves
  between them by changing its import. npm ships both in one package,
  as `@bits-freeware/zmark` and `@bits-freeware/zmark/html`.
- The HTML module gets its own budget, 448 KiB raw and 192 KiB gzipped,
  beside decision 0029's for the full module.

Host extensions stay out of the HTML module. They are the largest part
of the binding layer (about a fifth of the HTML module's code), and a
page that writes its own syntax in JavaScript is building an editor or a
platform, which the full module serves.

A third, CommonMark-only module was considered and not built: the
built-in extensions cost about 25 KiB gzipped together, most pages that
render Markdown want GFM, and every module is another artifact to test
in every engine.

## Consequences

| Module | Raw | Gzipped |
|---|---|---|
| Full, before | 1,030,882 | 430,023 |
| Full, without the C exports | 989,809 | 413,871 |
| HTML | 409,469 | 177,863 |

The HTML module is 41% of the full one. The contract runs on both:
`node-tests/run.mjs html` runs every check the HTML surface reaches and
checks that the full module's other entry points are absent from it,
not present and failing, so the HTML module cannot quietly grow. The
cross-binding suite runs the HTML module in Node and requires its HTML
to match the core's byte for byte on every case that loads no package;
the 51 package cases are skipped by name and counted. The browser,
Deno and WebKit runs stay on the full module, which shares all of the
HTML module's code. `scripts/pack-npm.sh` imports both entry points
from the installed tarball and runs each one's contract.

## Amendment (2026-12-21): 464 KiB raw and 200 KiB gzipped

Rendering GFM's strikethrough and email addresses from the inline scan
(decision 0092) took the HTML module to 454,385 raw / 197,559 gzipped,
from 450,312 / 195,447 after decision 0091: 951 bytes past the gzip
budget. The new code is the one-call path's, the module's reason to
exist, so it cannot move to the full module; two of its functions were
rewritten smaller first. The budget is amended to 464 KiB raw (475,136
bytes) and 200 KiB gzipped (204,800 bytes), leaving 20,751 raw and
7,241 gzipped bytes of headroom.
