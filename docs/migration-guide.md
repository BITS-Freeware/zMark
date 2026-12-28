# Migrating to zMark

zMark is a CommonMark 0.31.2 engine with loadable extensions. Plain
CommonMark renders byte-for-byte like cmark 0.31.2; the built-in
extensions follow the reference implementations their decisions pinned
(cmark-gfm for the GFM constructs, comrak for footnotes, description
lists and front matter, GitHub's slugger for heading identifiers). This
guide maps the option and extension names of the engines projects
commonly migrate from onto zMark's surface, and lists the output
differences to expect. Engine APIs evolve; check each engine's current
documentation when a mapping matters to you.

## The surface you are migrating to

- **Rust**: `zmark_core::parse_document`/`parse_with` and
  `zmark_core::basic_html::render`/`render_with`; the tree is
  `zmark_core::parser::Document` (arena, spans, borrowed text).
- **Tree exports**: `zmark-mdast` (mdast/unist shape, the compatibility
  form) and `zmark-json` (the versioned `zmark/tree@1` format, with a
  published JSON Schema at `docs/schema/zmark-tree-v1.json`).
- **JavaScript**: the npm package `@bits-freeware/zmark`, built from
  `zmark-wasm` (`Document`, `Options`, `renderHtml`).
- **Python**: the PyPI package `zmark`, built from `zmark-python`
  (`render_html`, `Document`, `Options`).
- **Swift**: the `ZMark` package (`bindings/swift`).
- **C and everything else**: the C ABI in `zmark-ffi`
  (`zmark_parse`, `zmark_render_html`, options handles), which every
  binding above shares.
- **CLI**: `zmark render --format html|json|mdast`, `zmark ast`,
  `zmark check`, `zmark ext check`, `zmark ext manifest`. There is no
  `format` subcommand yet: the CommonMark writer behind it does not
  write extension syntax back out.

Built-in extensions, enabled by name everywhere (`enable_builtin` in
the C ABI, Python and Swift, `enableBuiltin` in JavaScript, `--builtin`
on the CLI, `zmark_ext::by_name` or
`Options::extension` in Rust): `strikethrough`, `autolink`, `tables`,
`tasklist`, `tagfilter`, `footnotes`, `front_matter`,
`heading_identifiers`, `description_lists`, `math`, `wiki_links`,
`highlight`, `smart_typography`, and the bundles `gfm` and `all`.

## From markdown-it

| markdown-it | zMark |
| --- | --- |
| `html: true` | Raw HTML renders by default, as in cmark; nothing to enable. GFM's disallowed-raw-HTML filter is the `tagfilter` extension. |
| `html: false` (markdown-it's default) | The raw HTML policy: `escape` renders raw HTML as text, which is what markdown-it does, and `omit` drops it. `Options.safe()` omits it and also limits nesting (decision 0054). |
| `linkify: true` | The `autolink` extension (cmark-gfm's www/email/scheme rules, not markdown-it's linkify-it defaults). |
| `typographer: true` | The `smart_typography` extension: curly quotes, en and em dashes, and ellipses with cmark's `--smart` rules. markdown-it's `(c)`, `(tm)` and `+-` replacements have no equivalent. |
| `breaks: true` | No equivalent. zMark is CommonMark: a single newline is a soft break. Render soft breaks yourself from the tree if you need the behavior. |
| `highlight` | Highlighting is built in but off by default: `enable_highlighting` (`enableHighlighting` in JavaScript, `--highlight` on the CLI) highlights fenced code blocks with CSS classes and no inline colors (decision 0043). The wasm build leaves the engine out for size and takes a JavaScript highlighting hook instead (decision 0044). |
| `xhtmlOut` | No equivalent; output is cmark-shaped. |
| plugins: `markdown-it-footnote`, `markdown-it-task-lists`, `markdown-it-deflist`, `markdown-it-anchor`, `markdown-it-table-of-contents` | The built-ins `footnotes`, `tasklist`, `description_lists`, `heading_identifiers` cover the common core; their output follows the GFM/comrak reference shapes, not the plugins'. |

Output differences: markdown-it is not CommonMark-conformant in a few
places it inherited from its CommonMark-preview-era roots; expect
differences around lists, emphasis flanking and entities. zMark's
output ends with a newline after the last block. mdast users: the
`zmark-mdast` export matches `mdast-util-from-markdown`'s shape.

## From marked

| marked | zMark |
| --- | --- |
| `gfm: true` (default) | The GFM set: `tables`, `strikethrough`, `tasklist`, `autolink`, and `tagfilter` if you want the disallowed-raw-HTML filter marked's sanitizer-adjacent behavior approximated. |
| `breaks: true` | No equivalent (see markdown-it above). |
| `pedantic: true` | No equivalent; zMark is CommonMark-only by design. |
| `headerIds: true` + `headerPrefix` | The `heading_identifiers` extension, following GitHub's DOM-text slug semantics (see the pinned divergences below). |
| `mangle: true` | No equivalent; email obfuscation is out of scope. |
| `sanitize: true` | Removed from marked long ago and not here either: sanitization is the caller's job (see `docs/security-model.md`). |

Output differences: marked historically deviated from CommonMark in
emphasis, lists and links; the byte-for-byte cmark guarantee covers all
of it. Heading identifiers differ from `marked-gfm-heading-id` in four
pinned cases (named entities, comment tails, processing instructions,
untrimmed strips) — the frozen oracle battery
(`tests/fixtures/heading_oracle.json`) pins both sides.

## From micromark / remark

| micromark/remark | zMark |
| --- | --- |
| `micromark-extension-gfm` | The GFM set: `tables`, `strikethrough`, `tasklist`, `autolink`, `tagfilter`. |
| `micromark-extension-frontmatter` | The `front_matter` extension (comrak's split rules; YAML is not parsed, only captured raw in the `source` attribute). |
| `remark-math` / `micromark-extension-math` | The `math` extension parses `$…$`, `$$…$$`, and display math on its own lines between two `$$` fences, and renders comrak's `<span data-math-style="inline">` and `"display"` spans for a client-side renderer, not KaTeX output. A fence is a line of dollars alone: `$$ a` starts a span, not a block with `a` as its `meta` (decision 0107). A single dollar follows GitHub's rules, so `$5` and `$ x $` stay text. A code block marked `math` stays a code block with the class `language-math`, which `rehype-katex` and `rehype-mathjax` render as display math too. |
| `mdast-util-from-markdown` output | `zmark-mdast` matches the shape (decision 0037), including UTF-16 positions. Extension nodes export as remark's GFM, footnote, front matter and math nodes, and the others as nodes whose `data` names the HTML zMark renders (decision 0055). |
| remark's `dangerouslyAllowHTML` | Raw HTML renders by default, as in cmark. The `escape` and `omit` raw HTML policies, or `Options.safe()`, turn it off (decision 0054). The tree carries `html` nodes either way. |

Output differences: the remark ecosystem's `mdast` is the compatibility
target — expect the same tree, with zMark's own tree (and its
extension nodes) available through `zmark-json` when you need spans
and extension structure the mdast shape does not carry.

HTML differences from micromark are listed case by case in
`crates/zmark-ext/tests/micromark/differences.json` and summarized in
decision 0052. The ones you are most likely to meet: footnote and task
list markup follow comrak and cmark-gfm, cmark-gfm's extra autolink
schemes (`ftp:`, `mailto:`, `xmpp:`) link, and a task list's checked
state follows cmark-gfm's whole-line search, so `- [ ] [x] foo` renders
checked.

## From python-markdown

python-markdown predates CommonMark and is not conformant; migrating
means behavioral review, not just option mapping.

| python-markdown | zMark |
| --- | --- |
| `extensions=['extra']` (tables, fenced_code, footnotes, attr_list, def_list, ...) | `tables` and `description_lists` map directly; `footnotes` exists but its numbering and output shape follow comrak, not python-markdown's; `attr_list` has no equivalent; fenced code is core. |
| `extensions=['toc']` | The `heading_identifiers` extension — different slugger (GitHub's, not slugify), different id placement. |
| `extensions=['nl2br']` | No equivalent (soft breaks stay soft). |
| `extensions=['smarty']` | The `smart_typography` extension, with cmark's `--smart` rules rather than smarty's (no `<<`/`>>` angle quotes). |
| `extensions=['meta']`/`pymdownx.frontmatter` | The `front_matter` extension captures the raw block; parsing YAML is your step. |

Output differences: list handling, inline HTML, entities and emphasis
all differ from python-markdown; the spec suite (652/652 examples) is
the contract zMark gives you instead.

## From league/commonmark

| league/commonmark (PHP) | zMark |
| --- | --- |
| `GithubFlavoredMarkdownExtension` | The GFM set: `tables`, `strikethrough`, `tasklist`, `autolink`, `tagfilter`. |
| `AutolinkExtension`, `StrikethroughExtension`, `TableExtension`, `TaskListListItemExtension` | The same four as part of the GFM set above. |
| `FootnoteExtension` (community) | The `footnotes` built-in, comrak-shaped. |
| `AttributesExtension` (`{#id}`) | No equivalent. |
| `DefaultAttributesExtension`, `HeadingPermalinkExtension` | `heading_identifiers` covers the permalink case (GitHub slug semantics). |
| `SmartPunctExtension` | The `smart_typography` extension (cmark's `--smart` rules). |
| custom renderers / event listeners | The extension API (`docs/extensions/api.md`) covers render overrides per node kind and host hooks in C, Swift, Python and wasm. |

## From cmark / cmark-gfm

The closest relative: plain CommonMark output is byte-identical
(spec 652/652, plus the reference's own test suite ported as
regressions).

| cmark option / extension | zMark |
| --- | --- |
| `CMARK_OPT_DEFAULT` | `parse_document` + `render` — byte-identical output. |
| `CMARK_OPT_SOURCEPOS` | Positions are always in the tree (spans) and in both JSON exports; the HTML renderer never emits `data-sourcepos`. |
| `CMARK_OPT_HARDBREAKS`, `CMARK_OPT_NOBREAKS` | No equivalent; break semantics are CommonMark's. |
| `CMARK_OPT_SAFE` | The `omit` raw HTML policy, which renders `<!-- raw HTML omitted -->` exactly where cmark's safe mode does, or `Options::safe()`, which also limits nesting (decision 0054). Dangerous link destinations are dropped under every option (`docs/security-model.md`). |
| `CMARK_OPT_GITHUB_TAGFILTER` | The `tagfilter` extension. |
| `CMARK_OPT_SMART` | The `smart_typography` extension, with the same output. |
| `--extension strikethrough/table/autolink/tasklist` | The same four built-ins by name. |
| cmark-gfm's `--extension footnote` | The `footnotes` built-in (comrak 0.51.0 is the oracle; cmark-gfm's fork semantics match where they exist). |
| `CMARK_OPT_VALIDATE_UTF8`, `CMARK_OPT_LIBHTML_HTML` | No equivalent; input is Rust `&str` (always UTF-8), and the full HTML document shell is not part of the engine. |

## Known output differences, in one list

1. **Trailing newline**: the HTML output ends with a newline after the
   last block, as cmark, cmark-gfm and comrak do.
2. **Tasklist required space**: the box's required space follows the
   reference scanner's whitespace class, which — unlike cmark 0.31.2's
   — does not include VT and FF (decision 0016, documented in
   `spec/tasklist.md`).
3. **Heading identifiers** follow GitHub's DOM-text semantics
   (decision 0021); the four marked-gfm-heading-id divergences are
   pinned in the battery.
4. **Footnotes and description lists** follow comrak 0.51.0
   (decisions 0018 and 0022).
5. **Front matter** follows comrak's split rules while keeping spans
   true to the source (decision 0020); the block renders as nothing.
6. **No `breaks`/`nl2br`, no HTML sanitizer, no email mangling.**
   Each is either outside a Markdown engine's correctness contract or
   the caller's security decision (`docs/security-model.md`). Raw HTML
   can be escaped or omitted, and highlighting is an opt-in.
7. **Extensions are namespaced opt-ins**: plain `parse_document`/
   `render` never load them, so a document that rendered one way
   without an extension renders the same way with it, except where the
   extension claims constructs (GFM tables, footnotes, and so on).
