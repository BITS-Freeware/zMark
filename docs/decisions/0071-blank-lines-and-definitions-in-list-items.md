# 0071 — Blank lines and definitions in list items

## Context

An independent assessment of the cross-engine benchmark battery found
four problems in how zMark's block parser treats blank lines and link
reference definitions inside list items. The 652 specification examples
do not catch any of them, but a fuzzer that writes line-structured
documents found all four in minutes.

1. **Blank lines in deeply nested lists were quadratic.** A list nested
   n deep followed by n blank lines (`"- " × n`, `x`, `"\n" × n`) cost
   about 110·n² instructions: 48 KiB took 4.75 seconds, and the next
   size up did not finish. Every blank line walked every open frame,
   searched the open stack from the bottom for the line's target, and
   cleared the blank-line flag of every ancestor. cmark guards against
   this with a mark on each list: a second blank line that reaches a
   list the previous line reached blank stops there. zMark's
   pathological test ran this shape only at 2,000 by 2,000 with a
   completion budget, so it could not fail.
2. **Whitespace-only lines in code inside list items lost their
   whitespace.** In `- a`, blank, then a fenced block holding a line of
   six spaces, the line keeps the four spaces past the item's indent in
   cmark and eight other engines; zMark treated the line as blank before
   it took the item's indent and dropped all of it. Two of the battery's
   800 READMEs hit it. The specification's list-item rule keeps the
   whitespace, so cmark is right; commonmark.js drops it.
3. **`---` after a paragraph of only definitions stayed paragraph
   text.** `[a]: /u` then `---` is a thematic break in cmark 0.31.2,
   commonmark.js and the specification's procedure: once the
   definitions are taken, no paragraph is left to underline. zMark kept
   the line as paragraph text.
4. **An item that began with a definition ended at a second blank
   line.** zMark decided whether an item "began blank" by whether it had
   children, and a paragraph of definitions leaves none, so
   `- [a]: /u`, two blank lines, then `  b` put `b` outside the item.
   cmark, commonmark.js and the specification keep it inside.

A fifth question came with the fourth: whether a definition counts as a
block when deciding if a list is loose. The specification lists link
reference definitions among the leaf blocks (section 4.7), and a list
is loose when an item "directly contains two block-level elements with
a blank line between them". commonmark.js applies that to definitions.
cmark 0.31.2 removes the definitions' paragraph before it decides, so
`- a`, blank, `  [r]: /u` is tight in cmark, except in some documents
where another block follows the list, where it is loose.

## Decision

- **A repeated blank line stops at the list.** Each open list records
  whether the last line that reached it was blank from there. When the
  next line reaches it blank too and nothing is left of the line, every
  block below matched the previous line and matches this one the same
  way: an item that began blank closed at the previous line, paragraphs
  closed, and code and HTML blocks take an empty line. The walk stops at
  the list, the frame search runs from the top of the stack, and the
  ancestors' flags, which the previous line cleared, are left alone. An
  open extension block below the list keeps the full walk, because its
  hook sees every line. Unlike cmark's guard, which only the outermost
  list consults, every list on the stack applies the mark, so
  whitespace-only lines, block quotes and ordered lists all take it.
- **An item takes its indent off a whitespace-only line** when it holds
  content, as off any other line, and leaves the rest for the block
  inside; with less whitespace than the indent, the line is consumed
  whole as before. An item that began blank still ends at a blank line,
  whatever whitespace the line holds (decision 0066 keeps that against
  cmark).
- **A setext underline that finds only definitions goes on to the other
  block starts**, so `---` is a thematic break and `===` stays
  paragraph text, as in the specification's example.
- **An item records that it held a block** when a paragraph of
  definitions it held is removed, so it does not count as having begun
  blank.
- **A definition counts as a block for looseness**, as the
  specification and commonmark.js have it. When a paragraph of
  definitions closes directly inside an item and leaves no node, the
  parser checks whether the item's previous block ended with a blank
  line, and follows the item until it gains another block or closes,
  marking it loose if a blank line came first. The definitions are
  then the item's last block, so a blank line before them is inside
  the item and does not make it end with one: `- a`, `  - b`, blank,
  `    [r]: /u`, `- c` loosens the nested list and leaves the outer one
  tight. This follows decision 0066: cmark breaks the specification's
  text here, in both places, and commonmark.js follows it.
- **The writer keeps a definition that stands directly in a list item
  in that item**, in source order among the item's blocks, instead of
  moving it to the document's end with the others: it now decides
  whether the list is loose, and moved out, a one-item list loosened
  only by it read back tight.

## Consequences

- The deep-list shape and its variants (whitespace-only lines, in a
  block quote, ordered, blank lines in a fence, GFM) take 12 to 38 ms
  where they took seconds or did not finish. A scaling test checks each
  variant.
- Agreement with cmark on the battery's 800 READMEs goes from 797 to
  799, in CommonMark and with GFM; the last difference is cmark's
  byte-based fence offset after a partly consumed tab, where nine other
  engines agree with zMark.
- Looseness after a definition now differs from cmark 0.31.2 and
  cmark-gfm, and so does the looseness of a list around an item that
  ends with one. The cmark-gfm differential lists it under
  `definition-looseness` with the label `reference-bug`, and the
  regression corpus holds the cases with commonmark.js's output.
- Each fix has a regression file, and the line-structured generator
  that found them joins the differential suite: 1,000 cases from a
  fixed seed. Against cmark-gfm they show 24 differences, none of them
  a zMark bug, and in 23 zMark's output equals commonmark.js's. One is
  the definition looseness above. The others were zMark's behavior
  before this change, and the differences file now names each cause:
  lazy-line whitespace (17 cases) and a whitespace-only line after an
  empty item (2), both under decision 0066; a blank line inside an HTML
  block that runs to the end of an item, which leaves the list tight as
  a blank line inside a fence does (2); the fence offset after a partly
  consumed tab, which the README above also shows (1); and cmark-gfm's
  older core keeping a thematic break open across a blank line, which
  cmark 0.31.2 fixed (1). The first four are cmark 0.31.2's behavior
  too, so they follow decision 0066 and carry the label
  `reference-bug`.
