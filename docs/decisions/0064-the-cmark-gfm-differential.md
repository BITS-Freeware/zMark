# 0064 — The cmark-gfm differential, and where zMark departs from cmark-gfm

## Context

M20 asks for a differential test against cmark-gfm, the reference
implementation of the GFM extensions, on generated and fuzzed input
with the extensions on, as M3 did against cmark for the core, with
every difference labeled as decision 0052 labels the micromark ones.

cmark-gfm forks cmark at CommonMark 0.29, and zMark follows 0.31.2
and cmark 0.31.2 byte for byte (decisions 0003 and 0016). Many
differences are therefore the core's, not the extensions'. A
generated document can also differ for several reasons at once, so a
case cannot be explained by its first difference alone.

The built-in extensions port cmark-gfm's code (the autolink matchers,
the table scanner, the tag filter) and follow its choices, including
ones the GFM specification does not spell out. Two of cmark-gfm's
behaviors break the rules the extensions exist to apply.

## Decision

- **The corpus.** `tools/cmark-gfm/gen_cases.py` writes
  `tests/cmark-gfm/cases.jsonl`: cmark-gfm 0.29.0.gfm.13's HTML (the
  `cmarkgfm` Python package, pinned) for 2,000 documents from a
  fixed-seed generator over a GFM vocabulary and for the seed corpora
  of three fuzz targets, with the GFM extensions on, footnotes on for
  a quarter of the generated documents, and raw HTML allowed. The
  corpus is checked in, so the test needs neither Python nor
  cmark-gfm.
- **The test.** `crates/zmark-ext/tests/cmark_gfm.rs` holds both
  directions, as the micromark test does. A case lists every group it
  differs for. The labels are decision 0052's (`interpretation`,
  `extension`, `reference-quirk`, `zmark-bug`), plus `spec-version`
  for a rule that changed between CommonMark 0.29 and 0.31, and
  `cmark-gfm-bug` for output that breaks the specification cmark-gfm
  implements and differs from cmark 0.31.2, and `reference-bug` for
  output that breaks the specification in cmark-gfm and cmark 0.31.2
  alike where commonmark.js follows it (decision 0066).
- **Causes are found one at a time.** `tools/cmark-gfm/triage.py`
  shrinks a case to a minimal input that still differs, names the
  cause, removes it from the case (by rewriting the input or by
  normalizing both outputs), and repeats. A cause is listed only after
  it has been checked against the specifications, cmark 0.31.2 and
  commonmark.js 0.31.2.
- **zMark checks every `<` in inline raw HTML for the tag filter.**
  cmark-gfm checks only the node's start. A browser ends a comment at
  `--!>` and a processing instruction or a CDATA section (a bogus
  comment in HTML) at the first `>`, so a `<script>` that CommonMark
  keeps inside one inline node can be a real tag: cmark-gfm passes
  `<!-- x --!> <script>alert(1)</script> -->` through and the browser
  runs it. Checking every `<` filters it, and elsewhere in a node it
  changes nothing a browser shows. Security ranks above matching the
  reference byte for byte.
- **The email scan starts each candidate fresh.** At a second `@`,
  cmark-gfm restarts the scan but keeps the abandoned candidate's
  period count and scheme flags, which links a domain with no period
  and writes an `href` without its `mailto:`, a relative link. zMark
  already reset that state; the code now says why.
- Other cmark-gfm behaviors stay followed where the GFM specification
  is silent or cmark-gfm chose deliberately, such as linking
  `http://a`, whose host has no period.

## Consequences

- The first run found four zMark bugs, each fixed with a regression
  test: the autolink triggers `w` and `:` changed emphasis flanking, a
  domain scan stopped at the end of a line where the reference's runs
  on, `http://a` was not linked, and a leading byte order mark was
  kept.
