# The extension API

This guide describes how to extend zMark from Rust. Loaded
extensions in the standard format (see `docs/extensions/format.md`,
milestone M6) compile down to exactly these hooks; the built-in
extensions in the `zmark-ext` crate use only this public API, so what
works here works everywhere.

Parse and render with extensions through `Options`:

```rust
use zmark_core::{parse_with, render, Options};

let mut options = Options::new();
options.extension(zmark_ext::gfm());
let doc = parse_with(src, &options);
let html = render_with(&doc, &options);
```

With no extensions registered, parsing and rendering are exactly the
plain CommonMark behavior; nothing in this guide can change that.

## What an extension is

An extension is any value implementing `zmark_core::extension::Extension`.
All hooks have default implementations, so an extension enables only
what it needs:

| hook             | runs                                                     | used by                     |
| ---------------- | -------------------------------------------------------- | --------------------------- |
| `declare`        | at registration: names the node kinds and options it adds | every extension             |
| `try_start`      | per line that begins with one of its `block_start_bytes`, after the built-in block scanners fail | tables, front matter, definition lists |
| `try_continue`   | per line, for its open block frame                        | front matter, definition lists |
| `close`          | when its open frame closes                                | most block extensions        |
| `inline_trigger` | per inline subject, at registered trigger bytes that its `inline_trigger_follow` bytes come after | strikethrough, autolink |
| `post_process`   | once, after the tree is complete, with parent context     | heading IDs, task lists, the raw-HTML filter, footnotes |
| `render`         | when the renderer meets one of its node kinds             | every extension with output |

## Node kinds are data

An extension node is `Node::Extension(Box<ExtNode>)`: the kind name, an
ordered list of `(name, value)` attributes, and children. Kind and
attribute names are `Name`s, a static or shared string that copies
without allocating; hooks that take one accept any `&str` or
`String` (decision 0068). Kinds are
declared up front (name, container-or-leaf, attribute schema), which
is what lets the JSON export, `mdast` export and the declarative tier
(M6) treat extension nodes uniformly. Unknown kinds are not a parse
error — they render nothing and are reported by `check` — because an
extension that adds kinds may not be loaded where a document using
them is read.

## Purity rules

Hooks get no I/O, no clock, no randomness and no global state. The
same source and options always produce the same tree. That is what
makes a declarative definition and a sandboxed WebAssembly extension
interchangeable, and it keeps the core free of global state.

## State belongs to one parse or render

One `Options` may serve several threads at once, and a render hook may
render another document while its own renders. The registered extension
is shared by all of them, so what a hook keeps for a later hook must
not live in it: one document's text would reach another's output.
`parse_instance` and `render_instance` return the extension one parse,
or one render, works with; the engine calls every hook of that run on
it and drops it at the end (decision 0093).

```rust
struct Endnotes {
    /// This render's notes. The registered extension's stays empty.
    notes: Mutex<Vec<String>>,
}

impl Extension for Endnotes {
    fn render_instance(&self, _values: &[(String, OptionValue)]) -> Option<Arc<dyn Extension>> {
        Some(Arc::new(Endnotes { notes: Mutex::default() }))
    }
    // The render hooks push to `self.notes`; `document_suffix` writes them.
}
```

An instance declares what the registered extension declares: names,
kinds, triggers and options are read once, from the registered one.
`render_instance` receives the option values of the options the render
was given, so a render hook that reads an option takes it from there.
A block's own state needs neither: it travels in the state box
`try_start` opens the block with.

## Limits

Built-in extensions enforce the reference implementations' limits
(table column count, footnote nesting) the way the core does; loaded
extensions inherit the format's limits (M6). A hook that returns an
error ends its extension's part in the document and is reported as a
problem, not a panic.

A few bounds keep a document's cost linear whatever its extensions do
(decision 0094). No document people write comes near one:

- a line opens at most 16 extension blocks, and none once it has passed
  through 100 open extension containers without taking any of it; the
  marker stays text;
- a block's text reaches the bracket hooks, as the content of groups
  nested in one another, at most 16 times over and 4 KiB more; a group
  past that has no `content`, like one that is not plain text;
