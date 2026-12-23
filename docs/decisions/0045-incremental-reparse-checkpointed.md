# 0045 — Incremental reparsing: line-checkpointed full block reparse per edit region

## Context

M11 (the last 0.2.0 milestone) calls for incremental reparsing for the
editor use case: given the previous parse's structure, reparse only the
blocks whose source spans changed, keeping the tree and re-running
inlines only inside changed leaves. The roadmap pins the contract: for
a fuzzed corpus of edit sequences, incremental parses must be
byte-identical to full parses, a benchmark must show a measured win,
and the API must work from every binding with an update call taking
(previous document, new source) and returning the new document plus a
changed-spans list.

The parser's shape (studied in the M11 kickoff, all references
`crates/zmark-core/src/parser/mod.rs` unless noted) bounds what can be
reused cheaply:

- The block phase is a single tip/continuation pass over lines
  (`run` at :655, `process_line` at :731). Nothing persists a
  line→node map; the parser's `Frame.start_line` (:69) dies with the
  parse. What survives is per-node byte spans (`Arena` entries,
  `arena.rs:24-31`) and per-leaf buffer→source `TextMap`s that the
  inline phase consumes (:1628, gone afterwards).
- Inlines are a document-wide post-pass (`parse_all_inlines`, :1594)
  run after every block closes so link reference definitions are
  document-visible. One leaf's inline parse needs: the joined text,
  the leaf's `TextMap`, `link_defs`, the leaf's span, and the
  extensions slice.
- Extension state is per-parse: `begin_parse` fires once per parse
  (:148-151), block state is per-frame `Box<dyn Any + Send>`
  (:59-62), `close` hooks get `&mut text_maps` (:2265-2272), and
  `post_process` walks the finished tree with no region notion
  (footnotes rewrites definitions and references document-wide,
  `footnotes.rs:170-198`).
- The arena is a flat `Vec<NodeEntry>` indexed by `NodeId` (:8-20)
  with working insert/remove/set_kind/set_span surgery
  (`arena.rs:212-269`) — but it is append-only and never reused for a
  second parse.
- `Document<'a>` borrows its source (`Parser.src: &'a str`, :248);
  node text can be `Cow::Borrowed` slices of it (`src_from`, :1881).

## Decision

Incrementality is built as **line-checkpointed reparse of the edit
region, plus document-wide re-derivation of what genuinely depends on
the whole document** — not as a persistent parse tree that edits mutate
in place. Concretely, a new `crates/zmark-incremental` crate owns the
mechanism; the core parser gains exactly one reusable primitive:

**1. The parser learns to start from a checkpoint and stop at one.**
`parse_with` keeps its signature and stays the truth. A new internal
entry (`pub(crate)`, exposed through the incremental crate, not the
public core API) runs the same `Parser` machinery with:

- a **prefix summary** — the previous parse's outermost block list,
  each entry carrying (kind discriminator, span, the fields an
  unchanged block must reproduce verbatim: ListData, HeadingData,
  CodeBlockData, HtmlBlockData, the extension index), and
- a **line range** to parse — everything else comes from re-scanning
  the new source's lines in the region.

The output is ordinary arena nodes for the reparsed region. The
incremental crate splices that region's nodes into a freshly built
arena for the new document: unchanged blocks' entries are copied
(`Node` is `Clone`; `Cow::Borrowed` payloads re-borrow the new source
only when the region proved byte-identical — otherwise the copy forces
`Cow::Owned`, the conservative and always-correct choice).

**2. Checkpoint placement is conservative: an edit invalidates its
containing top-level block.** The diff of old/new source (a line-level
diff over line hashes) yields the changed line range. That range is
expanded to the union of top-level blocks intersecting it, **plus**
every top-level block after it *when* the change could shift their
start offsets (insertion/deletion of bytes) — a pure replacement of
equal length still invalidates only the intersecting blocks. Any
top-level block whose *preceding* sibling changed in byte length
shifts; span correctness demands reparsing it. The unchanged prefix
before the region contributes nothing but its copied nodes.

**3. Link definitions and extension post-processing re-derive
document-wide.** `link_defs` is document-visible, so the reparsed
region's definitions merge into a fresh map built from: unchanged
blocks' *stored* definitions (each top-level block's def entries are
kept in the checkpoint, with their spans — a shifted-but-unchanged
block's def spans adjust by the byte delta) plus the region's freshly
scanned ones. `begin_parse`, `close`, and `post_process` extension
hooks run exactly as a full parse runs them: the region reparse calls
`begin_parse` for its own parse, region extension blocks close with
their hooks, and `post_process` runs over the assembled tree. An
extension whose `post_process` is not idempotent under this scheme
cannot produce a different result than a full parse, because
`post_process` always sees the fully assembled tree — the same input a
full parse would give it. Region-local `close` state starts fresh,
which is sound for every current built-in (each region is parsed as a
self-contained block sequence) and is the documented constraint for
host extensions.