- 187 cases differ, in 14 groups, none labeled `zmark-bug`:

  | Label | Cases | Groups |
  | --- | --- | --- |
  | spec-version | 108 | Unicode symbols as punctuation (104), type 4 HTML blocks and declarations (5) |
  | reference-quirk | 67 | Vertical tab and form feed trimmed, as cmark 0.31.2 does |
  | cmark-gfm-bug | 49 | Email scan restart (17), the tag filter's inline check (10), strong inside strong (7), unbalanced parentheses in a destination (6), a definition title with text after it (4, decision 0065), the emphasis opener search (3), footnote syntax with footnotes off (2), eight-digit character references (1) |
  | interpretation | 2 | An empty link title |
  | extension | 1 | An empty footnote definition, as comrak writes it |
  | reference-bug | 1 | A lazy continuation line's leading whitespace (decision 0066) |

  A case counts once under each label it has; 33 cases have more than
  one cause. The triage tool names every one of them, so a case's list
  is the set of causes that, removed one at a time, leaves the two
  renderers agreeing.
- Regenerating the corpus (a new vocabulary or a new cmarkgfm) means
  running the triage tool on whatever then differs and checking each
  new cause by hand in the same change.
- The core's vertical tab trimming follows cmark 0.31.2 where the
  0.31.2 specification's text trims only spaces and tabs. Decision
  0016 keeps it; the difference is labeled `reference-quirk`.

## Amendments

- **Per-witness adjudication for UTF-8 autolink domains and strikethrough
  opener bottoms (`cmark-gfm 0.29.0.gfm.13`, pinned via
  `cmarkgfm==2025.10.22`).** Rather than applying a blanket label, each
  new regression witness was rendered with pinned `cmark-gfm
  0.29.0.gfm.13` (`CMARK_OPT_UNSAFE`, all five GFM extensions) and
  adjudicated individually against GFM 0.29 §6.9 (autolinks) and
  CommonMark 0.31.2 / GFM §6.5 (emphasis and strikethrough):

  | Witness | Pinned `cmark-gfm 0.29.0.gfm.13` | zMark | Disposition |
  | --- | --- | --- | --- |
  | `www.é_a.com` | `<p><a href="http://www.%C3%A9_a.com">www.é_a.com</a></p>` | `<p>www.é_a.com</p>` | `cmark-gfm-bug`: GFM §6.9 forbids `_` in the last two domain segments; `cmark-gfm`'s bytewise `check_domain` lands on a UTF-8 continuation byte after `é`. |
  | `www.a_b.é.com` | `<p>www.a_b.é.com</p>` | `<p><a href="http://www.a_b.%C3%A9.com">www.a_b.é.com</a></p>` | `cmark-gfm-bug`: GFM §6.9 permits `_` before the last two segments; `cmark-gfm`'s bytewise scan falsely rejects the domain on `é`'s continuation byte. |
  | `https://é_a.com` | `<p><a href="https://%C3%A9_a.com">https://é_a.com</a></p>` | `<p>https://é_a.com</p>` | `cmark-gfm-bug`: GFM §6.9 forbids `_` in the last two segments; `cmark-gfm` initializes `i = 1` inside the multi-byte scalar `é`. |
  | `http://a_b.é.com/p` | `<p>http://a_b.é.com/p</p>` | `<p><a href="http://a_b.%C3%A9.com/p">http://a_b.é.com/p</a></p>` | `cmark-gfm-bug`: GFM §6.9 permits `_` in the third-from-last segment; `cmark-gfm` fails on `é`'s continuation byte. |
  | `https://é.example.com` | `<p><a href="https://%C3%A9.example.com">https://é.example.com</a></p>` | `<p><a href="https://%C3%A9.example.com">https://é.example.com</a></p>` | **Agreement** (both link identically). |
  | `~a *b a~~c~~ d~~ e*` | `<p>~a <em>b a<del>c</del> d~~ e</em></p>` | `<p>~a *b a<del>c</del> d~~ e*</p>` | `cmark-gfm-bug`: `cmark-gfm`'s 3-row opener-bottom table omits `closer_can_open` (the same `emphasis-search` defect already listed in `differences.json`), so failing `a~~` hides `~a` from non-opening `d~~`; separating by `closer_can_open` lets `d~~` reach `~a` and clear `*b` on mismatched tilde length. |

  Both `zmark-ext`'s `autolink` and `zmark-core`'s `native_gfm` advance
  `check_domain` by decoded UTF-8 scalar width from the first host
  scalar, and `zmark-core`'s delimiter stack separates opener bottoms by
  `closer_can_open`, delimiter kind by value, and custom quotes. Future
  witnesses remain triaged individually against the specifications.