- a host's or component's trigger hook sees at most 4 KiB of the line on
  each side of the trigger (a Rust hook borrows the whole line);
- `unput` stops at a delimiter run or a bracket that may still match,
  and `scan_run` gives an empty run once the hook has taken the trigger.

A trigger hook can count on seeing this much of its line, counted in
bytes of UTF-8 and cut only between characters. A host's hook, in
JavaScript, Python, C, or Swift, sees the whole line when the line is
4 KiB or shorter. On a longer line its window moves along the line in
2 KiB steps, so that the triggers near one another share one window,
and it always holds every whole character within 2 KiB of the trigger
byte on each side, up to the line's ends: between 2 and 4 KiB on each
side, depending on where the trigger falls. A component's hook sees
every whole character within 4 KiB on each side.

## Saying where a hook can act

Two declarations keep an extension from costing a document anything
where it has nothing to do (decision 0079). Both are optional, and
both are promises: the parser does not call the hook where the
declaration rules it out.

`block_start_bytes` returns the bytes one of which must begin a
line's content (the first byte of `BlockStartCtx::line`) for
`try_start` to open or convert a block there. A line that begins with
any other byte does not reach the hook, and when no registered
extension declared the byte, a line of paragraph text skips the walk
over block starts altogether. While the innermost open block is the
extension's own, as while a table takes its rows, every line still
reaches the hook. An extension that starts no blocks returns
`Some(&[])`. The default, `None`, declares nothing: the hook is called
on every line, and no line takes the short way.

`inline_trigger_follow(byte)` returns the bytes that must come right
after a trigger byte for `inline_trigger` to act on it: `ww.` after
the `w` of a `www.` link. Elsewhere the byte is literal text and does
not end the text run it is in, so a trigger on a common letter or
mark neither calls the hook nor cuts the text at every occurrence.
The default, no bytes, calls the hook at every occurrence.

When several extensions list the same trigger byte, each is asked in
registration order until one moves the cursor. A hook that takes
nothing leaves the byte to the next, and a byte none took is literal
text.

## Declarations are read once

The hooks that describe an extension rather than act on a document
(`kinds`, `inline_triggers`, `inline_trigger_follow`,
`inline_skip_bytes`, `block_start_bytes`, `text_marks`, `stream_kinds`,
`render_kinds`, `filters_html`, and `option_decls`) are read the first
time a set of `Options` parses or renders, and kept with those options
(decision 0084). Later parses and renders with the same options, or a
clone of them, do not ask again; registering an extension or setting
an option value reads them afresh. An extension whose declarations
change must be registered on new options.

## Passes that look for a byte

A `post_process` pass that only acts on text holding certain bytes,
as the email autolinks need an `@`, declares them in `text_marks`.
The inline parser then lists the leaf blocks whose text holds one,
and the pass reads the list from `TreeCtx::marked_leaves`: when it is
`Some`, no text node outside those blocks holds a declared byte, so
the pass visits them alone. It is `None`, and the pass walks the tree
from `root`, when the parse cannot vouch for the list: a declared byte
is a core special character, a trigger byte, or not ASCII; a block
hook put a text node with one outside every leaf block; an earlier
extension's pass wrote to the tree; or a driver built the context
with `TreeCtx::new` (decision 0086).

## Text nodes

A stretch of plain text between two constructs is one text node
(decision 0078): a mark that began nothing does not cut it. A decoded
character reference and an escaped character are text nodes of their
own, so every text node either reads exactly as the source bytes its
span covers or is one decoded piece. A `post_process` pass that scans
text can rely on the first and must allow for the second: a word can
still span two nodes where one of them is a decoded reference.

A close hook that moves text nodes to another block has nothing to
carry along: each text node's mapping to the source moves with it
(decision 0077).

## Blocks that take whole lines

A hook that consumes the line it acts on (`open_extension`,
`convert_paragraph`, the consume-rest helper) leaves the parse at the
line's end, and the parser records the block as ending on a blank
line, exactly as the reference implementation does for its whole-line
extension blocks. List tightness sees that: an item holding a table
followed by a sibling item renders loose, matching the reference byte
for byte. Hooks that only look at the line without consuming it do not
affect the flags.

