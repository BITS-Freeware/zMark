# 0066 — The specification over cmark 0.31.2 bugs not yet fixed

## Context

zMark's plain CommonMark output is held byte for byte to cmark 0.31.2
(decisions 0003 and 0016). Decision 0065 made one exception: where
cmark has since fixed a bug of the 0.31.2 release, and the
specification and commonmark.js agree with the fix, zMark follows the
fix.

A random differential in M20, built for the table extension, found
documents where zMark, cmark 0.31.2 and commonmark.js 0.31.2 gave
three different answers. All were lazy continuation lines that start
with spaces or tabs:

```
> a\
 b
```

The second line is a lazy continuation of the quote's paragraph. The
specification forms a paragraph's raw content "by concatenating the
lines and removing initial and final spaces or tabs", and lazy lines
are paragraph continuation text, so the space is not content.
commonmark.js renders `a<br />\nb`. cmark 0.31.2 and cmark-gfm keep a
lazy line's leading whitespace wherever the paragraph's text shows it:
after a backslash hard break (`a<br />\n b`), in a code span
(`` `j  k` `` for `` `j `` then lazy `` k` ``), in raw HTML, and at
the start of the paragraph left after a reference definition is
consumed. zMark agreed with cmark everywhere but after the hard
break, where its inline parser skipped the whitespace: a mixture
matching neither. comrak gives the same mixture; micromark removes the
whitespace everywhere but in a code span.

The same differential showed a second place where cmark 0.31.2 departs
from the specification and zMark already did not follow it. A list
item that begins with a blank line ends at the next blank line ("A
list item can begin with at most one blank line"). cmark checks the
item's indentation before it checks for a blank line, so a line of
spaces indented as far as the item's content continues the item:

```
- 
   
   a
```

cmark renders `<li>a</li>`; the specification, commonmark.js and
micromark give an empty item and a paragraph. A blank line is any line
of spaces and tabs, so the whitespace makes no difference. zMark
followed the specification here without a record of it.

The cmark build from later sources that decision 0065 used still has
both bugs.

## Decision

- Where cmark 0.31.2 departs from the specification's text, and
  commonmark.js follows the specification, zMark follows the
  specification, whether or not cmark has fixed the bug. This widens
  decision 0065, which required the fix. Decision 0016's byte-for-byte
  rule holds everywhere else, including where the specification is
  silent or unclear and cmark's reading is a valid one (the whitespace
  classes of decision 0016 stay).
- A lazy continuation line loses its leading whitespace in the block
  parser, as every other paragraph line does, so it is gone after a
  hard break, in code spans, in raw HTML and after a consumed
  definition.
- A whitespace-only line after an empty list item's first line ends
  the item, as before.
- The core differential explains the lazy-line difference case by case:
  the input has a line that starts with whitespace, zMark's output is
  shorter, and the two agree once whitespace at the start of a line or
  after a tag is taken out of both and other runs shrink to one space
  (code blocks excepted). The cmark-gfm differential labels the same
  difference `reference-bug`, a new label for output that breaks the
  specification in cmark-gfm and cmark 0.31.2 alike.

## Consequences

- Two regression fixtures pin the behavior:
  `hard-break-before-lazy-line` and `empty-item-then-whitespace-line`.
- One fuzz seed differs from cmark 0.31.2 by this whitespace alone,
  and is explained there and listed in the cmark-gfm differences.
- An HTML block's opening tag line scanned by its own copy of the tag
  rule turned up in the same differential, a plain zMark bug: an
  attribute without a value took the whitespace the next attribute
  needed (`<b a c="d">` was paragraph text), and `=` with no unquoted
  value was accepted (`<b a=>` was an HTML block). The block parser now
  uses the inline scanner, which follows the reference; no decision
  was needed for that.
- Should cmark fix either bug, the explanation only accepts and never
  requires a difference, so nothing fails until it is removed.

## Amendment — Whitespace-only brackets after a shortcut reference

CommonMark 0.31.2 requires a link label to contain at least one
non-whitespace character and defines a collapsed reference link with a
literal empty `[]` pair. When a shortcut link or image is followed by
whitespace-only brackets such as `[a][ ]`, `[a][\t]`, `[a][\n]`, or
`![a][ ]`, the specification resolves `[a]` as a shortcut reference and
leaves the following bracketed whitespace as literal text (or lets it
begin a subsequent inline link such as `[a][ ](u)`).

Both reference implementations depart from that prose in opposite ways:
cmark 0.31.2 trims the bracket content before checking for `[]` and
drops `[ ]` as a collapsed reference, while commonmark.js 0.31.2 treats
`[ ]` as a failed full-reference label and suppresses the link entirely.

zMark follows the specification prose: only a literal `[]` forms a
collapsed reference, while whitespace-only brackets leave the cursor
before `[` so the preceding link resolves as `LinkRefKind::Shortcut` and
the literal brackets remain intact. Because neither cmark 0.31.2 nor
commonmark.js 0.31.2 follows that prose here, `crates/zmark-core/tests/differential.rs`
accepts this difference when the input has a whitespace-only bracket
pair and stripping literal whitespace-only `[...]` immediately after
`</a>` or ` />` from zMark's HTML (`without_collapsed_ws_brackets`)
matches cmark 0.31.2 byte for byte.
