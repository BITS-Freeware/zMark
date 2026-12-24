# 0092 — Strikethrough and email addresses from the scan

## Context

Decision 0089 put GFM on the one-call path, except for two kinds of
leaf block, which still parsed into the tree: a leaf whose text holds
an `@`, because the autolink extension finds email addresses in a pass
over the tree's text nodes, and a leaf whose text holds a `~`, because
strikethrough makes nodes of its own kind, which the renderer streams
through hooks that take the node's place in the arena. Before parsing,
every leaf's text was searched for the two bytes. On the 256 KiB
README document that left GFM at 13.50M instructions through a session
against CommonMark's 10.85M (pulldown-cmark 11.73M with its GFM
options); the search and the tree for those leaves were 0.77M of the
difference. On the battery's 120 timed READMEs a session converted 273
MiB/s with GFM against 328 in CommonMark and pulldown-cmark's 293.

The tree adds nothing for either. Strikethrough's hooks write `<del>`
and `</del>` and read only the node's kind. The email pass splits runs
of adjacent text nodes outside links, which the scan has as runs of
adjacent text cells.

## Decision

- **The scan renders an extension's nodes** when every kind the
  extension declares streams (`stream_kinds`), holds inline text or no
  children, and has no `render_kind` hook. Its trigger bytes no longer
  send a leaf to the tree. The one-call walk calls the streaming hooks
  at the node's cell, before and after its content.
- **Such a node has no place in a tree.** Its `StreamNode` carries a
  stand-in arena that holds one node with no parent and no children, so
  `index`, `previous` and `last_child` are `None`. The contract of
  `Extension::inline_from_scan` already says that no render hook reads
  the nodes under a leaf block; it now also says that an inline trigger
  makes nodes of its own extension's kinds only, since the scan must
  know before parsing which nodes it may meet.
- **An extension can link text from the scan.** `Extension::link_from_scan`,
  default false, declares that all its pass does to a leaf is link
  stretches of the leaf's text, and `Extension::text_links` finds those
  links in one run of adjacent text outside any link, as a `TextLink`:
  the run's bytes the link covers and its destination. A leaf that
  holds such an extension's text mark renders from the scan; the walk
  joins each run of text cells and escaped characters, as the tree's
  adjacent text nodes join for the pass, and hands it to the renderer,
  which writes each link as a link node with that text renders. Several
  linking extensions take the run in registration order, each over the
  stretches the ones before it left, as their passes meet the text
  nodes on either side of a new link. A link that is out of order,
  empty, overlapping or off a character boundary is left out rather
  than trusted. The autolink extension declares it and finds addresses
  with the scanner its pass uses.
- **Marks link from the scan only where the inline parser notes them**
  (decision 0086); otherwise, as before, a leaf holding one goes to the
  tree.
- **Not done: a run that ends only before a `w` or `:` pair.** The text
  run stops at every `w` and `:`, the autolink triggers, and reads on
  where the next byte rules the trigger out. A search that looked at
  each byte's successor and skipped such bytes in one step cut GFM's
  mispredicted branches by 7% on the 256 KiB document but added 0.49M
  instructions, and ran 3% slower on the READMEs.

## Consequences

- One-call HTML with GFM through a session takes 4.3% fewer
  instructions and 4.3% fewer simulated mispredicted branches on the
  256 KiB document (12.92M and 138.3K, from 13.50M and 144.5K), 3.2%
  fewer instructions on twenty timed READMEs (9.50M, from 9.81M), and
  3.8% fewer on the Rust book's English chapters (49.6M, from 51.6M).
  GFM now costs 1.18 times CommonMark on the 256 KiB document, from
  1.24.
- On the 120 timed READMEs, medians of three interleaved rounds, a
  session converts 283 MiB/s with GFM where it converted 275 on the
  same machine and run (pulldown-cmark 295), and the English chapters
  373 where they took 363 (336). CommonMark takes 0.7% more
  instructions, the walk's check for a run to link at each text cell,
  and converts 324 MiB/s where it converted 328 (303), inside this
  machine's noise.
- The tree path, and every tree, are unchanged. Every HTML string is
  too: the one-call path matches parsing and rendering, and writes what
  it wrote before, on 4,777 documents from the battery (its READMEs,
  held-out documents, prose chapters, spec examples with each line
  ending, and 237 pathological inputs) and on the `to_html` fuzz
  corpus, in CommonMark, with GFM, and with every built-in extension.
- An extension that allows the scan (`Extension::inline_from_scan`)
  now promises that its inline trigger makes nodes of its own kinds
  only. The built-ins that allow it keep the promise. A document
  rendered with any of the others, highlight and inline math among
  them, still goes through the tree.
- The full WebAssembly module grows by 3,975 bytes raw and 1,283
  gzipped, to 1,051,528 and 439,778, past decision 0029's 1 MiB raw
  budget, which is amended to 1,088 KiB. The HTML module grows by 4,178
  and 2,288, to 448,621 and 194,928, inside its budget (decision 0075).
  Two of the new functions were rewritten smaller first, saving 831
  bytes of code.

## Amendment (2026-12-24): a linking pass that reads every text node

A linking extension's pass meets the scanned leaves in the scan only
while it is handed the marked leaves. It is handed none when an
earlier pass changed the tree, or when a block hook put text holding a
mark outside every leaf block, and then it reads every text node in the
tree, a scanned leaf's unparsed text among them. The autolink pass
linked an email address there, and the scan, which reads only a leaf's
text nodes, left the address out of the HTML. A one-call parse that
left any leaf to the scan now stops its passes before a linking
extension's pass that would get no marked leaves, and the document goes
through the tree, as one whose reference budget ran out does. The
built-in extensions put no text outside the leaves, and none of their
passes before autolink's changes the tree, so their documents keep the
one-call path; `tests/one_call_gfm.rs` builds such text with a hook of
its own.
