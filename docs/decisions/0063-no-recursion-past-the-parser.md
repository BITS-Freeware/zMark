# 0063 — No recursion past the parser

## Context

From the start the parser and the HTML renderer used no recursion
(decision 0010): a document's nesting costs heap, never call stack, so
no input can overflow the stack. The surfaces added since then were not
held to that rule. M20 fed every surface the core's deep-nesting inputs
at tens of thousands of levels, and most of them aborted the process
with a stack overflow:

- the JSON tree export, through building a `serde_json::Value`,
  serializing it and dropping it;
- the mdast export, through building, serializing and dropping
  `Mdast`, and through its image alt and inline flattening walks;
- the CommonMark writer, through its block and inline writers and the
  tree comparison behind verification;
- extension rendering, which rendered a node's children through a
  nested renderer;
- nested footnote definitions and the autolink passes.

A stack overflow is not a panic: `catch_unwind` cannot catch it, so the
C ABI's promise that nothing crosses into the host does not hold. It
ends the host process. Setting a nesting limit by default would avoid
it, but limits change output, and decision 0010 keeps the default
unlimited.

The same inputs found algorithms that were quadratic or cubic in the
depth or in a line's length, which recursion had hidden behind the
crash.

## Decision

- **Every walk of a tree or a document runs on an explicit stack.**
  This covers the parser, the HTML renderer, every built-in extension,
  the three exporters and the writer, including drops. A type that
  holds a tree, like `Mdast`, drops it from a work list. A walk that
  must finish a node after its children pushes a continuation, such as
  the writer's `Closing` frames and the footnote renderer's `End`
  work. Each one is tested at 20,000 to 50,000 levels, or at 1,000
  where the input grows with the square of the depth.
- **Exports write from the stack, not from a value.** The JSON tree
  and mdast exports serialize with a small writer that matches
  `serde_json`'s output byte for byte, compact and pretty, checked on
  every cross-binding case. `zmark_json::to_value` still builds a
  `serde_json::Value`, whose own drop recurses. Its documentation says
  so, and nothing in the bindings or the CLI uses it.
- **State that each level would copy is shared or remembered
  instead.** The writer's line prefixes form a tree of shared
  segments. Per-node facts that a walk asks for again (boundary
  characters, whether a node ends a line, the emphasis opener check,
  subtree ends) are memoized. The parser's cursor remembers the last
  run of indentation it crossed, so each container on a deeply
  indented line does not rescan it.
- **Every pathological family is checked for linear time.** Each
  family must scale from n to 10n with a ratio under 25 (the core's
  rule), and the deep-indentation family must cost the same at depth
  10 as at depth 300 for the same input size.

## Consequences

- No input can overflow the stack in any shipped surface, so the C
  ABI's no-crash promise holds for deep input too. `to_value` is the
  one documented exception, and only Rust callers can reach it.
- The iterative code is longer than the recursive code it replaced. The
  writer roughly doubled in size, and its frames carry the state that
  local variables used to carry. The round-trip, idempotence and
  cross-binding suites hold the output byte for byte to what the
  recursive versions wrote.
- A new walk must follow this rule. The deep-nesting tests in each
  crate's `pathological.rs` (and `streaming.rs` for the exports) fail
  when one does not.
- Line-level extension opens stay capped at 16 per line
  (`EXTENSION_OPENS_PER_LINE`). That cap bounds a hostile extension's
  work on one line, not the document's depth.