**4. Inlines re-run only in changed leaves — with one deliberate
exception.** After assembly, the incremental pass walks the tree and
re-runs `parse_inlines_into` for every leaf whose block was reparsed
*or* whose joined text resolves a reference that appears in the
changed region's def set (add, remove, or redefine of a label). The
conservative rule: if the region touched any link definition at all,
every leaf re-runs inlines (defs are cheap to detect: compare the
merged def map against the checkpoint's). Leaves outside the region
whose text is byte-identical and whose def environment is unchanged
keep their inline children, copied with the block.

**5. The API.** `zmark_incremental::Editor::new(options)` holds one
options value; `update(&self, previous: &Document, new_source: &str)
-> (Document, Vec<Span>)` returns the new document (owning arena,
fresh NodeIds — callers never see ids from the old document except
through the returned changed-spans list, which reports *new-source*
byte spans of reparsed top-level blocks) plus the changed regions. A
document that did not come from the same options value, or whose
checkpoint is missing (first call), falls back to a full parse,
byte-identical by construction. Cross-binding: FFI gains
`zmark_editor_*` handles, wasm/python gain the same surface; all
route through the same safe module.

**6. Correctness bar and fallback.** Every path that cannot *prove*
the region boundary is safe (an extension block spanning the region
edge, a fenced block whose fence closed after the region, a setext
underline whose paragraph started before it) falls back to a full
reparse of everything from the last safe checkpoint. The full parse
is the oracle: the fuzzed differential corpus compares `update`
against `parse_with` byte for byte, including problems, defs and
JSON trees.

This is not the theoretically maximal scheme — it does not reuse
incomplete block tails or splice mid-container. It reuses what this
parser can prove (whole top-level blocks outside the edit region) and
re-derives what it cannot (defs, post-processing, shifted spans). For
the editor's dominant edit (keystrokes inside one paragraph of a
multi-KiB document), the win is real: the block phase re-scans only
the edited paragraph's lines plus shifted blocks' bookkeeping is
avoided by copying, and inlines re-run only in the edited leaves.

## Consequences

- `parse_with` remains the single source of truth; the incremental
  crate is a consumer of one new internal parser entry point, not a
  second parser. A divergence shows up immediately in the differential
  corpus.
- The checkpoint format is internal to the incremental crate and
  derived from a finished `Document` — no parser state survives a
  parse, so the checkpoint carries (top-level block summaries, def
  entries with spans, source length, the options fingerprint).
- The arena stays append-only; every update builds a fresh arena
  (copy-unchanged + splice-region). NodeIds are not stable across
  updates; the changed-spans list, in new-source coordinates, is the
  stable patch address for a renderer.
- The benchmark records before/after numbers in `docs/benchmarks.md`
  per the roadmap: full `parse_with` versus `update` on edit
  sequences over 10 KiB–1 MiB documents.
- The wasm size budget (0029) is untouched: the incremental crate is
  pure computation over existing types, no new dependency.
- Binding exposure (FFI, wasm, python) follows once the core is
  proven; the roadmap's done-when needs at least the JavaScript
  binding exercised.

## As-built amendment (2026-11-23, `a676b589`)

The checkpoint stage landed with two deviations from the design
above, both recorded here because they change what a later stage can
assume:

1. **`parse_fragment`, not a prefix-summary parser entry.** The
   planned "start from a checkpoint and stop at one" parser primitive
   is not built. Core gained `parse_fragment(src, options)` instead:
   the ordinary `Parser` machinery run over a source *slice* that
   must start at a line start, with no `begin_parse` and no
   `post_process`, spans staying in fragment coordinates (the caller
   shifts them). The incremental crate reuses it by reparsing
   `[prefix_end, len)` — a *suffix* region, not an isolated edit
   region — which makes the region rule simpler and strictly more
   conservative than the design's "intersecting blocks + shifted
   tail": every block from the first changed one to the end is
   reparsed, so span-shift bookkeeping for copied tails disappears
   (only the prefix is copied).

2. **Definitions are not seeded; the fragment must be bracket-free.**
   The design's seeded-defmap primitive was prototyped
   (`parse_fragment_with_defs`) and reverted as unsound: a definition
   inside the fragment must shadow its seeded label per first-wins,
   and reproducing the scanner's titled-definition decisions out of
   context is exactly the kind of divergent reimplementation the
   differential corpus exists to catch. The landed guard is trivially
   sound: if the fragment source contains any `[`, `update` falls
   back to a full parse. A fragment with no `[` can contain no
   definitions and no reference links/images/footnotes, so the
   prefix's map carries over verbatim and resolution cannot differ
   from the copy it replaces. The other as-built guards (extension
   nodes, multi-region edits, byte-identity confirmation of the
   prefix, defs crossing the boundary, hard boundaries: list, block
   quote, setext, indented code) follow the design's fallback rule:
   every path that cannot prove safety full-parses.

