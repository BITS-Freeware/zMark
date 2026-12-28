# 0107 — Display math blocks

## Context

Decision 0047 made display math an inline span alone, and decision 0082
gave its dollars the border guards of a single dollar. So the way most
authors write a displayed formula stayed text:

```
$$
E = mc^2
$$
```

The opening run is followed by a line ending, which the guard refuses.
The migration guide said that `math` parses what remark-math does, and a
project that tested the 1.0 candidate as a replacement for its own
engine found that it does not. Giving a built-in new syntax after 1.0
would change the output of existing documents.

Lifting the guard is not enough. As a span inside a paragraph, a formula
ends at a blank line, and a line of it that begins with `- ` or `+ `, as
continued sums do, starts a list.

## Decision

- **A line of two or more dollars alone opens a block**, `math_block`,
  indented at most three columns, and may interrupt a paragraph. Its
  lines are source, never Markdown. It closes at the first line that
  ends with an unescaped run of at least as many dollars, and what is
  before that run is the last of the source. Unclosed, it runs to the
  end of its container, as a fenced code block does.
- **Text after the opening dollars makes a span, not a block.**
  remark opens a block at `$$ a` and drops `a` as `meta`; a line of
  prose that starts with `$$` would then take the rest of the document,
  and a formula begun on that line would lose its start. A line of
  dollars that closes a display span its paragraph left open closes it
  rather than open a block, so `$$ a` and its closing `$$` on a later
  line still pair.
- **A display span has no border guards.** `$$ x $$` is math, as in
  comrak and remark. It must hold more than whitespace. The
  guards exist for prices, and stay on the single dollar.
- **The HTML is what a paragraph holding one display span has**,
  `<p><span data-math-style="display">…</span></p>`, so a page that
  finds formulas by that attribute needs no change.
- **The mdast node is remark's `math`**, with `meta` null, and the
  writer writes a block between fences longer than any run in it.
- **A code block marked `math` stays a code block.** GitHub renders one
  as math, but its class, `language-math`, already lets a page's math
  renderer find it, and the highlighter hook sees it.
- **An extension block that closes at a fence does not end blank.** The
  core counted the lines a hook takes whole as blank for list
  tightness, and the closing fence did not clear it, so a list item
  that ended with such a block made its list loose. It holds for host
  extensions and packages as well.

## Consequences

- Only documents that turn on `math` change, apart from the list fix.
  Breaking, before 1.0: `$$ x $$` was text, and a line of dollars alone
  was too.
- A fence line goes to the first registered extension that takes it, as
  every block start does. A host with its own `$$` block registers it
  before `math`, or leaves `math` off.
- A stray line of dollars takes the text after it up to the next such
  line, as a stray code fence does.
- Math stays `BlockLocal` for incremental updates: a block depends on
  its own lines alone, and an update already carries an unclosed block
  into the blocks after it.
- Checked by the examples in `crates/zmark-ext/spec/math.md`, which
  every binding renders, `crates/zmark-ext/tests/math_blocks.rs`, the
  scaling tests, remark's trees for the same examples, and an
  incremental regression test.
