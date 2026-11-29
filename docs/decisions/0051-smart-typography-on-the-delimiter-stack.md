# 0051 — Smart typography runs on the delimiter stack

## Context

Decision 0047 planned smart typography as a `post_process` hook that
walks text nodes and rewrites their content. Matching the reference
implementation's smart punctuation (`cmark --smart`) rules that out.
The reference treats `"` and `'` as delimiters: they take part in the
same delimiter stack as emphasis, they pair by the flanking rules,
and a quote's form depends on whether it found a partner, which can
sit in another text node across emphasis or a link. After inline
parsing, that information is gone. A text-node pass can only guess
from neighbouring characters, and the guesses disagree with the
reference on ordinary prose such as `*"a"*` or `("quoted")`.

## Decision

Smart typography is an inline-trigger extension, and the core's
delimiter stack learns one new kind of cell: a quote.

- `InlineTriggerCtx::scan_one` scans one quote byte with the
  reference's rule. It may open when it is left-flanking and either
  not right-flanking or right after `(` or `[`, never right after `]`
  or `)`, and it may close when it is right-flanking.
- `InlineTriggerCtx::push_quote` emits the quote as text with its
  unmatched form and, when it may open or close, pushes a cell that
  carries the opening and closing forms. `process_emphasis` pairs a
  quote closer only with a quote opener of the same byte and then sets
  both texts. Emphasis cells never pair with quote cells.
- `InlineTriggerCtx::emit_text` lets a trigger replace bytes with
  text, which dashes and the ellipsis use.
- `Extension::inline_skip_bytes` separates the bytes an extension
  triggers on from the bytes the flanking walk treats as transparent.
  It defaults to the trigger bytes, so existing extensions behave as
  before. Smart typography returns none, because quotes, hyphens and
  periods are ordinary punctuation to the flanking rules.
- `TreeCtx` carries the source. Smart typography's `post_process`
  uses it to put the original characters back inside math and inside
  the nodes of loaded extensions, whose content follows its own rules.

The extension is `BlockLocalPass` for incremental updates: its inline
work stays inside a block, and its pass only touches the nodes the
window rebuilt.

The conformance target is `cmark --smart`. The spec file's
expectations come from it. Four randomized runs against it found no
differences across 17,594 comparable inputs, built from quotes,
dashes, periods, emphasis, brackets and links, with the 652
CommonMark examples in every run.

## Consequences

- The output matches the reference byte for byte, including quotes
  that pair across emphasis, links and soft breaks.
- The core gains a small, general facility (quote cells, `scan_one`,
  `emit_text`, `inline_skip_bytes`, `TreeCtx::source`) that loaded
  extensions can also use. It adds no `unsafe`, regular expressions,
  I/O or global state.
- Decision 0047's `post_process`-only plan for smart typography is
  superseded. The rest of 0047 stands.
- The wasm module grows by about 2 KiB gzipped (decision 0029).