The differential oracle also deviates from the design's wording: it
never compares arena sizes. A full parse legitimately leaves
unreachable block-phase text nodes behind (the document-wide inline
pass clears each leaf's text children and re-allocates inline nodes;
the originals stay in the arena), so only the reachable tree (kinds,
attrs, ownership, spans via the tree dump), defs, the def map and
problems are observable and compared. The identical-sources path,
which the design did not call out, is assembly with an empty fragment
— and the corpus caught a real bug there (the first draft parsed the
whole new source as the "fragment" and double-appended every block).

Benchmarks, the fuzz loop over the differential corpus, and binding
exposure remain open items under this decision.

## As-built amendment (2026-11-23, `9d1d7ffa`) — metadata checkpoint, copied tail

The benchmark of the checkpoint stage showed `update` 1.35x *slower*
than a full parse (64.3 µs vs 47.2 µs per keystroke at ~10 KiB). Two
design changes removed the overhead and flipped the ratio to ~2.25x
*in favor of* incremental (24.1 µs vs 53.9 µs; 2.67x/2.70x faster
updates than the checkpoint stage):

1. **The checkpoint is metadata only.** Instead of snapshotting every
   top-level block's subtree into `CopiedNode` lists, the checkpoint
   carries one entry per top-level block: its byte span, its root
   `NodeId`, and a `tail_continues` flag (list, or unfenced code
   block). `update` takes the previous document by reference, so
   mounted blocks re-`alloc` in the new arena reading kinds, attrs and
   ownership straight out of the previous document's arena — the
   caller already keeps that document alive across the call, which the
   signature now states. The extension-node scan is gone as dead
   weight: with no extensions registered none can exist, because only
   extension hooks create them, so `checkpoint_from` always succeeds
   for a plain parse.

2. **The reparse window ends at a hard boundary; the tail is copied,
   not reparsed.** The window starts at the first changed block as
   before. Its end is chosen among the later block boundaries: the
   first one where both sources end the boundary with a blank line,
   the block before it does not continue across blank lines (no list,
   no unfenced code block) and the window's own last block does not
   either. Everything from that boundary on is byte-identical in both
   sources (the diff's common suffix), so its blocks mount from the
   previous arena with every span shifted by one delta. Window parses
   are capped at eight attempts; a window that would contain `[`
   ends the search (the guard is monotone in the window size) and the
   end-of-document window decides it. No qualifying boundary falls
   back to the end-of-document window, still subject to the bracket
   guard. A problem straddling a partition boundary (prefix or tail)
   also full-parses.

The line diff dropped its FNV hash: candidate equal lines are compared
byte-for-byte in the first place, so equality is exact by construction
and the hash pass is gone. `line_hash` is no longer part of
`test_support` (its only consumer was the removed hash prefilter).

## As-built amendment (2026-11-23, `1b4a70e3`) — property battery, two fallback-path fixes

The fuzz loop the design named is a `proptest` battery
(`crates/zmark-incremental/tests/properties.rs`, seed 2026_1123,
regression file checked in) over generated paragraph documents:
single edits of four kinds and chains, every result checked against
a full parse through the lockstep oracle. Its first run found two
arithmetic bugs in the fallback paths the 33 hand-written tests had
missed; both are fixed and pinned in `tests/regressions.rs`:

1. `hard_boundary` indexed `blocks[first - 1]` after checking only
   `prefix_end == 0`. With leading blank lines the first block starts
   after byte 0 while `first` is still 0, and the subtraction
   underflowed. The check now keys on `first == 0` (no copied blocks,
   nothing can continue into the reparse), and a new `blank_prefix`
   gate accepts a first block preceded only by whole blank lines —
   which a full parse turns into no blocks, no definitions and no
   problems, so dropping them changes nothing — and full-parses
   anything else.

2. The prefix-identity check sliced `old_source[..prefix_end]` on the
   claim that the first changed block's start lies inside both
   sources. Deleting the first paragraph of a longer document breaks
   the claim for the new source (its first block starts at 0), and
   the slice panicked out of bounds. The claim is now checked before
   slicing; a violated claim takes the full parse.

Binding exposure stays an open item, recorded as follow-up in
ROADMAP.md "After M11": the C ABI and the JavaScript binding do not
carry the update call in 0.2.0.

## Amendment (0.3.0)

Decision 0050 extends the fast path to documents parsed with
block-local extensions and fixes two window bugs this design shipped
with: a window that ended while a fence was still open, and a window
that started after its first line's indentation.

## Amendment (1.0.0)

A window may be empty. When whole blocks are deleted, nothing is left
to reparse between the prefix and the next block; the search for the
window's end stopped there, and the update reparsed to the end of the
document. It now tries only the next block's first line, which must
still start a block.

An edit in a document's first block took the full parse. The gate on
what stands before that block asks for whole blank lines, and it read no
text at all as something else. Such an edit now reparses the block, like
an edit in any other; one that adds a byte order mark still takes the
full parse.

`windows.golden` records how many lines each
update offers to a counting extension, so a window that grows at its
end shows, as one that grows at its start already did.
