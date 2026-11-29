# 0055 — Extension nodes in the mdast export, compared with remark

## Context

The mdast export (decision 0037) produces the tree
`mdast-util-from-markdown` builds, byte for byte, on every CommonMark
spec example and probe. It knew only the core node kinds, so a
document with extensions lost them on export, and decision 0052 left
remark's GFM trees uncompared until the export carried extension
nodes.

remark has tree utilities for most of zMark's built-ins:
`mdast-util-gfm-table`, `-strikethrough`, `-autolink-literal`,
`-task-list-item` and `-footnote`, `mdast-util-frontmatter` and
`mdast-util-math`. The highlight mark, wiki links, description lists
and heading identifiers have none, and neither do a host's own
extensions.

## Decision

The export maps each extension node to remark's node where remark has
one, and otherwise emits a node whose `data` gives `hName` (and
`hProperties`), so tools that turn mdast into HTML, such as
`mdast-util-to-hast`, render the HTML zMark renders.

| Built-in | Exported as |
| --- | --- |
| tables | `table` (with `align`), `tableRow`, `tableCell` |
| strikethrough | `delete` |
| autolinks | `link`, as the core's |
| task lists | `listItem` with `checked` |
| footnotes | `footnoteDefinition` and `footnoteReference`, the identifier normalized as remark normalizes it |
| front matter | `yaml` |
| math | `inlineMath`, with `data` naming `code` and the classes `language-math` and `math-inline` or `math-display` |
| highlight | `mark`, `hName` `mark` |
| wiki links | `wikiLink` with its `target`, `hName` `a`, the `wikilink` class and the `href` zMark renders (empty for a dangerous target) |
| description lists | `descriptionList`, `descriptionTerm`, `descriptionDetails`, `hName` `dl`, `dt` and `dd` |
| heading identifiers | `heading` with `data.hProperties.id` |

A host extension's node becomes `{type, attributes, children,
position}`, its kind as the type and its attributes as a JSON object.

The fixture generator also runs the examples of the tables,
strikethrough, autolink, task list, footnotes, front matter and math
spec files through remark with the matching micromark and mdast
extensions, pinned in `tools/package.json`: 392 fixtures beside the
667 CommonMark ones. Differences are listed in
`tests/differences.json` in decision 0052's format, with
`remark-bug` in place of `micromark-bug`. The test fails on an
unlisted difference, on a listed case that no longer differs, and on
any group labeled `zmark-bug`.

Matching remark's positions found three bugs, fixed here:

- The tables extension unescaped its cells byte by byte and turned
  every non-ASCII character in a cell into mojibake (`é` rendered as
  `Ã©`).
- An inline node after a `\|` escape in a table cell had a span one
  byte early per escape (decision 0050 recorded this). The new
  `BlockStartCtx::set_text_offsets` maps a block's rewritten text
  back to its source bytes, and the tables extension uses it.
- The autolink extension gave every piece of a split text run the
  whole run's span.

## Consequences

- 343 of the 392 extension fixtures match remark byte for byte, and
  every CommonMark fixture still does. The other 49 fall in 16 groups:
  32 cases labeled `extension`, 10 `reference-quirk` and 7
  `interpretation`. None is labeled `remark-bug` or `zmark-bug`.
  Strikethrough matches completely.
- Most differences come from zMark following cmark-gfm and comrak
  where remark follows micromark: the autolink schemes, front matter
  rules, math span rules and the task box quirks that decision 0052
  already lists for HTML.
- A host's node exports in a generic shape no mdast tool knows, so a
  host that hands the tree to remark maps its own kinds.
- Bumping a remark package means regenerating the fixtures and
  reviewing the difference list in the same change.