## Lazy continuation and the look hook

When a line fails to continue the open blocks and the deepest open
block is a paragraph, the parser considers a lazy continuation. It
first asks whether anything would start a block on the line instead:
the built-in block starts, and each extension's `block_start_looks`.
Only when nothing would start a block does the line lazily continue
the paragraph — the reference implementation's rule, where the lazy
branch fires only when the block-start phase opened nothing.

The look hook receives a `LookCtx`: the line from the content
position, whether it is indented four or more columns, the arena, and
`container` — the parent of the first block that failed to continue.
That is the container the block-start phase would try against once
the failed blocks close, so the hook's answer should mirror what its
`try_start` would do from there. The description-lists built-in is
the worked example: a marker line over a container whose last child
is the extension's own item is a coming sibling definition, and the
hook says so, which keeps the line from lazily joining the item's
paragraph; over any other container it declines, so `> Term` followed
by a lazy `: def` stays one paragraph inside the quote.

## Post-processing passes

A `post_process` hook sees the finished tree and may rewrite it:
change a node's kind, splice children in or out
(`Arena::insert_child`/`remove_child`), or split one node into
several. The autolink built-in is the worked example: it walks the
tree skipping the subtrees of links, scans each run of adjacent text
nodes as one text (as the reference scans the node
`cmark_consolidate_text_nodes` makes), merges only the nodes an email
address touches, and replaces each of those with text, link, text. A
hook that walks children should collect the child list first — the
walk visits the node's children as they were, while splices add new
ones beside them.

Leave alone the nodes a pass does not rewrite: the passes after it may
need them as the inline parser left them. Smart typography finds the
replacements it undoes inside math as whole text nodes, which a pass
that merged every run of text before it would hide (decision 0067).

A pass may run again over blocks it already settled: an incremental
update runs the whole-tree passes over the assembled document, and
reports as changed the blocks whose nodes differ afterwards. So a
pass that finds a node already as it would make it should leave it,
not rebuild it; a rebuilt equal node counts as a change and widens
the span the update reports (decision 0068).

A whole-tree pass can also settle an update's reparsed blocks alone,
through `post_process_window`. It gets the new blocks and the ones
they replaced, and returns `true` when it has given the new blocks
exactly what a pass over the whole document would, having written
nothing outside them; it returns `false` without writing anything
when it cannot tell, and the update runs `post_process` over the
whole tree instead. Heading identifiers settle a window whose slugs
match the replaced blocks', and footnotes one whose labels do.

Passes run in registration order, so an update stays incremental
only when block-local passes come before whole-tree passes, and
document passes before the other whole-tree passes. The `all` set
registers the built-ins in that order (GFM, footnotes, heading
identifiers); any other order still gives the right document, but
through a full parse on every update.

Inline trigger hooks and post-process hooks see the source at
different stages: a trigger hook sees the raw subject bytes (escapes
and entities not yet decoded), a post-process hook sees the decoded
text node contents. The autolink matchers rely on the first — a match
swallows bytes that would otherwise start emphasis or an entity —
while the email pass works on the second, the same order the
reference implementation uses.

## Output filtering

An extension that wants to police raw HTML output implements
`filters_html` (returns true) and `html_filter`. The HTML renderer
then runs every raw HTML literal — HTML blocks and inline raw HTML
alike — through the registered filters: at each `<` in the literal it
presents the bytes from that `<` on, and any filter returning false
replaces that one `<` with `&lt;`. Nothing else in the literal
changes. Parsing is untouched; the filter decides only about output,
which is why the tagfilter built-in needs no node kinds and no hooks
besides the filter. When no registered extension filters, the
renderer keeps its verbatim path and the check costs nothing.

## Rendering any node kind

