# 0067 — The email pass merges only the text nodes it links

## Context

The autolink built-in finds email addresses in a post-process pass.
It ported the reference's order: `cmark_consolidate_text_nodes` first
merged every run of adjacent text nodes in the document, then the scan
split each merged node at its addresses. The inline parser leaves text
in several nodes wherever a trigger, a delimiter or a character
reference ended one, so the merge touched almost every paragraph.

M20's mutation run of smart typography left a survivor in the check
its post-process pass uses to put the source's characters back inside
math (decision 0051). Following it up found a bug the mutant only
pointed at. The pass finds its replacements as whole text nodes, and
when autolink ran first, the merge had already joined them with the
text around them. The canonical order, which the `all` set uses,
registers autolink before smart typography, so under `all` (or any
list that names autolink first) `$a--b$` rendered `a–b` inside math,
against decision 0051.

The merge cost more than that. A merged node that a character
reference or an escape had changed is no longer the source byte for
byte, so each link split from it took the whole run's span instead of
its own. And the JSON and mdast exports showed a different tree with
autolink on than off, for paragraphs that hold no address at all.

## Decision

- The email pass scans each run of adjacent text nodes as one text, as
  the reference scans its merged node, so an address split across
  nodes links whole and every address the reference links still links.
- It merges only the nodes an address touches, with the addresses that
  share one of them, and splits that node at its addresses. Every other
  node of the run keeps its content and span.
- An address that starts its run keeps the reference's empty text node
  before it. An address after another node of the run has that node as
  the text before it instead.
- The extension API guide says so: a pass should leave alone the nodes
  it does not rewrite, because the passes after it may need them.

## Consequences

- HTML is unchanged except where the bug showed: smart typography's
  replacements inside math go back to the source's characters whatever
  order the extensions are registered in. Regression tests in
  `crates/zmark-ext/tests/email_runs.rs` cover the full set, both
  orders and the node shapes.
- The exports keep the inline parser's text nodes around addresses,
  the same tree as with autolink off. Links split from text that a
  character reference changed elsewhere in the run get their own spans.
- Smart typography still finds its replacements as whole nodes, so a
  loaded extension's pass that merges text nodes before it would hide
  them again. The API guide's rule is the guard; the core does not
  enforce it.
