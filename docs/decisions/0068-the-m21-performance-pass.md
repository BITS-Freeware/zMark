# 0068 — The M21 performance pass

## Context

M21 asked for four things: halve the throughput gap to pulldown-cmark
that decision 0013 left, make updates of large documents proportional
where it matters, give the WebAssembly module more headroom without
removing features, and keep the spec at 652 of 652.

The first adopter set the large-document target. Its notes are capped
at 1 MB, about 25,000 blocks, edited a keystroke at a time, and each
update should take less than a frame. Before this work an update of
such a note with GFM, footnotes and heading identifiers took about 41
to 54 ms natively and 48 to 61 ms in WebAssembly, of which most went
to copying the unchanged blocks into a new arena, dropping the old
one, and running the footnote and heading passes over the whole tree.

Profiling the parse from decision 0013's starting points showed the
same costs everywhere: a heap allocation for almost every piece of
text, names of extension kinds and attributes copied as `String`s, a
child `Vec` per node, and byte-at-a-time scans.

## Decision

Parsing and rendering:

- Text borrows the source. Paragraph, code and HTML block text is
  gathered as a slice of the source while its lines follow one another
  there, and copied only at the first line whose prefix, tab or line
  ending had to change (`Gathered`). Inline text, code spans, inline
  HTML, labels and the fields of link reference definitions borrow the
  same way. A parse allocates only for text that differs from the
  source.
- Children live in one shared list per arena, each node owning a range
  that moves to the end at twice the room when it outgrows its place.
  `NodeEntry` no longer has a `children` field; the arena's
  `children`, `push_child`, `take_children`, `set_children_from` and
  related methods are the interface.
- Line ends and escapable bytes are found eight bytes at a time with
  safe word arithmetic, the inline scanner builds its extension
  dispatch tables once per parse, and the HTML renderer writes
  constant tags and escaped text straight to its output.
- Extension kinds and attribute names are `Name`s: a static string or
  a shared one, so copying a node never copies them. Hooks take
  `impl Into<Name>`, so string arguments keep working.

Incremental updates:

- `Editor::update` returns a document that borrows only the new
  source. Kept nodes' borrowed text moves to the same bytes of the new
  source, and anything else is copied. The bindings keep only the
  newest source alive, which fixes a use-after-free their
  one-generation retention would have allowed once nodes borrow.
- `Arena::copy_subtrees` copies each run of unchanged blocks with
  exact child ranges instead of growing lists node by node.
- `Extension::post_process_window` lets a whole-tree pass settle the
  reparsed window alone when it can prove the rest of the document is
  unaffected. Heading identifiers do when the window keeps its slugs,
  and footnotes when it keeps its labels. Otherwise the pass declines,
  writes nothing, and runs over the whole tree as before.
- When a whole-tree pass does run, the arena tracks which nodes it
  changes (`track_changes` and `take_changes`, compared with each
  node's state before its first write), so the changed spans start at
  the first block the pass changed, not at the first block it touched.
  A pass that runs again over blocks it settled must write nothing:
  the footnotes pass now keeps a broken reference's literal child when
  it is already right.
- `Editor::update_owned` takes the previous document by value and
  moves its nodes to the new source (`Arena::into_rebased`) instead of
  copying them. The replaced blocks are released in place and the
  arena is compacted once released nodes outnumber the live ones.
  Every binding exposes it: `OwnedDocument::update_in_place`,
  `zmark_update_in_place`, `updateInPlace`, `update_in_place` and
  `updateInPlace(_:)`. The copying update stays: one assembly path
  for both was tried, and copying a whole arena through it made the
  copying update about three times slower.
- Passes run in registration order, so an update is incremental only
  when block-local passes come before whole-tree passes and document
  passes before the other whole-tree passes (decision 0056). The
  canonical order, the one the `all` set registers (GFM, then
  footnotes, then heading identifiers), satisfies it. The extension
  API guide now says so; any other order still gives the right
  document, through a full parse on every update.

The WebAssembly module:

- The entity table packs its names and replacement texts into two
  strings with `u16` end offsets.
- The JSON tree and mdast exports no longer need `serde`. Shallow
  values are a small `Json` type written by the existing JSON writer
  with `serde_json`'s formatting. Its numbers are a `Number` that can
  hold only an `i64` or a `u64` value, so each is written exactly and
  formatting one never needs `i128`. `serde` is an optional default
  feature of `zmark-mdast` and `zmark-json`, and the workspace builds
  the bindings without it.
- `opt-level = "z"` was measured and rejected: the module came out
  smaller but parsed about twice as slowly.

## Consequences

- Throughput, update times and module sizes before and after are in
  `docs/benchmarks.md`. On the corpus zMark went from 3.80x behind
  pulldown-cmark to 2.09x, level with comrak; what remains is mostly
  the tree, which pulldown-cmark never builds and the exports, hooks
  and incremental updates need. The 1 MiB note updates in about 2.5 to 4.5 ms
  in place natively and 5.6 to 9.4 ms in WebAssembly, under a frame.
- What remains grows with the document: the line diff, and one pass
  over every node to move it to the new source. An edit that changes
  a heading's slug or a footnote label also runs that pass over the
  whole tree.
- API changes for M22 to review: `NodeEntry.children` is gone,
  `Editor::update`'s lifetimes say the result borrows only the new
  source, `ExtNode.kind` and attribute names are `Name`s, mdast fields
  that held a `serde_json::Value` hold a `Json` (with `Number`), and the arena gains
  `copy_subtrees`, `track_changes`, `take_changes`, `into_rebased`,
  `release_subtrees`, `released` and `compact`.
- A binding that holds a document in place has no previous document
  to fall back to if the engine panics; the safe layer parses the
  current source again, so the handle stays usable, reports the whole
  source as changed, and carries the extension errors of that parse.
  Errors a panicked run latched are dropped on every path, so they are
  never reported with a later document.
- After an in-place update, node ids are no longer in document order.
  Nothing in zMark relies on that order.

## Amendment (2026-12-16): pulldown-cmark builds a tree

The premise above, that pulldown-cmark streams events without building
a tree, is wrong. pulldown-cmark's first pass builds a `Tree<Item>` of
the whole document's blocks and inline items (about 12 MiB for a 4 MiB
document), and its events walk that tree. The cross-engine benchmark
battery's assessment (2026-12-15) measured where zMark's gap really
was: allocator traffic, node size and repeated scans, not the tree
itself; comrak, also a tree engine, ran at 105 instructions a byte
against zMark's 120 and pulldown-cmark's 59. Decisions 0072 (compact
node storage), 0073 (fewer allocations per node) and 0074 (less fixed
work per parse) act on those causes, and `docs/benchmarks.md` records
the comparison at equal options.
