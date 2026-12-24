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

## Amendment, 2026-12-24: a link in a link, and where a language ends

Two more of the same kind. The inputs of other engines' test suites,
and every short document over small alphabets, went through zMark,
cmark 0.31.2, commonmark.js, and three more engines, and each
difference was read against the specification.

- `[[a](b)[x]](c)` was a link around a link. The specification says
  links hold no links: when a link forms, every `[` before its opener
  goes inactive. cmark 0.31.2 keeps one flag instead, sets it when a
  link forms, and clears it at the next `[`, so a bracket between the
  inner link and the outer closer gave the outer opener its life back.
  zMark had copied the flag. The parser now keeps how many of the oldest
  open brackets are dead: the number open when the last link formed.
  commonmark.js marks each opener and has it right.
- A fenced code block's language was its info string up to the first
  space or tab. A line ending or a form feed that a character reference
  stands for, or a form feed as written, stayed in the word:
  `` ```a&#10;b `` gave a class attribute of `language-a`, a line
  ending, and `b`. HTML splits a class attribute at such a character,
  so the text after it was a second class name of the author's choosing. cmark ends the word at
  any of the six characters it trims the info string by (space, tab,
  line feed, vertical tab, form feed, carriage return), and
  commonmark.js at any whitespace. zMark now ends it where cmark does,
  for the class and for the language a highlighter is given. The mdast
  export splits the string as remark does and is unchanged.

The core differential accepts a link inside a link in cmark's output
when the texts agree with the tags taken out. A new suite,
`crates/zmark-core/tests/bracket_pairs.rs`, writes the
specification's "look for link or image" procedure a second time and
compares the links on every text of up to eight pieces of brackets,
`!`, a destination, and a letter: 488,280 texts. A regression fixture
pins each fix.
