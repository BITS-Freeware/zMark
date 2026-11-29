# 0056 — Footnote definitions stay in place, and footnote documents update incrementally

## Context

Decision 0050 gave every built-in but footnotes a fast incremental
path. The footnote pass rewrote the tree in ways a second run could
not undo. It moved each referenced definition to the end of the
document, detached the unreferenced ones, and replaced each
reference whose label matched nothing with a new text node. An
update copies unchanged blocks from the previous document, and those
blocks had already lost their definitions and their unresolved
references. So the update could not run the pass again, and every
configuration with footnotes, the `all` bundle included, took a full
parse on every keystroke.

## Decision

The tree keeps every footnote definition where it was written, and
the pass writes only attributes and the children of its own nodes:

- A definition gets `name` and `total_references` when it is the
  last of its normalized label, and `ix`, its first-reference
  number, when something references it. A definition nested inside
  such a definition gets `nested`.
- A resolved reference gets `name`, `ix` and `ref_num`. An
  unresolved one gets its literal text, `[^label]`, as a child, and
  the pass records the broken reference as before.
- Every run first removes what an earlier run wrote, so running the
  pass again over a tree it already processed gives the result it
  gives on a fresh one.

The renderer places the definitions as before. A referenced one
renders at the end of the document in first-reference order, and an
unreferenced one renders nothing. An orphan, whose label a later
definition overwrote, renders where it was written. A definition
nested in a referenced or unreferenced one renders only when the
definition holding it does, through a placeholder in that
definition's HTML, so the numbering and the section's opening tag
land exactly where they did.

Two rules in the core's renderer make a block that renders nothing
look absent:

- An extension block that renders nothing leaves no line break
  behind.
- An extension child that renders nothing is not passed to its
  parent's render hook.

The extension API gains a fifth class, `Incremental::DocumentPass`,
and the hook `Extension::owns_problem`. A document pass is a
whole-tree pass that may also replace the children of its own nodes
and record problems. It must reset everything an earlier run wrote,
and `owns_problem` must claim exactly the problems it records. The
update drops the previous document's claimed problems, then runs the
pass again over the assembled document. A whole-tree pass registered
before a document pass sends the update to a full parse, because it
would read what the previous run wrote. Footnotes declare
`DocumentPass`.

## Consequences

- Footnote documents update incrementally. On GFM documents with a
  footnote per section (`benches/update.rs`), an update costs 3.0x
  less than a full parse at 10 KiB, 2.5x less at 100 KiB and 2.4x less
  at 1 MiB. The pass walks the whole tree on every update, so the
  gain is smaller than on GFM alone.
- The HTML and the problems are unchanged. On 100,000 generated
  footnote documents under seven option sets, both matched the
  previous implementation byte for byte, apart from the table fix of
  decision 0055.
- The tree changes shape for anyone who walks it, such as the JSON
  AST and the CommonMark writer. Definitions sit in source order, an
  unreferenced definition is present with `total_references` of 0,
  and an unresolved reference is a `footnote_reference` node holding
  its text, not plain text.
- The mdast export no longer re-homes definitions, and it keeps the
  unreferenced ones as remark does: 11 of decision 0055's differences
  are gone.
- A host extension block that renders nothing as a tight list item's
  first child no longer leaves a line break: `<li></li>` where it was
  `<li>\n</li>`.
- `Incremental` gains a variant, which breaks an exhaustive `match` on
  it in a host's code.
- The update sweep (`tests/extensions.rs`) runs 52,200 updates under
  18 option sets, footnotes and the `all` bundle among them. The
  property battery's editor set includes footnotes. 120,000 random
  updates of generated footnote documents matched a full parse.
