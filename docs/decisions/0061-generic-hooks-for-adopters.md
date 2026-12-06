# 0061 — Generic hooks for an adopter's own syntax and markup

## Context

zMark is a general Markdown engine. An application that adopts it
keeps its own syntax and markup through extensions, not through
features built into the engine for that application. The first
adopter's list was a good test of that rule. It wanted tags written
`#name`, variables written `{{name}}`, links to `.md` files rewritten
to page addresses, a paragraph that is a single path rendered as an
embed, its own footnote markup, a sanitizer allowlist of its own, a
front matter style, ids prefixed the way micromark prefixes them, and
editor change spans in the units its JavaScript strings use.

Two of those belong in any Markdown engine. An id prefix is how
GitHub, micromark (`clobberPrefix`) and markdown-it-anchor keep
generated ids from clobbering a page's own; a JavaScript editor needs
offsets it can index a string with. The rest belong to the
application. Measured against the extension system, the rest showed
gaps:

- A render hook could render only the extension's own kinds, or a
  core node the extension had claimed while parsing. Nothing could
  render an unclaimed core node (a link, a paragraph, raw HTML) or
  another extension's node (a footnote reference).
- A trigger hook could tag a delimiter run but not claim a whole span
  such as `{{name}}` as one node; the bracket hook had that power,
  triggers did not.
- Nothing ran at the start or end of a render, so a hook could not
  number what it rendered or add markup after the document (a house
  footnote style).
- Host extensions (tier 3) could not claim a front matter delimiter,
  which the trait already allowed native extensions.

## Decision

**Id prefixes.** `heading_identifiers` and `footnotes` take an
`id_prefix` string option, empty by default. A heading's id is the
prefix plus its deduplicated slug; footnote ids and their links take
the prefix in front of `fn-` and `fnref-`. Output without the option
is unchanged.

**Render any node kind.** `Extension::render_kinds` lists core kind
names (`link`, `paragraph`, `inline_html`, ...) or other extensions'
kinds, and `Extension::render_kind` renders one such node or declines.
The hook sees the node's own data as attributes first (a link's
`destination` and `title`, a heading's `level`, a code block's `info`
and `literal`, raw HTML's `literal`), then the attributes a claim or
its extension set, and pulls its children through the override
children, which now also report each child's kind. Listing extensions
are offered the node in registration order; the first that renders
wins, and a decline leaves the node to its usual rendering. Raw HTML
kinds reach the hooks only under the `allow` raw HTML policy, so the
policy always wins; a hook's output is the host's own markup and
passes no URL check. `document` cannot be listed.

**Each node renders once, children first.** A node that a hook may
render has its children rendered through the renderer's work stack
before the node is offered, and kept. The hook pulls kept renderings,
and the parent's usual rendering after a decline, or a second hook for
the same kind, reuses them. Hooks that number or collect what they
render therefore see each node once, in document order, except that a
hooked node's descendants come before it. Inline nodes are offered
when their turn comes, not when their parent expands. Items and
headings that an extension claims render through its override the same
way.

*Amended in M20.* The first version pulled children lazily: a child
rendered when the hook asked for it, through a nested render, so each
hooked level of nesting took a level of the call stack. 50,000 nested
quotes with a block quote hook overflowed it, as did GFM task list
items nested 3,000 deep, whose claimed items render through the
override. Rendering children first keeps every walk on an explicit
stack (decision 0063). It changes two things a hook can observe: a
descendant is offered before its hooked ancestor, and a child renders
even when its parent's hook never pulls it.

**Claim a whole span.** `InlineTriggerCtx::emit_node(take, kind,
attrs)` turns `take` bytes from the cursor (at least the trigger byte,
at most the rest of the line) into one childless node of a declared
kind.

**Bracket every render.** `Extension::begin_render` runs before any
node renders and `Extension::document_suffix` appends HTML after the
last block, the way footnote definitions follow the document.

**Host extensions get all of it.** The C vtable appends
`front_matter_delimiter`, `render_kinds`/`render_kinds_len`,
`render_kind`, `begin_render` and `document_suffix`, and a trigger hook
may return `ZMARK_INLINE_NODE` to claim `end` bytes. Python,
JavaScript and Swift expose the same as constructor arguments and
hooks. Each binding counts offsets in its own string units: JavaScript
in UTF-16 code units, Python in characters, Swift and C in UTF-8
bytes. Render kinds follow the kind-name rules (at most 64, no
duplicates, not `document`), and a front matter delimiter the built-in
extension's rules (1-16 printable ASCII bytes).

**UTF-16 change spans.** JavaScript's `UpdatedDocument` gains
`changedSpansUtf16()`, the change spans as UTF-16 offsets into the new
source. Byte spans stay the default in every binding.

This amends decision 0035, whose tier-3 vocabulary it extends.

## Consequences

- An adopter writes its syntax, markup and sanitizing as an extension
  against public hooks, and the engine carries nothing specific to
  it. `crates/zmark-ext/tests/adopter_hooks.rs` and each binding's
  contract tests pin one neutral example of every such need.
- Breaking for C hosts before 1.0: the vtable grows at the end, so C
  hosts must recompile; hosts that zero the vtable before filling it
  (the documented pattern) need no other change. The inline trigger
  hook's Rust closure now returns a `TriggerDecision`, and the
  JavaScript and Python trigger and bracket offsets change from bytes
  to their own string units.
- Without a listing extension the renderer takes its old path: no
  kind lookup, no kept renderings. With one, every inline node is
  offered in document order, which costs a lookup per node.
- Not expressible, by design: syntax that depends on its position in
  the document, such as front matter allowed after a leading title
  line. Block hooks see one line and its container, which keeps
  incremental updates block-local; a host can split such a prefix off
  before parsing.
