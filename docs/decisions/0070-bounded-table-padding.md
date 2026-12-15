# 0070 — Bounded table padding

## Context

A GFM table pads every body row that has fewer cells than the header
with empty cells. A header of c cells over r one-cell rows therefore
asks for about c × r cells from about 4c + 2r bytes: an independent
assessment of the cross-engine benchmark battery found that 24 KiB of
input (a 3,000-column header over 3,000 one-cell rows) made zMark
render 90 MB of HTML, build 9 million nodes, use 3.6 GB of memory and
take 5.5 seconds. `Options::safe()` did not bound it, because neither
the nesting limit nor a sensible input-size limit applies. This broke
the promise in `docs/security-model.md` and decision 0010 that work
and memory are linear in the input.

The reference implementations bound it in two different ways.
cmark-gfm stops adding rows to a table once that table has padded more
than 524,288 cells (`MAX_AUTOCOMPLETED_CELLS`), and the remaining lines
become a paragraph. Its limit is per table, so many tables each just
under it still amplify: 24 KiB of 725 × 725 tables render 26 MB of
HTML in cmark-gfm. comrak keeps one count for the whole document and
stops at the larger of 500,000 and the input length, which bounds the
padding of the whole document.

A document-wide count makes a table's rows depend on every table
before it. zMark's tables are block-local (`Incremental::BlockLocal`):
an incremental update reparses only the edited blocks, and that is
exact only because a block parses the same wherever it sits. A
document-wide count would need either a full parse after every edit
for any document with a table, or new machinery to carry the count
across reused blocks and to detect when an edit moves the limit for a
block it did not touch.

## Decision

A table stops taking rows once the cells it has padded pass a limit
that depends only on its own bytes:

```
limit(b) = min(524,288, max(16,384, 32 × b))
```

where `b` counts the table's rows read so far, header and delimiter
rows included, each with its line ending. The check runs before each
row, as cmark-gfm's does, and a row line the table refuses starts
whatever block it would start outside a table, as in cmark-gfm.

- The rule is local to the table, so tables stay `BlockLocal` and
  incremental updates stay exact with no change to the update.
- Padding is linear in the input for any arrangement of tables. Every
  column costs at least a byte in the header row and two in the
  delimiter row, and every row at least two bytes with its line
  ending, so a table of `b` bytes can pad at most `b² / 6` cells. Where
  the floor is the larger term this caps padding at `√(16,384 / 6)`,
  under 53 cells per byte, and elsewhere the factor 32 does: a
  document of n bytes pads fewer than 53n cells. The 3,000 × 3,000
  table now renders 4 MB in 0.25 s with 163 MiB peak, and 24 KiB of
  725 × 725 tables 5.4 MB with 217 MiB, against comrak's 5 MB and 130
  MiB.
- No table a person writes reaches the limit: the floor alone covers a
  100-column header over 160 one-cell rows, and a row's own bytes pay
  for 32 padded cells each. Where the 524,288 ceiling binds, zMark cuts
  the table at the same row as cmark-gfm, and its output is identical.
- The constants are public (`zmark_ext::tables::padding_limit` and the
  three constants), so a host can see the rule. They are not options:
  no host needs unbounded padding, and an option would let a host turn
  linearity off.
- This amends decision 0010's third point. The default still imposes
  no nesting or size limit; table padding is bounded because without a
  bound the engine cannot keep the linearity that point promises.

The alternatives were cmark-gfm's per-table ceiling alone (keeps the
26 MB multi-table case), comrak's document-wide count (bounds a whole
document more tightly at large sizes, but makes tables non-local, which
costs incremental updates their exactness or their speed), and
rendering padded cells from a count instead of nodes (saves memory but
not the output, which is the amplification).

## Consequences

- Linearity holds again for tables, and `docs/security-model.md` says
  how padding is bounded.
- Output differs from cmark-gfm only for tables that pad more than 32
  cells per byte of their own rows beyond the first 16,384 cells,
  which no hand-written table does; the GFM specification's examples
  and the cmark-gfm differential are unchanged.
- Padded cells are still nodes, two each. The node storage work after
  this decision makes each cheaper; the number stays bounded by this
  rule.
- The cross-engine battery's worst-case set gains the wide-table and
  many-tables shapes, so a regression shows there too.
