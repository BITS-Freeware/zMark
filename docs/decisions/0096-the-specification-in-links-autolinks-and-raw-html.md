# 0096 — The specification in links, autolinks and raw HTML

## Context

Mutation testing left survivors in the hand-written scanners for links,
autolinks, raw HTML and link reference definitions: a bound moved by one,
and no test noticed. Rather than write a test for each survivor, a new
suite states the specification's grammar for these constructs a second
time, as patterns, and puts every short string over a small alphabet
through both (`crates/zmark-core/tests/inline_grammar.rs`). It found
seven places where zMark broke the specification.

Three were zMark's own, and cmark 0.31.2 does not share them:

- `<a@b->` was an email autolink. A domain label may not end in a hyphen;
  the scanner checked labels of three bytes and more.
- `[a]: /u (x(y)` was a definition. A title in parentheses holds no
  unescaped parenthesis. Inline links already refused it: definitions had
  scanners of their own for labels, destinations and titles.
- A definition's label had no length limit, so one over the limit of a
  reference's label vanished from the document and nothing could refer to
  it.

Four copied cmark 0.31.2, which departs from the specification where
commonmark.js follows it:

- `<!-- a --->`, `<?a??>` and `<![CDATA[a]]]>` were text. Each construct
  ends at the first `-->`, `?>` or `]]>`; cmark's scanner steps over two
  or three characters at a time and can step over the closer's start.
- `[a](< b >)` linked to `b`. A destination in angle brackets is every
  character between them.
- `[a](\&amp;)` linked to `&`. An escaped `&` is an ordinary character, so
  no reference starts there and the destination is `&amp;`. cmark decodes
  references first and removes backslashes second.
- `[a](&#92;*)` linked to `*` for the same reason. A character a
  reference stands for has no meaning of its own, so the destination is
  `\*`. Titles and info strings were read the same way.

## Decision

- zMark follows the specification in all of them, as decision 0066 says.
- A definition's label, destination and title are scanned by the inline
  link's scanners. A definition's bare destination so also takes the
  inline link's limit of 32 nested parentheses, as cmark's does.
- A comment, an instruction, a declaration and a CDATA section run to the
  first place their closer stands.
- Destinations, titles, info strings and the labels in exported trees
  resolve escapes and references in one pass, by one function.
- An info string is still trimmed after it is decoded, as cmark does: the
  specification does not say which comes first.
- A label may be 1,000 bytes long, one more than the specification says:
  cmark and commonmark.js agree on 1,000.

## Consequences

- HTML output changes for these inputs, and a document's tree with it.
- The core differential accepts each difference from cmark, by taking the
  misread text out and requiring that the outputs then agree. Four cases
  of the cmark-gfm differential are listed under a new group,
  `destination-edges`, and three that were listed now agree.
- A regression fixture pins each of them, but for the label limit, which
  `mutants_inline_scan.rs` pins.
- The grammar suite takes about ten seconds in a debug build.
