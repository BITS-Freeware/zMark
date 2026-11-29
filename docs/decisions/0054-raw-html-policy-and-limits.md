# 0054 — The raw HTML policy, the safe preset and the optional limits

## Context

Decision 0010 kept raw HTML passing through by default, because the
652 specification examples require it, and planned `escape` and
`omit` policies as renderer options for later. It also left the
engine without nesting or size limits, and said an optional limit
could be added later without changing the default.

Until now, a host showing untrusted Markdown had two choices: run a
sanitizer over zMark's output, or filter the input itself. Most
Markdown engines offer a switch for this, and hosts expect one.
Two established engines give a reference to match: cmark's safe mode
replaces raw HTML with `<!-- raw HTML omitted -->`, and comrak's
`render.escape` renders it as text.

## Decision

- The renderer takes a raw HTML policy: `allow`, `escape` or `omit`.
  - `allow`, the default, keeps the output the specification
    requires.
  - `escape` renders every HTML block and inline HTML literal as
    visible text, escaping `&`, `<`, `>` and `"`. It matches comrak
    0.55 with `render.escape` on all 652 specification examples.
  - `omit` replaces each one with `<!-- raw HTML omitted -->`. An
    HTML block's marker sits on its own line. It matches cmark's safe
    mode on every example the two specification versions share, and
    comrak's default output on all 652.
  - The policy applies only to raw HTML from the source. HTML that
    the renderer or an extension generates is not raw HTML.
  - The policy takes precedence over the GFM tag filter. Under
    `escape` or `omit` there is no raw HTML left to filter.
- An optional nesting limit caps how deep containers nest. Block
  quotes, list items and extension blocks that hold other blocks
  count; a list does not, since its items do. A marker that would open
  a container past the limit is not a block start, so it stays in the
  text it would have opened. Leaf blocks and inline content are never
  cut. The limit holds in full parses and in incremental updates.
- An optional input size limit makes the entry points that report
  errors refuse a longer source. The Rust `parse_with` ignores it,
  because it cannot fail; `try_parse_with` and `check_input` honor
  it. The bindings report a source over the limit as an error: the C
  ABI's `ZMARK_ERR_TOO_LARGE` (8), the `ZMarkError` exception in
  Python and Swift, and a thrown error in JavaScript.
- `Options::safe()` is the preset for untrusted Markdown: raw HTML
  omitted and nesting limited to 100. It sets no size limit, because
  only the host knows its own budget, and enables no extension.
  Explicit settings apply after the preset.
- Every surface exposes all of it: the Rust `Options`, the C ABI, the
  Python, JavaScript and Swift bindings, and the CLI flags `--safe`,
  `--raw-html`, `--max-nesting` and `--max-input-bytes`.
- The safe Rust layer in `zmark-ffi` returns a `ParseError`, which is
  either a panic or a source over the size limit, where it returned a
  `PanicReport` before.

## Consequences

- With no option set, the output is unchanged: the 652 examples, every
  extension spec and the differential suites still pass.
- `spec/raw_html/escape.md` and `spec/raw_html/omit.md` pin both
  policies on the 72 specification examples that hold raw HTML. A
  differential test compares `omit` with cmark's safe mode on
  generated documents, and property tests check that no raw tag
  survives either policy and that the nesting limit bounds the depth.
- The cross-binding suite runs the raw HTML spec files and the limit
  cases through every binding, so the bindings cannot drift from the
  core.
- `omit` and `escape` remove the commonest script vector, but they do
  not make the output safe by themselves. Link destinations still pass
  through the URL policy, and extensions write their own HTML. A host
  showing untrusted Markdown keeps a Content-Security-Policy, as
  `docs/security-model.md` says.
- The wasm module grows by 2,376 bytes gzipped, to 463,169 raw and
  189,413 gzipped, inside decision 0029's budget.
- Rust callers of the safe layer who matched on `PanicReport` now
  match on `ParseError`.
