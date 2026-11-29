# 0052 — The micromark differential and its documented differences

## Context

The 0.3.0 roadmap asks for a side-by-side differential against
micromark (parse events) and remark (mdast tree) on a checked-in
corpus, with every difference documented and labeled as a
spec-conformant interpretation, an extension difference, or a bug on
either side.

The remark side already exists for CommonMark: the mdast export
fixtures (decision 0037) compare zMark's tree with
`mdast-util-from-markdown`, remark's tree builder, on every spec
example and probe, and they agree byte for byte. The export does not
yet carry extension nodes, so remark's GFM trees have nothing to
compare against.

zMark has no event stream, so micromark's events cannot be compared
one to one. micromark's HTML compiler is a direct function of those
events, and its HTML is comparable with zMark's.

## Decision

A dev-only generator (`crates/zmark-ext/tools/micromark/`, with
micromark 4.0.3 and its GFM and front matter extensions pinned)
writes micromark's HTML for 1,755 cases: the 652 spec examples plain
and again with the GFM bundle, the 15 mdast probes, and the 436
examples of the tables, strikethrough, autolink, task list, tag
filter, footnotes and front matter spec files, each with the
matching micromark extension. Raw HTML and every link protocol are
allowed on both sides. The corpus is checked in.

A test in `zmark-ext` renders every case with zMark and requires a
byte-for-byte match, except for the cases listed in
`tests/micromark/differences.json`. Each listed case names a group,
and each group has a label and a reason. The test fails on an
unlisted difference, on a listed case that no longer differs, and on
any group labeled `zmark-bug`.

The labels:

- `interpretation`: both outputs are valid readings of the
  specification.
- `extension`: the extension's semantics differ between
  implementations, and zMark follows its reference (cmark-gfm or
  comrak).
- `reference-quirk`: zMark reproduces a quirk of its reference on
  purpose, and micromark does not have it.
- `micromark-bug`: micromark differs from the specification and from
  the reference implementations.
- `zmark-bug`: zMark is wrong.

The first run found 188 differences in 24 groups, and none is a
zMark bug. Where the reference was in question, cmark 0.30.2 and
cmark-gfm (through the `cmarkgfm` Python package) gave zMark's
output.

| Label | Cases | Groups |
| --- | --- | --- |
| interpretation | 145 | Footnote markup (62), task list markup (74), task box spacing (3), line endings written as LF, a final line ending, a line ending in image alt text, an empty footnote definition, footnote id case |
| extension | 26 | Autolink schemes beyond the GFM text (13), front matter rules (4), duplicate footnote definitions (2), an empty task box (2), an email literal after an escape, a definition after a task box, and three footnote label rules |
| reference-quirk | 12 | cmark-gfm's checked state from a substring search (4), task lists inside block quotes (2), the task box on the item's first line only (2), vertical tab and form feed as whitespace after a task box (2) and after an HTML block's tag name (2) |
| micromark-bug | 5 | The tag filter missing a tag name that ends its line (3), and an HTML block that ends a list item losing its line ending (2) |

Plain CommonMark has three differences, all `interpretation`: the
line ending style, the final line ending, and alt text line endings.

## Consequences

- The difference list is exact and stays exact: a behavior change on
  either side shows up as a failing test, not as silent drift.
- The `reference-quirk` group is where zMark's fidelity to cmark-gfm
  costs users the most. The checked-state search and task lists in
  block quotes are the two worth revisiting if fidelity to cmark-gfm
  is ever relaxed.
- Comparing remark's GFM trees waits for the mdast export to carry
  extension nodes. When it does, the mdast fixtures gain the same
  extension cases, with differences recorded the same way.
- Bumping micromark means regenerating the corpus and reviewing the
  difference list in the same change.

Amended by decision 0055: the mdast export carries extension nodes,
and the mdast fixtures compare remark's trees for the GFM, footnotes,
front matter and math spec files, with the differences listed the
same way.
