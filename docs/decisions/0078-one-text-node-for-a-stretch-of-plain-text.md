# 0078 — One text node for a stretch of plain text

## Context

The inline scan stops at every byte that could begin a construct: an
asterisk, a bracket, a backslash, an ampersand, a less-than sign, and
each extension's trigger bytes. Where the byte began nothing, the scan
made a text node of the byte alone and went on, so the text before it,
the byte, and the text after it reached the tree as three nodes.
`a * b [c] d_e` was nine text nodes. With the GFM autolink
registered, whose trigger bytes are `w` and `:` among others, an
ordinary sentence was cut at every `w` and every colon.

Nothing in the output showed it, since adjacent text nodes render as
one text. The tree did: every piece is a node to allocate, attach,
visit in every pass, and render, and every consumer that reads text
(a search index, a word count, an extension's pass, the JSON tree
export) saw a sentence in fragments and had to join them itself. The
autolink's email pass already did so for the runs an address touched
(decision 0067), and the mdast export merges text as its format
requires.

## Decision

- **Text cells that are one stretch of the leaf's text attach as one
  node.** When the inline cells move to the arena (decision 0077), a
  run of text cells joins into a single text node when each starts
  where the one before it ends and each reads exactly as the bytes of
  the leaf's text that its range covers. The node borrows that
  stretch, and its span runs from the first cell's start to the last
  one's end.
- **Text the parse changed stays a node of its own.** A decoded
  character reference and an escaped character do not read as the
  bytes they cover, so each keeps its node and its span. Every text
  node therefore either reads exactly as the source bytes its span
  covers, or is one decoded piece. Spans stay exact, which a merge of
  unlike pieces would lose.
- **Joining happens once, at attachment.** Delimiter runs, bracket
  openers, and the cells around them are still separate while the
  inline phase works, because emphasis and link matching split and
  remove them. Only what is left as plain text when the phase is done
  is joined.
- **A trigger byte that cannot act does not end a text run.**
  Decision 0079 lets an extension say what must follow its trigger
  byte, and where that does not follow, the scan reads on. Text is no
  longer cut at a byte only because an extension listed it.

## Consequences

- HTML output is unchanged: the comparison harness of decision 0077
  holds byte for byte on its 34,000 documents, and the tree with
  adjacent text nodes joined on both sides is the same tree, except
  for the email spans below.
- **Trees have fewer text nodes.** A caller that walked a paragraph's
  children and expected a text node per piece sees one node where the
  pieces were plain. The JSON tree export shows the same change; its
  schema is unchanged. The mdast export, the CommonMark writer, and
  the HTML renderer write what they wrote before.
- An extension's `post_process` pass that scans text sees whole
  stretches. Smart typography needed no change, and the autolink's
  email pass only the one below.
- The email pass now places each piece it cuts from a text that is
  not the source byte for byte (one that holds a decoded reference)
  from the text's common front and back with the source. Before, every
  piece of such a text took the whole text's span, so the spans of 198
  of the harness's records are tighter.
- On the 256 KiB document the tree has 1% fewer nodes as CommonMark
  (9,679 to 9,577), 10% fewer with GFM (10,890 to 9,782), and 20%
  fewer with every built-in extension (12,565 to 10,069). The
  CommonMark instruction count is level, because finding the runs
  costs what the saved nodes gain there; the gain is with extensions,
  whose trigger bytes cut the most.
