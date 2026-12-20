# 0090 — One walk from the inline pool to the tree

## Context

The inline phase scans a leaf block's text into a pool of cells, a
linked list that emphasis matching, brackets and extensions edit in
place, and then copies the surviving cells into the arena as the
leaf's inline nodes. M27 of the performance roadmap planned to drop
that copy: inline nodes would go into the arena as they were scanned,
and a finished leaf would write only its child ranges.

M29 (decision 0088) then made the pool the one-call HTML path's
representation: with no extension that needs the tree, a leaf renders
straight from its cells and never enters the arena, and decision 0089
did the same for GFM. The tree path remains for everything else: every
caller of `parse`, the incremental editor, the exporters, render hooks
that read inline nodes, and the cross-engine battery's headline row,
which parses and then renders.

On that path, the copy cost about 300 instructions per inline node, a
fifth of a parse and render of README text. Each list of cells was
walked once to count its nodes and again to copy them; a third walk
before both widened container spans over their children; each child
list was opened at its count and filled place by place, with each
child's parent recorded after it was made; and each string went
through a closure that compared it with the source.

## Decision

- **The pool stays,** since the one-call path reads it, and the copy
  becomes one walk over each leaf's surviving cells.
- **Nodes are made parent first, left to right,** as before, so ids
  run in document order and the leaf's emptied text node still becomes
  the first one; each node records its parent as it is made
  (`Arena::alloc_under`, `remake_under`).
- **A list's nodes wait on a stack** until the list ends, and then go
  into the arena as their parent's child list at once, in exactly its
  length (`Arena::fill_children`), into the room the parent had when
  they fit. No list is counted first, and the arena's
  `open_children`, `put_child` and `close_children` are gone.
- **A container's span widens as its list ends,** over the ranges its
  children covered, instead of in a walk before the copy; an escaped
  character's wrapper counts with its backslash, as the earlier walk
  counted it.
- **A string that is a slice of the source borrows it** on an inlined
  check; only a string that is not compares bytes, out of line.

The planned design was set aside. Writing cells into the arena as they
are scanned would leave the scan with two representations, the pool
for one-call HTML and arena nodes for the tree, or move one-call HTML
onto arena nodes and put back on its path the conversion of each
string to the source's lifetime and an allocation per link, which M29
took off it. Every emphasis match, bracket and extension edit would
work on arena nodes with a side table of links and ranges.

## Consequences

- One parse and render of the 256 KiB README document takes 13.20M
  instructions in CommonMark where it took 13.92M, and 14.94M with GFM
  where it took 15.58M; twenty of the timed READMEs 4.7% fewer in
  CommonMark and 4.2% fewer with GFM; a 98-byte comment 17.7K where it
  took 18.1K. The one-call path does not change.
- Trees do not change: on the battery's 2,582 documents, 1,958 held-out
  and line-ending variants and 237 pathological inputs, in CommonMark
  and with GFM, through one-off parses and a session, every node's id,
  kind, span, parent, children, attributes and owner, and every
  problem, are what they were. The arena gains no dead slots, and
  change tracking and the incremental editor's copies see the same
  writes.
- The span widening fires on none of those documents, the fuzz
  corpus, or any test: emphasis matching nests its ranges. It stays as
  the guard of the invariant that a container's span covers its
  content, and unit tests drive the walk with cells whose ranges need
  it. A property test holds every inline tree to its parents, its
  spans and its document order.
- The copy still costs about 200 instructions per node. Cells that
  hold their text as a range of the leaf's text, with nothing to drop,
  would make both the scan and the copy cheaper; that is a change to
  most of the inline parser, left for later.
