# 0060 — One surface in every binding

## Context

Bindings are thin layers over one API, and behavior never forks per
platform. Before M18 the bindings reached only part of that API. The
CLI could print the JSON tree, the mdast export and the CommonMark
writer's Markdown, but the C ABI, Swift, Python and JavaScript could
only render HTML. Decision 0044 said a browser page highlights fenced
code by "shelling out to the host hook", but no binding exposed a hook
for it. Python had no type information. Nothing checked that a C entry
point had a counterpart in every binding, and the cross-binding suite
compared HTML only.

## Decision

- **Every output format in every binding.** The safe layer gains
  `Format` (`Html`, `Json`, `Mdast`, `CommonMark`),
  `OwnedDocument::render(format, pretty)` and a one-shot
  `safe::render`. The C ABI gains `zmark_document_render` and
  `zmark_render`, which take a `ZMARK_FORMAT_*` tag and the
  `ZMARK_RENDER_PRETTY` flag. Each binding layers its own names on
  top:
  - JavaScript: `json(pretty)`, `mdast(pretty)` and `commonMark()` on
    both document types, plus `render` and `renderWith`;
  - Python: `json(pretty)`, `mdast(pretty)`, `commonmark()` and
    `render`;
  - Swift: `render(_:pretty:)`, `json`, `mdast`, `commonMark` and
    `render(_:as:options:pretty:)`.

  Each output is byte for byte what `zmark render --format` prints,
  less the line ending the CLI adds after JSON. The CLI flags that
  shape output (`--safe`, `--raw-html`, `--max-nesting`,
  `--max-input-bytes`, `--highlight`, `--pretty`) are options every
  binding already had, except `--pretty`, which these calls take.
- **A highlighter callback in every binding.** `HostHighlighter` in the
  FFI crate implements `CodeHighlighter` over a closure or over a C
  `ZMarkHighlighter` (context, callback, `free_ctx`). It is set with
  `zmark_options_set_highlighter`, `Options.setHighlighter`,
  `Options.set_highlighter` or `ZMarkOptions.setHighlighter`. A
  callback that declines renders plain code. A callback that fails also
  renders plain code, and it latches its error. `CodeHighlighter` gains
  a defaulted `take_error`, so the document's problems report the
  failure the way they report a failed extension hook. Native builds
  keep `enable_highlighting` and the syntect engine. The two replace
  each other.
- **A highlighting budget.** `Options::max_highlight_bytes` (C
  `zmark_options_set_max_highlight_bytes`, `setMaxHighlightBytes`,
  `set_max_highlight_bytes`, Swift `setMaxHighlightBytes(_:)`, CLI
  `--max-highlight-bytes`) leaves a fenced block whose code is longer
  than the budget, in UTF-8 bytes, as plain code. The highlighter is
  never called for it. A highlighter's cost grows with the code, and a
  host callback first copies the code across the binding. A callback
  could decline a long block itself, but only after that copy, and the
  built-in engine has no such check. The budget is off by default, and
  the safe preset leaves it off, because it changes styling, not
  safety. An early adopter asked for it: its own highlighter stops at
  256 KiB.
- **Swift reaches the editor surface.** `ZMarkDocument.update(_:)` and
  `changedSpans()` wrap `zmark_update` and `zmark_document_spans`.
  `ZMarkOptions.enableHighlighting()` wraps
  `zmark_options_enable_highlighting`. The parity check found that the
  last one was missing.
- **Python type information.** The package ships `py.typed` and
  `_zmark.pyi`. `tests/test_stubs.py` runs against the installed wheel
  wherever the Python suite runs: check.sh, the release workflow's
  four wheels and the sdist. It requires the stub's names, parameters,
  parameter kinds and default positions to match the compiled module
  exactly. It uses the standard library only, because the repository
  takes dependencies from crates.io and npm.
- **A parity check.** `tools/parity.py` reads every entry point from
  the generated `zmark.h`. Each must have a row naming its counterpart
  in each binding, or a reason it needs none, such as a free function
  for a garbage-collected object. Each named counterpart must exist in
  the binding's surface:
  - JavaScript: the generated `zmark.d.ts`;
  - Python: the checked stub;
  - Swift: the public declarations, with argument labels.

  The script writes the table in `docs/bindings.md`, and check.sh runs
  it with `--check`.
- **The cross-binding suite compares every output.** Each runner
  parses each case once and writes `html`, `json`, `mdast` and
  `commonmark`. The driver requires all four to match the core's for
  all 1,411 cases.
- **The browser build keeps every exporter, and the budget rises.**
  The sizes below are the optimized module, measured as check.sh
  measures it:

  | Build | Raw bytes | Gzipped bytes |
  |---|---|---|
  | No exporters (highlighter plumbing included) | 748,882 | 310,196 |
  | All three exporters | 960,063 | 392,946 |
  | Leaving out the JSON tree | 936,617 | 385,200 |
  | Leaving out mdast | 880,292 | 368,554 |
  | Leaving out the writer | 883,865 | 360,229 |

  The three exporters cost 211,181 bytes raw and 82,750 gzipped
  together. Each costs at most 33 KiB gzipped alone; the JSON tree and
  mdast share `serde_json`. Every one of them is what an editor in a
  browser wants: the writer formats Markdown, mdast feeds the unified
  ecosystem, and the JSON tree is the stable schema. Leaving one out
  would fork behavior per platform, which this milestone exists to
  end. Decision 0029's budget is amended to 1 MiB raw (1,048,576
  bytes) and 400 KiB gzipped (409,600 bytes).

## Consequences

- An app on any platform gets the same four outputs and the same
  highlighting hook, and the cross-binding suite proves the outputs
  match byte for byte.
- A new C entry point fails check.sh until every binding has a
  counterpart or a stated reason. A Python method added without its
  stub fails the Python suite.
- Fixed while wiring the outputs:
  - **C problem lists.** A C document's problem list was laid out once
    at parse time, so errors a host extension hook latched during a
    render never reached C or Swift. `zmark_document_problems` now
    lays out a new list when the problems grew. Earlier lists stay
    valid until the handle is freed.
  - **Refused host extensions.** `zmark_options_enable_host` ran the
    host's `free_ctx` when it refused a duplicate name, but not when
    it refused invalid data. The Swift binding released its box on
    either refusal with a retain-and-release pair, which did nothing.
    So a validation failure leaked the box, and a duplicate was freed
    by the engine alone. Every refusal now leaves the context with
    the host, and Swift releases its one retain.
- The size work moves to M21. The candidates are an mdast
  serialization without serde derive (about 29 KiB raw of
  monomorphized serializers before optimization) and the size-tuned
  optimization level measured in M17.
- Amends decision 0029 (the budget) and decision 0044: the wasm
  build's highlighting path is now `setHighlighter`.
