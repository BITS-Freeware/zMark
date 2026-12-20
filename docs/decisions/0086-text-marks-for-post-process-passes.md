# 0086 — Text marks: post-process passes visit only the blocks that need them

## Context

GFM's email autolinks are found after parsing, in a pass over the
finished tree, as the reference finds them: an address may span text
the inline parser made in several pieces, and the pass reads each run
of adjacent text nodes as one. The pass visited every node with
children and looked for an `@` in every text node. On the 256 KiB
README benchmark document that came to about 840,000 instructions per
parse, a quarter of everything GFM costs over CommonMark, although only
129 of its lines hold an `@`.

The inline parser already reads every byte of every leaf block's text
through one table of stop bytes. Telling it which bytes a pass looks
for costs it nothing where they are absent.

## Decision

- **Extensions declare their marks.** `Extension::text_marks` returns
  the bytes a post-process pass looks for in text, such as autolink's
  `@`. Like the other declarations it is read once per set of options
  (decision 0084). Default none.
- **The inline parser notes the leaf blocks that hold one.** A mark is
  a guarded stop byte with no trigger: a text run reads past it and
  notes that it did. Text that a run does not read is checked where it
  is made: the run's first byte, an escaped character, a decoded
  character reference, an autolink's text, the bytes a trigger hook
  consumed, and the strings a hook emits. A plain leaf block, which
  skips the inline parse, is checked by the same scan that finds it
  plain.
- **Passes read the list from `TreeCtx::marked_leaves`.** The leaf
  blocks (paragraphs, headings, and extension nodes of an inline text
  kind) whose text holds a mark, in document order. When it is `Some`,
  every text node in the tree that holds a mark byte lies in one of
  them.
- **The list is offered only when the parse can vouch for it.** It is
  `None` when no extension declared marks; when a declared byte is one
  the inline parser does not read as text (a core special character, a
  trigger byte, or a byte that is not ASCII); when a block hook put a
  text node holding a mark outside every leaf block; when an earlier
  extension's pass wrote to the tree, which the arena tells by counting
  writes; and for a context a driver builds with `TreeCtx::new`, as the
  incremental editor does. A pass then walks the tree as before.
- **Autolink declares `@`** and scans only the listed blocks when there
  is a list.
- **Debug builds check the promise.** After each leaf block's inline
  parse, a block the parser did not mark is walked and must hold no
  text node with a mark byte; every test run checks this.

## Consequences

- On the 256 KiB document GFM drops from 17.95 million instructions per
  parse to 17.08 million (4.9%); CommonMark is unchanged within 0.05%.
  A 98-byte issue comment with GFM drops from 20.5K to 19.0K.
- HTML is unchanged: the 2,582 benchmark documents render identically
  in both flavors, and a test renders the CommonMark spec and every
  extension spec with the `gfm` and `all` bundles both ways, through
  the list and through a forced walk of the whole tree, and compares.
- A pass registered before autolink that writes to the tree (footnotes
  or smart typography in a custom order, any host extension's pass)
  gives autolink the whole walk again. The built-in bundles register
  autolink before every other pass.
- Every arena write now adds one to a counter, about 7,000
  instructions on the 256 KiB document.
- The extension API gains a defaulted method and a method on
  `TreeCtx`, both additive (decision 0069).
