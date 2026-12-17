# 0065 — cmark 0.31.2 bugs that cmark has fixed since

## Context

zMark's plain CommonMark output is held byte for byte to cmark 0.31.2,
the reference implementation (decisions 0003 and 0016), by the core
differential on macOS CI, where Homebrew installs the 0.31.2 release.

M20 built cmark locally from the sources the `paka.cmark` 3.0.0 package
bundles. They report version 0.31.2 but carry a later fix from cmark's
development line. Running the core differential against that build
found one difference: a link reference definition whose title has more
text after it on its line.

```
[a]: /url
"t" ok

[a]
```

The title fails the definition's end-of-line rule, so the definition is
`[a]: /url` and the second line is paragraph text. cmark 0.31.2 as
released (and cmark-gfm, and zMark until now) rewound the scan but kept
the title it had read, so `[a]` rendered with `title="t"`. The fix in
cmark's sources says so: "the previously scanned title turned out to be
invalid ... so the reference has no title after all". commonmark.js
0.31.2 and micromark render no title either, and the specification
defines the definition without it. No specification example shows it,
because the one with this shape (`[foo]: /url` then `"title" ok`) never
uses the label.

## Decision

- zMark follows the specification and cmark's fix: such a title is not
  part of the definition. `SpannedDef::titled` stays, and is `false`
  for such a definition, which now has no title.
- Where cmark 0.31.2 as released has a bug that cmark has since fixed,
  and the specification and commonmark.js agree with the fix, zMark
  follows the fix. Decision 0016's byte-for-byte rule holds everywhere
  else. (Decision 0066 widens this to bugs cmark has not fixed.)
- The core differential explains each such difference case by case
  instead of listing inputs: for this one, the outputs must differ in
  `title` attributes only, and zMark must have dropped a definition's
  title. It passes against both the release and a build with the fix.
- The differential's URL policy difference is explained the same way:
  where `cmark --unsafe` writes a dangerous URL that zMark's renderer
  empties (decision 0010), the safe forms (`omit` against cmark's safe
  mode) are compared instead. The M20 fuzz seeds were the first to hold
  such links.

## Consequences

- Five differential inputs (one generated, four fuzz seeds) held such a
  title and agreed with cmark 0.31.2 as released before the fix, so
  they now differ from it by this title alone. (The release could not
  be run locally; macOS CI runs it.) The cmark-gfm differential lists
  the same difference as a cmark-gfm bug.
- A regression fixture (`definition-title-with-trailing-text`) pins the
  behavior, and the JSON tree and mdast exports show no title for such
  a definition, as before.
- Once a cmark release carries the fix, the title explanation is no
  longer needed. It only accepts a difference and never requires one,
  so nothing fails until it is removed; remove it when the pinned
  reference moves.

## Amendment, 2026-12-16: a line ending after a backslash in an angle destination

A second case of the same kind, found by running cmark's regression
file against zMark. In an inline link's angle-bracket destination,
cmark 0.31.2 steps over whatever byte follows a backslash, a line
ending included, so

```
[a](<b\
c>)
```

is a link there. A backslash escapes ASCII punctuation only, and a
destination in angle brackets holds no line ending, so the group is
not a link: the specification, commonmark.js, micromark, and cmark
after 0.31.2 agree, and zMark's own definition scanner already
refused the same bytes in a definition. The inline scanner now steps
over a backslash's next byte only when it is ASCII punctuation.

A regression fixture (`angle-destination-backslash-line-ending`) pins
the behavior. The core differential explains the difference from the
release case by case, as it does the title: the release's output must
hold the link with the line ending percent-encoded in its
destination, and it accepts the difference without requiring it, so
it passes against a cmark build with the fix as well.

