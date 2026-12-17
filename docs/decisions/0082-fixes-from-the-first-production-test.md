# 0082 — Fixes from the first production test

## Context

1.0.0 is tagged only after the first adopter has run the candidate in
production (decision 0069). That test ran the main branch in a module
Web Worker and in WKWebView, on real documents, and reported six
findings it marked as blocking 1.0. One, a `---` line after a paragraph
of only link reference definitions, was already fixed by decision 0071.
The other five were open:

- **Code spans after an unmatched run.** In ``` ``x `a` and `b` ```,
  the two-backtick run has no closer, and the single-backtick spans
  after it rendered as literal text. The specification and
  commonmark.js make them code spans. zMark had copied cmark's memo:
  while scanning for a closer, cmark records where it saw a run of each
  length, and after a failed scan it trusts the record to say no closer
  lies ahead. The record kept a run the scan had passed, not the
  furthest one, so it could say "none" when one did lie ahead. cmark
  0.31.2, its main branch and cmark-gfm all share the bug.
- **Math parsed as Markdown.** The math extension's content was inline
  Markdown, so `$a_b_c$` lost its underscores to emphasis, `$a*b*c$`
  its asterisks, and a backslash before a TeX command vanished as an
  escape. Smart typography and the email autolinker skipped math only
  by special case. TeX source is not Markdown, and every renderer that
  hands math to KaTeX or MathJax needs the source as written.
- **A footnote definition under a table row** became a row of the table.
  cmark-gfm ends the table there. The block parser offered the line to
  the open table first, because it asked extensions in registration
  order, and the table took the line.
- **Inline trigger hooks were quadratic in JavaScript.** Each call
  handed the binding the line as a new string and a byte offset the
  binding converted to UTF-16 from the line's start, so a long line
  with many trigger bytes cost the square of its length: 40,000
  triggers on one line took 3.3 seconds.
- **No way to claim bracketed Markdown across lines.** An inline note,
  `^[a note with *emphasis* that wraps\nonto the next line]`, holds
  Markdown that may span lines. A trigger's span claim stops at the end
  of the line and makes a childless node. A bracket hook sees only a
  plain `[...]` group that matched no link, and only when its content
  starts with plain text, so `^[*a*]` and a note holding a link were
  out of reach.

## Decision

- **Code spans follow the specification.** The memo keeps, for each
  run length, the furthest run seen, and a scan trusts it only past
  that run. Every span the specification forms is formed, in linear
  time. A hidden option, `Options::reference_code_span_memo`, restores
  cmark's memo so the core differential can tell this difference from
  others; the cmark-gfm differential labels the seven inputs it finds
  `reference-bug`, as decision 0066 does for the lazy-line difference.
- **Math content is TeX source.** `$…$` and `$$…$$` are found the way a
  code span is: a run of dollars opens, and the next run of exactly as
  many closes, within the paragraph. A backslash makes the byte after
  it content (so `\$` does not close), no opener is followed by a space
  and no closer follows one, and a single dollar does not open next to
  a digit. The node is childless and holds the source in a `value`
  attribute; the HTML renderer escapes it, and the CommonMark writer
  writes it back with a dollar run the value does not hold. The
  smart-typography and autolink special cases are gone, since there is
  no text inside a math node to change. A new public
  `InlineTriggerCtx::literal_span` gives any extension the same scan,
  with failures remembered per run length so it stays linear.
- **A leaf extension block is offered the line last.** When the
  innermost open block belongs to an extension that does not hold
  blocks, such as a table, the other extensions' block starts are
  asked first. A footnote definition, or any other extension's block,
  ends the table, whatever order the extensions were registered in.
  Reference definitions and other plain lines stay rows.
- **A trigger hook gets the borrowed line and a line id.** The core
  passes the line as a slice of the source with a serial that is the
  same for every trigger on one line (`InlineTriggerCtx::line`). The
  host layer turns it into a `line_id` that never repeats for one
  extension, and the C hook `zmark_hook_trigger` gains a `uint64_t
  line_id` before its out parameter. The JavaScript and Python
  bindings keep the last line they converted under its id and count
  string units onward from the last trigger, so a line is converted
  once and each trigger costs its distance from the one before: the
  40,000 triggers take 14 ms. Swift, whose offsets are UTF-8 bytes,
  decodes each line once the same way.
- **A trigger can open a bracket.** `InlineTriggerCtx::open_bracket(
  take, kind, attrs)` takes a marker ending in `[` and pushes it on the
  bracket stack as a link's opening bracket would be. The content is
  parsed as usual, across line breaks within the paragraph, with code,
  links, emphasis and nested brackets inside, and the matching `]`
  makes one node of `kind` with that content as its children. No link
  is looked for after the `]`, emphasis pairs inside it and never
  across it, and a marker never closed stays text, as an unclosed `[`
  does. Such a bracket alone does not count for `in_bracket`, so
  autolinks form inside a note, and `in_extension_bracket` tells a
  match that the next unbalanced `]` closes it: the built-in autolink
  ends a bare URL there, keeping balanced pairs. A footnote reference
  inside resolves against the page's definitions. Hosts reach it through the trigger
  hook's new bracket decision: `ZMARK_INLINE_BRACKET` with the marker's
  length in `end` in C, `{ kind, open, attrs? }` in JavaScript,
  `{"kind": ..., "open": n}` in Python and `.bracket(kind:open:
  attributes:)` in Swift, each counting its own string units. A marker
  that does not end with `[` on the line latches a problem and leaves
  the text alone.

## Consequences

- Breaking, before 1.0: the C trigger hook's signature, the Rust
  `TriggerHook` closure (three arguments), and the math node's shape
  (childless, with `value`) all change. `zmark-abi-1.txt` records the
  new hook signature and the new constant; nothing has been published
  with the old ones as 1.0.
- The extension component world (WIT, decision 0024) stays frozen: a
  component's trigger still cannot open a bracket. Host extensions and
  Rust extensions can; the world can gain it in a minor release.
- HTML now differs from cmark 0.31.2 and cmark-gfm wherever their
  code span memo fails. Both differentials explain each such case
  precisely, by rendering it again with the reference memo.
- Math HTML is unchanged for content without Markdown punctuation;
  content that held emphasis, code or escapes now renders as written.
- Regression tests: `code-span-after-unmatched-run` in the core's
  regression files, the math conformance examples,
  `crates/zmark-ext/tests/block_start_order.rs`,
  `crates/zmark-core/tests/ext_brackets.rs`, the host tests in Rust,
  C, JavaScript and Python, and the timing probe's case in the core
  (`many_unclosed_markers_stay_linear`).