`render` draws an extension's own kinds and `render_override` a core
node the extension claimed while parsing. To draw any other node — an
unclaimed link, a paragraph, raw HTML, or another extension's
footnote reference — an extension lists the kinds in `render_kinds`
and implements `render_kind` (decision 0061). Kinds are core kind
names as `Node::kind_name` spells them (`paragraph`, `heading`,
`blockquote`, `list`, `item`, `code_block`, `html_block`,
`thematic_break`, `text`, `soft_break`, `hard_break`, `code_span`,
`inline_html`, `emphasis`, `strong`, `link`; an image is a `link`) or
another extension's kinds.
`document` cannot be listed.

The hook gets the node as a `CoreNode`: its kind, and attributes with
the node's own data first, then whatever a claim or its extension set.

| kind | attributes |
| --- | --- |
| `list` | `ordered`, `start`, `tight` |
| `item`, `paragraph` | `tight` (inside a tight list) |
| `heading` | `level` |
| `code_block` | `fenced`, `info` (when present), `literal` |
| `html_block`, `inline_html`, `text` | `literal` |
| `code_span` | `literal`, normalized as the code span renders it |
| `link` | `destination`, `title` (when present), `image`, and `alt` for an image |
| an extension kind | the node's own attributes |

The children arrive as `OverrideChildren`: `kinds()` names each one
without rendering it, and `render_next` renders the next with the
built-in conventions. The hook writes the node's whole HTML and
returns true, or returns false to decline; what it wrote is then
dropped and the next listing extension, in registration order, is
offered the node, and after the last the node renders as usual.

- **Children render first, and once.** A node a hook may render has
  its children rendered before it is offered, and kept: `render_next`
  hands the hook a kept rendering, and a second hook, or the usual
  rendering after a decline, reuses it. Rendering never nests a call
  per level, so hooked nodes nest as deep as the input does. A hook can
  number or collect what it renders: it sees each node once, in
  document order, except that a node's descendants come before the
  node itself (a quote inside a hooked quote is offered first). A
  child renders, and meets its own hooks, even when the hook that
  holds it never pulls it.
- **The raw HTML policy wins.** `html_block` and `inline_html` reach
  a hook only under `RawHtml::Allow`, so a sanitizing hook replaces
  the built-in allowlist only where raw HTML is allowed at all.
- **The output is trusted.** What a hook writes is the host's own
  markup; the engine checks no URL in it. Escape what you copy from
  attributes (`basic_html::escape_html`, `escape_href`).

With no extension listing a kind, the renderer takes its usual path
and pays nothing.

## Streaming an extension's own kinds

`render` hands an extension each child's HTML in a buffer of its own,
so a hook can arrange its children (a table groups its rows into
`thead` and `tbody`). That costs a copy of every byte per level. A
kind whose markup around its children does not depend on what they
render to can stream instead (decision 0076): list it in
`stream_kinds`, and implement `render_open`, which writes the node's
opening before its children, and `render_close`, which writes its
closing after them. The children render straight into the output in
between, as inline content for an `inline_text` kind and as blocks
otherwise, each as if it began the output: a block child adds no line
break of its own before it, as in its own buffer under `render`.

The hooks get a `StreamNode`: the node, its id, and the arena, so a
hook can read its surroundings (`previous` and `last_child` are there
for the common cases; `Arena::parent` and `Arena::children` for the
rest). A streamed kind never reaches `render`. The built-in tables,
strikethrough, highlight, math, wiki links, and description lists
stream (a description's definition, which unwraps a tight paragraph,
does not); `crates/zmark-ext/tests/table_stream.rs` holds the tables to
the HTML their collected rendering writes.

## Where a node came from

Every node a render hook gets carries its span and the document's
source (decision 0081): `CoreNode::span` is the byte range the node
was parsed from, `CoreNode::source` the whole source, and
`CoreNode::source_text()` the node as written, `None` only for a span
an extension set outside the source. The span covers the node's
markers too: a heading's `#` run and closing sequence, a setext
underline, a container's `>` on continuation lines. An identifier
taken from a heading as written, with `{{name}}` rather than the
variable's value, starts from there.

Host extensions get the span in their language's string units, the
units their other offsets count: bytes in C (`source_start`,
`source_end`) and Swift (a `Range<Int>` over `utf8`), UTF-16 code
units in JavaScript (`[start, end]`, for `source.slice`), characters
in Python (`(start, end)`, for `source[start:end]`).

## Slots filled after the render

Some HTML can only be written once the whole document has rendered: a
table of contents before the headings it lists, an identifier that
must avoid every identifier the document's raw HTML uses. A render
hook leaves a slot where such HTML belongs, U+0000, a key, U+0000
(`zmark_core::extension::slot(key)` writes one; a key is 1 to 128
ASCII letters, digits, `-`, `_`, `.`, `:` and `/`), and collects what
it needs while the render goes on.

After the last node and every `document_suffix`, the renderer offers
each slot in the output, in output order, to the extensions whose
`fills_slots` is true, in registration order. `fill_slot(key, out)`
writes the slot's HTML and returns true, or returns false to pass it
on; a slot no extension fills renders as nothing. Prefix keys with the
extension's name when several extensions fill slots.

No document can forge a slot: the parser turns every U+0000 in a
source into U+FFFD. While any extension fills slots, a U+0000 that
does not open a valid slot becomes U+FFFD, and so does one in a
filler's output, so the result holds none. With no filling extension,
the output is never searched.

## Rendering from inside a hook

A render hook may parse and render another document, with the options
of the render it is in or with others: transclusion renders the
embedded document with its own options and its own nesting limit.
The inner render has its own instance of each extension that answers
`render_instance`, and runs `begin_render`, `document_suffix` and the
slot fill on it, so neither render touches what the other has collected.
A host extension's callbacks are the same in both, so a host that
collects during a render keeps one collection per open render: push a
fresh one in `begin_render` and pop it when the render's last hook has
run. Each level of embedding takes a level of the call stack; the host
bounds the depth.

## Claiming a whole span

A trigger hook either tags a delimiter run (emphasis-style pairing)
or, through `InlineTriggerCtx::emit_node(take, kind, attrs)`, turns
`take` bytes from the cursor into one childless node of a declared
kind: `#tag`, `{{variable}}`, `@mention`. The claim takes at least the
trigger byte and at most the rest of the line, and its attributes
carry what the span holds.

## Opening a bracket

Syntax whose content is Markdown, such as an inline note `^[...]`,
needs children rather than attributes. A trigger hook calls
`InlineTriggerCtx::open_bracket(take, kind, attrs)` with a marker that
ends with `[`. The engine treats it as a link's opening bracket: the
content is parsed as usual, across line breaks within the paragraph,
with code, links, emphasis and nested brackets inside, and the
matching `]` makes one node of `kind` whose children are that content.
No link is looked for after the `]`, emphasis never pairs across it,
and a marker never closed stays text, as an unclosed `[` does. A
bracket opened this way does not count for `in_bracket`, so autolinks
still form inside a note; `in_extension_bracket` tells a match that
the next unbalanced `]` closes the bracket, and the built-in autolink
ends a URL before it. Footnote references inside resolve against the
page's definitions. Host bindings reach it through the trigger
hook's bracket decision: `ZMARK_INLINE_BRACKET` in C, `{ kind, open }`
in JS, `{"kind": ..., "open": n}` in Python and `.bracket` in Swift
(decision 0082).

## Before and after a render

`begin_render` runs before any node of a render, on the render's
instance, which starts empty; a host callback starts what it collects
there. `document_suffix` appends HTML after the last block,
the way footnote definitions follow the document. Together with
`render_kind` they carry a house footnote or endnote style: number
each reference as it renders, then list the notes at the end. Slots
(above) carry what must go earlier in the document than the point
where it is known.

## Id prefixes

`heading_identifiers` and `footnotes` take an `id_prefix` string
option, empty by default, set with `set_extension_option`. The prefix
goes in front of each heading id (after deduplication) and of the
`fn-` and `fnref-` ids and their links, the way GitHub and micromark
keep generated ids from clashing with a page's own.

## Where to look

- `zmark-core/src/extension.rs` — the traits and context types.
- `crates/zmark-ext/src/*` — the built-ins as worked examples.
- `crates/zmark-ext/spec/*.md` — each extension's conformance
  examples in the CommonMark example format, including examples that
  show ordinary Markdown is unchanged when the extension is on.
