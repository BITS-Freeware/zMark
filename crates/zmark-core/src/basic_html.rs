//! The HTML renderer, with the URL safety policy and the raw HTML policy.
//!
//! It renders the document tree with the reference implementation's exact
//! line-breaking conventions (`cr` writes a newline only when the output
//! does not already end with one, and the closing tags of lists, items,
//! headings and paragraphs carry their own newline), so every specification
//! example compares byte for byte. The renderer stays in the core rather
//! than in the `zmark-html` crate (decision 0039).
//!
//! The walk is explicit: both the block and the inline recursion are
//! flattened into a work stack, so arbitrarily deep nesting cannot
//! overflow the call stack.

use crate::arena::{Arena, NodeId};
use crate::extension::AttrValue;
use crate::node::{ListData, Node};

/// Renders a parsed document to HTML the way milestone M1 does.
///
/// The output ends with a newline after the last block, exactly as the
/// reference implementations emit it; an empty document renders as
/// nothing.
#[must_use]
pub fn render(document: &crate::parser::Document<'_>) -> String {
    render_with(document, &crate::extension::Options::new())
}

/// Renders the document's HTML with the given options: extensions
/// registered in `options` render the node kinds they declared.
/// Extension kinds with no registered renderer produce no output.
#[must_use]
pub fn render_with(
    document: &crate::parser::Document<'_>,
    options: &crate::extension::Options,
) -> String {
    let mut out = String::new();
    render_reusing(document, options, &mut Scratch::default(), &mut out);
    out
}

/// The renderer's work stack between documents, emptied, so a
/// [`Session`](crate::Session) renders each document in the capacity the
/// ones before it grew.
#[derive(Default)]
pub(crate) struct Scratch {
    stack: Vec<Step>,
}

/// Renders the document's HTML like [`render_with`] into `out`, which
/// must be empty and whose capacity the output reuses, with the work
/// stack taken from `scratch` and left there afterwards.
pub(crate) fn render_reusing(
    document: &crate::parser::Document<'_>,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
    out: &mut String,
) {
    render_into(
        document,
        options,
        scratch,
        out,
        #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
        None,
    );
}

/// What [`render_fused`] scans the leaves with.
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
pub(crate) struct LeafScan<'a> {
    /// What the document parsed with
    /// ([`Options::begin_parse`](crate::extension::Options::begin_parse)),
    /// whose inline hooks the scan calls.
    pub(crate) parsing: &'a crate::extension::Options,
    /// The parse's inline session, whose buffers the scan reuses.
    pub(crate) inline: &'a mut crate::inline::InlineSession,
    /// The parse's buffer for a leaf's joined lines.
    pub(crate) join: &'a mut String,
    /// The leaves left to scan, one bit per node id, when extensions had
    /// the parse put the others in the tree; `None` scans every leaf
    /// (decision 0089).
    pub(crate) deferred: Option<&'a [u64]>,
}

/// Renders a document whose leaf blocks kept their text
/// ([`parse_blocks_reusing`](crate::parser::parse_blocks_reusing)) like
/// [`render_reusing`] renders the document a full parse makes: each
/// leaf's inline content parses as the leaf renders, straight into the
/// output (decision 0088).
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
pub(crate) fn render_fused(
    document: &crate::parser::Document<'_>,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
    out: &mut String,
    leaves: LeafScan<'_>,
) {
    let LeafScan {
        parsing,
        inline,
        join,
        deferred,
    } = leaves;
    let fused = Fused {
        session: inline,
        join,
        link_defs: &document.link_defs,
        extensions: (!parsing.is_empty()).then(|| parsing.extensions()),
        dispatch: &parsing.prepared().dispatch,
        deferred,
    };
    render_into(document, options, scratch, out, Some(fused));
}

/// What the one-call HTML path parses each leaf's inline content with
/// (see [`render_fused`]).
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
pub(crate) struct Fused<'a> {
    session: &'a mut crate::inline::InlineSession,
    join: &'a mut String,
    link_defs: &'a std::collections::HashMap<String, crate::node::LinkDef<'a>>,
    extensions: Option<&'a [std::sync::Arc<dyn crate::extension::Extension>]>,
    dispatch: &'a crate::inline::Dispatch,
    deferred: Option<&'a [u64]>,
}

#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
impl Fused<'_> {
    /// Whether the leaf `id` is left for the renderer to scan.
    fn scans(&self, id: NodeId) -> bool {
        self.deferred.is_none_or(|bits| {
            bits.get(id.index() / 64)
                .is_some_and(|word| word & (1 << (id.index() % 64)) != 0)
        })
    }
}

/// Renders a document parsed by
/// [`parse_native_gfm_blocks_reusing`](crate::parser::parse_native_gfm_blocks_reusing)
/// on the native GFM one-call fast path (decision 0099):
/// flat-slice tables, native tasklists, fused strikethrough, autolink
/// bigram prefilter + streaming email pass, and native tagfilter.
#[cfg(all(
    feature = "native-gfm",
    not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
))]
#[inline(never)]
pub(crate) fn render_native_gfm<'a>(
    document: &'a crate::parser::Document<'_>,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
    out: &mut String,
    inline: &'a mut crate::inline::InlineSession,
    join: &'a mut String,
    tables: &'a crate::native_gfm::TableStore,
) {
    debug_assert!(out.is_empty(), "the renderer writes into an empty buffer");
    let source_len = document.arena.span(document.root).len();
    out.reserve(source_len + source_len / 4 + 64);
    let mut renderer = Renderer {
        arena: &document.arena,
        source: document.source,
        extensions: &[],
        filters: &[],
        highlighter: options.code_highlighter().cloned(),
        highlight_limit: options.highlight_limit(),
        raw_html: options.raw_html_policy(),
        kind_hooks: &[],
        stream_kinds: &[],
        kinds: &[],
        core_hooks: &[None; crate::node::KIND_NAMES.len()],
        kind_cache: Default::default(),
        fresh: None,
        stream_at: None,
        prerendered: std::collections::HashMap::new(),
        prerendering: Vec::new(),
        empty_cr: false,
        out: std::mem::take(out),
        saved: Vec::new(),
        captured: Vec::new(),
        fused: Some(Fused {
            session: inline,
            join,
            link_defs: &document.link_defs,
            extensions: None,
            dispatch: &crate::prepared::PLAIN.dispatch,
            deferred: None,
        }),
        linkers: &[],
        stand_in: None,
        native_gfm: Some(tables),
    };
    let roots = document.arena.children(document.root);
    let stack = &mut scratch.stack;
    stack.clear();
    stack.reserve(roots.len() + 64);
    stack.extend(roots.iter().rev().map(|child| Step::Block(*child, false)));
    while let Some(step) = stack.pop() {
        renderer.run(step, stack);
    }
    *out = renderer.out;
}

#[allow(clippy::needless_lifetimes)]
fn render_into<'a>(
    document: &'a crate::parser::Document<'_>,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
    out: &mut String,
    #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
    fused: Option<Fused<'a>>,
) {
    debug_assert!(out.is_empty(), "the renderer writes into an empty buffer");
    // HTML runs about as long as its source, a little longer with tags
    // around short blocks (READMEs need 1.16 times their source);
    // sizing the output once up front saves the copies of growing it.
    let source_len = document.arena.span(document.root).len();
    out.reserve(source_len + source_len / 4 + 64);
    // The render's own instances of the extensions, held for as long as
    // the render: another render of the same options, on another thread
    // or inside one of this one's hooks, gets others (decision 0093).
    let run = options.begin_render();
    let options: &crate::extension::Options = &run;
    let prepared = options.prepared();
    let mut renderer = Renderer {
        arena: &document.arena,
        source: document.source,
        extensions: options.extensions(),
        filters: &prepared.filters,
        highlighter: options.code_highlighter().cloned(),
        highlight_limit: options.highlight_limit(),
        raw_html: options.raw_html_policy(),
        kind_hooks: &prepared.kind_hooks,
        stream_kinds: &prepared.stream_kinds,
        kinds: &prepared.kinds,
        core_hooks: &prepared.core_hooks,
        kind_cache: Default::default(),
        fresh: None,
        stream_at: None,
        prerendered: std::collections::HashMap::new(),
        prerendering: Vec::new(),
        empty_cr: false,
        out: std::mem::take(out),
        saved: Vec::new(),
        captured: Vec::new(),
        #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
        fused,
        #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
        linkers: &prepared.linkers,
        #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
        stand_in: None,
        #[cfg(all(
            feature = "native-gfm",
            not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
        ))]
        native_gfm: None,
    };
    let roots = document.arena.children(document.root);
    let stack = &mut scratch.stack;
    stack.clear();
    stack.reserve(roots.len() + 64);
    stack.extend(roots.iter().rev().map(|child| Step::Block(*child, false)));
    while let Some(step) = stack.pop() {
        renderer.run(step, stack);
    }
    for extension in options.extensions() {
        extension.document_suffix(&mut renderer.out);
    }
    if options
        .extensions()
        .iter()
        .any(|extension| extension.fills_slots())
        && renderer.out.contains(crate::extension::SLOT_MARK)
    {
        *out = fill_slots(&renderer.out, options.extensions());
        return;
    }
    // Every block's HTML ends with a newline, as the reference
    // implementations emit it; a document's output therefore ends with
    // one unless the document is empty.
    *out = renderer.out;
}

/// Puts each filling extension's HTML in place of the slots render
/// hooks left in `html` (decision 0081). A slot is [`SLOT_MARK`], a
/// valid key and [`SLOT_MARK`]; any other [`SLOT_MARK`] is a stray and
/// becomes U+FFFD, as is every one in a filler's output, so the result
/// holds none.
///
/// [`SLOT_MARK`]: crate::extension::SLOT_MARK
fn fill_slots(
    html: &str,
    extensions: &[std::sync::Arc<dyn crate::extension::Extension>],
) -> String {
    use crate::extension::SLOT_MARK;
    let fillers: Vec<&std::sync::Arc<dyn crate::extension::Extension>> = extensions
        .iter()
        .filter(|extension| extension.fills_slots())
        .collect();
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(SLOT_MARK) {
        out.push_str(&rest[..at]);
        let after = &rest[at + SLOT_MARK.len_utf8()..];
        let key = after
            .find(SLOT_MARK)
            .map(|end| &after[..end])
            .filter(|key| crate::extension::is_slot_key(key));
        let Some(key) = key else {
            out.push('\u{FFFD}');
            rest = after;
            continue;
        };
        let mark = out.len();
        for filler in &fillers {
            if filler.fill_slot(key, &mut out) {
                break;
            }
            out.truncate(mark);
        }
        if out[mark..].contains(SLOT_MARK) {
            let filled = out[mark..].replace(SLOT_MARK, "\u{FFFD}");
            out.truncate(mark);
            out.push_str(&filled);
        }
        rest = &after[key.len() + SLOT_MARK.len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// The closing tags of headings, by level.
const HEADING_CLOSE: [&str; 6] = [
    "</h1>\n", "</h2>\n", "</h3>\n", "</h4>\n", "</h5>\n", "</h6>\n",
];

/// One pending piece of rendering work.
#[derive(Debug)]
enum Step {
    /// Writes a newline unless the output already ends with one.
    Cr,
    /// Writes pre-rendered text.
    Text(String),
    /// Writes fixed markup: a closing tag, a line break.
    Static(&'static str),
    /// Writes a text node's text, escaped.
    Escaped(NodeId),
    /// Writes a code span, its content normalized and escaped.
    Code(NodeId),
    /// Writes an inline HTML node's text, running each `<` past the
    /// filtering extensions when any are registered.
    RawInline(NodeId),
    /// Writes a link's opening tag.
    LinkOpen(NodeId),
    /// Writes an image.
    Image(NodeId),
    /// Renders one block node; `tight` is true inside a tight list's item.
    Block(NodeId, bool),
    /// Renders one list item, whose children get `tight`.
    Item(NodeId, bool),
    /// Renders one node's inline children.
    Inline(NodeId),
    /// Renders one node's inline children from the one at this place
    /// on: what is left after a child that took steps of its own.
    InlineFrom(NodeId, u32),
    /// Renders an extension node with its children, per its kind's
    /// declaration: schedules a capture of each child, then the finish.
    Extension(NodeId),
    /// Renders one child of an extension node into a fresh buffer, as
    /// inline content or as a block: the current output is set aside
    /// until the matching `EndCapture`.
    Capture(NodeId, bool),
    /// Ends the innermost capture: its buffer joins the captured
    /// children and the set-aside output is restored.
    EndCapture,
    /// Renders one child of a streamed extension node straight into
    /// the output, as inline content or as a block, as if it began the
    /// output (see [`Renderer::fresh`]). The last field is the child's
    /// position among its siblings.
    Stream(NodeId, bool, u32),
    /// Writes a streamed extension node's closing through the close
    /// hooks, those of the kind at the second field's place among the
    /// streamed kinds. `wrapper` is as for [`Step::FinishExtension`].
    StreamClose(NodeId, u32, Option<(usize, usize)>),
    /// Offers an inline node to the extensions that render its kind,
    /// in document order, and expands it as usual when they decline.
    InlineKind(NodeId),
    /// Hands an extension node its captured children's HTML. For a
    /// block node, `wrapper` holds the output lengths before and after
    /// its leading line break, so a node that renders nothing leaves no
    /// line break behind.
    FinishExtension(Box<FinishExtension>),
    /// Renders a child of a node that a hook will render into a buffer
    /// of its own and keeps it, so the hook pulls it without rendering
    /// anything itself (children first, decision 0061). A child already
    /// kept is skipped.
    Prerender(NodeId, ChildMode, bool),
    /// Ends the innermost prerender: its buffer is kept for the child
    /// and the set-aside output is restored.
    EndPrerender(NodeId),
    /// Offers a node whose children are kept to the kind hooks, and
    /// renders it as usual when they decline.
    Offer(NodeId, bool, ChildMode),
    /// Renders an item or heading an extension claimed through its
    /// render override, its children kept.
    Marked(NodeId),
}

/// The state an extension node's finish step needs.
#[derive(Debug)]
struct FinishExtension {
    id: NodeId,
    wrapper: Option<(usize, usize)>,
}

/// The renderer's internals, visible to the extension context types in
/// `extension` that drive them.
pub(crate) struct Renderer<'a> {
    pub(crate) arena: &'a Arena<'a>,
    /// The document's source, which render hooks get with each node's
    /// span (decision 0081).
    pub(crate) source: &'a str,
    pub(crate) extensions: &'a [std::sync::Arc<dyn crate::extension::Extension>],
    /// The registered extensions that filter raw HTML output; empty
    /// when none do, which keeps raw literals on their verbatim path.
    pub(crate) filters: &'a [usize],
    /// The fenced-code highlighter, `None` by default: every fenced
    /// block then renders as plain escaped code.
    pub(crate) highlighter: Option<std::sync::Arc<dyn crate::extension::CodeHighlighter>>,
    /// The longest code offered to the highlighter, `None` when
    /// unlimited; longer blocks render as plain code.
    pub(crate) highlight_limit: Option<usize>,
    /// What raw HTML from the source becomes (decision 0054).
    pub(crate) raw_html: crate::extension::RawHtml,
    /// The kinds extensions render through `render_kind`, each with
    /// the indices of the listing extensions in registration order;
    /// empty when none list any, which keeps every node on its
    /// ordinary path.
    pub(crate) kind_hooks: &'a [(String, Vec<usize>)],
    /// The extension kinds that render as a stream, each with the
    /// indices of the listing extensions in registration order; read
    /// once per render (decision 0076).
    pub(crate) stream_kinds: &'a [(String, Vec<usize>)],
    /// Every kind named as inline text, streamed, or rendered through
    /// `render_kind`, with its places in those lists, so an extension
    /// node's kind is looked up once (see [`Self::kind_entry`]).
    pub(crate) kinds: &'a [(String, crate::prepared::KindEntry)],
    /// Each core kind's place in `kind_hooks`, by
    /// [`Node::kind_index`].
    pub(crate) core_hooks: &'a [Option<u32>; crate::node::KIND_NAMES.len()],
    /// The extension kinds found last, by where their names are stored
    /// (see [`Self::kind_entry`]).
    pub(crate) kind_cache: KindCache,
    /// Where a streamed node's child began: the output's length and
    /// the depth of set-aside outputs then. A conditional newline that
    /// meets the output at exactly this place writes nothing, as it
    /// would at the start of the buffer of its own the child renders
    /// into under `render`; any write moves the output past it.
    pub(crate) fresh: Option<(usize, usize)>,
    /// The streamed node's child that started last, with its position
    /// among its siblings, so a streamed child's hooks find their
    /// neighbors without searching the parent's children.
    pub(crate) stream_at: Option<(NodeId, usize)>,
    /// Children a hook already pulled through the override children,
    /// kept so a node renders once even when the hook that pulled it
    /// declines and the parent falls back to its usual rendering, or
    /// a second hook for the same kind pulls it again. Hooks with side
    /// effects (numbering, collecting) therefore see each node once.
    pub(crate) prerendered: std::collections::HashMap<NodeId, Prerendered>,
    /// Outputs and conditional-newline flags set aside while a child
    /// prerenders, innermost last.
    pub(crate) prerendering: Vec<(String, bool)>,
    /// Set when a conditional newline met an empty output: the newline
    /// a rendering into an empty buffer left out, which replaying that
    /// rendering in place must write back.
    pub(crate) empty_cr: bool,
    pub(crate) out: String,
    /// Outputs set aside while an extension node's child renders into
    /// a fresh buffer, innermost last.
    pub(crate) saved: Vec<String>,
    /// Children's HTML captured for extension nodes whose finish step
    /// has not run yet, in document order, innermost node's last.
    pub(crate) captured: Vec<String>,
    /// On the one-call HTML path, what each leaf's inline content
    /// parses with as the leaf renders (decision 0088); `None` when
    /// the document holds its inline nodes.
    #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
    pub(crate) fused: Option<Fused<'a>>,
    /// The extensions that link a scanned leaf's text (see
    /// `Extension::link_from_scan`), in registration order.
    #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
    pub(crate) linkers: &'a [usize],
    /// The arena and node the streaming hooks of a node rendered from
    /// the inline scan get for its place, made when the first such node
    /// renders (decision 0092).
    #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
    pub(crate) stand_in: Option<(Arena<'static>, NodeId)>,
    /// On the native GFM one-call fast path, the flat-slice tables and
    /// tasklist item states built during block parsing (decision 0099).
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    pub(crate) native_gfm: Option<&'a crate::native_gfm::TableStore>,
}

/// The extension kinds a render found last, each by the address and
/// length of the name it looked up (see [`Renderer::kind_entry`]).
/// Those names live as long as the document the render borrows, so
/// while the cache does no two different names share an address and
/// length. An empty slot holds address zero, which no name has.
#[derive(Default)]
pub(crate) struct KindCache {
    keys: [std::cell::Cell<(usize, usize)>; 4],
    entries: [std::cell::Cell<crate::prepared::KindEntry>; 4],
    /// The slot the next new kind takes, round the slots in turn.
    next: std::cell::Cell<usize>,
}

impl KindCache {
    /// What was found for the name at `key`, if it is kept.
    fn get(&self, key: (usize, usize)) -> Option<crate::prepared::KindEntry> {
        let at = self.keys.iter().position(|kept| kept.get() == key)?;
        Some(self.entries[at].get())
    }

    /// Keeps what was found for the name at `key`, in place of the
    /// kind kept longest.
    fn put(&self, key: (usize, usize), entry: crate::prepared::KindEntry) {
        let at = self.next.get() % self.keys.len();
        self.keys[at].set(key);
        self.entries[at].set(entry);
        self.next.set(at + 1);
    }
}

/// One child's rendering, as the override children produced it.
#[derive(Debug, Clone)]
pub(crate) struct Prerendered {
    /// Whether the rendering starts with a conditional newline, which
    /// replays against the output it lands in.
    leading_cr: bool,
    /// The rendering, without that newline.
    html: String,
}

/// How an override child renders: as inline content, as a list item,
/// or as a block. As an [`Step::Offer`]'s mode, where the node itself
/// sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildMode {
    Inline,
    Item,
    Block,
}

/// What [`RawHtml::Omit`](crate::extension::RawHtml::Omit) writes in
/// place of each piece of raw HTML: the reference implementation's
/// safe-mode marker, byte for byte.
pub const RAW_HTML_OMITTED: &str = "<!-- raw HTML omitted -->";

impl<'a> Renderer<'a> {
    /// Emits a raw HTML literal under the raw HTML policy: escaped
    /// under `Escape`, replaced by [`RAW_HTML_OMITTED`] under `Omit`,
    /// and under `Allow` run each `<` past the filtering extensions
    /// when any are registered. A literal that starts at
    /// (or holds) a disallowed tag start — tag name matched
    /// case-insensitively, followed by whitespace, `>` or `/>` — has
    /// that `<` replaced with `&lt;`; everything else passes through
    /// byte for byte.
    fn push_filtered(&mut self, literal: &str) {
        match self.raw_html {
            crate::extension::RawHtml::Allow => {}
            crate::extension::RawHtml::Escape => {
                self.out.push_str(&escape_html(literal));
                return;
            }
            crate::extension::RawHtml::Omit => {
                self.out.push_str(RAW_HTML_OMITTED);
                return;
            }
        }
        if self.filters.is_empty() {
            #[cfg(all(
                feature = "native-gfm",
                not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
            ))]
            if self.native_gfm.is_some() {
                // As below, in the stretches between the `<`s the filter
                // rejects.
                let bytes = literal.as_bytes();
                let mut written = 0;
                let mut at = crate::scan::find_any(bytes, 0, *b"<");
                while at < bytes.len() {
                    if !crate::native_gfm::tagfilter_allows(&bytes[at..]) {
                        self.out.push_str(&literal[written..at]);
                        self.out.push_str("&lt;");
                        written = at + 1;
                    }
                    at = crate::scan::find_any(bytes, at + 1, *b"<");
                }
                self.out.push_str(&literal[written..]);
                return;
            }
            self.out.push_str(literal);
            return;
        }
        // The literal goes out in the stretches between the `<`s the
        // filters reject, so one that keeps every `<` is one copy.
        let bytes = literal.as_bytes();
        let mut written = 0;
        let mut at = crate::scan::find_any(bytes, 0, *b"<");
        while at < bytes.len() {
            let allowed = self
                .filters
                .iter()
                .all(|&index| self.extensions[index].html_filter(&bytes[at..]));
            if !allowed {
                self.out.push_str(&literal[written..at]);
                self.out.push_str("&lt;");
                written = at + 1;
            }
            at = crate::scan::find_any(bytes, at + 1, *b"<");
        }
        self.out.push_str(&literal[written..]);
    }

    /// What the extensions declared about an extension kind: whether
    /// its nodes hold inline text, which decides how the node's
    /// children render, and its places among the streamed and hooked
    /// kinds. The nodes of a kind usually share one stored name, so the
    /// kinds found last are kept by where their names are stored, and
    /// the lists are searched only for a name not seen there.
    fn kind_entry(&self, kind: &'a str) -> crate::prepared::KindEntry {
        if self.kinds.is_empty() {
            return crate::prepared::KindEntry::default();
        }
        let key = (kind.as_ptr() as usize, kind.len());
        if let Some(entry) = self.kind_cache.get(key) {
            return entry;
        }
        let entry = self
            .kinds
            .iter()
            .find(|(listed, _)| listed == kind)
            .map(|(_, entry)| *entry)
            .unwrap_or_default();
        self.kind_cache.put(key, entry);
        entry
    }

    /// Schedules an extension node: each child renders into its own
    /// buffer, then the finish step hands the registered extensions the
    /// rendered children along with their nodes. The children go
    /// through the work stack rather than a nested render, so extension
    /// nodes nest as deep as the input does without growing the call
    /// stack.
    fn schedule_extension(
        &mut self,
        id: NodeId,
        wrapper: Option<(usize, usize)>,
        stack: &mut Vec<Step>,
    ) {
        let entry = match self.arena.kind(id) {
            Node::Extension(ext) => self.kind_entry(&ext.kind),
            _ => crate::prepared::KindEntry::default(),
        };
        let inline = entry.inline;
        if let Some(entry) = entry.stream {
            #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
            if inline && self.fused.as_ref().is_some_and(|fused| fused.scans(id)) {
                // A leaf the scan renders takes no steps of its own, so
                // it opens, renders, and closes here, as the steps
                // would one after another.
                self.stream_hooks(id, entry, true);
                self.fresh = Some((self.out.len(), self.depth()));
                self.leaf_inlines(id, stack);
                self.stream_close(id, entry, wrapper);
                return;
            }
            stack.push(Step::StreamClose(id, entry, wrapper));
            for (index, child) in self.arena.children(id).iter().enumerate().rev() {
                // Positions fit: a node id, and so a child count, is 32 bits.
                let index = u32::try_from(index).unwrap_or(u32::MAX);
                stack.push(Step::Stream(*child, inline, index));
            }
            self.stream_hooks(id, entry, true);
            return;
        }
        stack.push(Step::FinishExtension(Box::new(FinishExtension {
            id,
            wrapper,
        })));
        for child in self.arena.children(id).iter().rev() {
            stack.push(Step::Capture(*child, inline));
        }
    }

    /// Runs a streamed node's open or close hooks, in registration
    /// order, straight into the output.
    fn stream_hooks(&mut self, id: NodeId, entry: u32, open: bool) {
        let arena = self.arena;
        let Node::Extension(ext) = arena.kind(id) else {
            return;
        };
        let index = self
            .stream_at
            .filter(|&(child, _)| child == id)
            .map(|(_, index)| index);
        let node = crate::extension::StreamNode::new(arena, id, ext, index);
        let stream_kinds: &'a [(String, Vec<usize>)] = self.stream_kinds;
        for &index in &stream_kinds[entry as usize].1 {
            let extension = &self.extensions[index];
            if open {
                extension.render_open(node, &mut self.out);
            } else {
                extension.render_close(node, &mut self.out);
            }
        }
    }

    /// Starts a streamed node's child (see [`Step::Stream`]).
    fn stream_child(&mut self, child: NodeId, inline: bool, index: u32, stack: &mut Vec<Step>) {
        self.fresh = Some((self.out.len(), self.depth()));
        self.stream_at = Some((child, index as usize));
        if inline {
            self.inline_child(child, stack);
        } else {
            stack.push(Step::Block(child, false));
        }
    }

    /// Ends a streamed node (see [`Step::StreamClose`]).
    fn stream_close(&mut self, id: NodeId, entry: u32, wrapper: Option<(usize, usize)>) {
        self.stream_hooks(id, entry, false);
        self.fresh = None;
        if let Some((before, opened)) = wrapper {
            if self.out.len() == opened {
                self.out.truncate(before);
            }
        }
    }

    /// How many outputs are set aside: captures and prerenders render
    /// into buffers of their own.
    fn depth(&self) -> usize {
        self.saved.len() + self.prerendering.len()
    }

    /// Starts a child's capture (see [`Step::Capture`]).
    fn capture(&mut self, child: NodeId, inline: bool, stack: &mut Vec<Step>) {
        self.saved.push(std::mem::take(&mut self.out));
        stack.push(Step::EndCapture);
        if inline {
            self.inline_child(child, stack);
        } else {
            stack.push(Step::Block(child, false));
        }
    }

    /// Ends the innermost capture (see [`Step::EndCapture`]).
    fn end_capture(&mut self) {
        let restored = self.saved.pop().expect("a capture is open");
        let html = std::mem::replace(&mut self.out, restored);
        self.captured.push(html);
    }

    /// Hands an extension node to the registered extensions with its
    /// captured children. Extensions render in registration order; a
    /// kind no extension claims produces nothing.
    fn finish_extension(&mut self, finish: &FinishExtension) {
        let arena = self.arena;
        let ids = arena.children(finish.id);
        let htmls = self.captured.split_off(self.captured.len() - ids.len());
        let children: Vec<crate::extension::RenderedChild<'_>> = ids
            .iter()
            .zip(htmls)
            .map(|(child, html)| {
                let node = match arena.kind(*child) {
                    crate::node::Node::Extension(ext) => Some(&**ext),
                    _ => None,
                };
                let core_kind = match arena.kind(*child) {
                    crate::node::Node::Extension(_) => None,
                    core => Some(core.kind_name()),
                };
                crate::extension::RenderedChild {
                    node,
                    core_kind,
                    html,
                }
            })
            // An extension child that renders nothing here (a footnote
            // definition, whose place is the end of the document) is
            // not there for its parent's hook either.
            .filter(|child| child.node.is_none() || !child.html.is_empty())
            .collect();
        if let Node::Extension(ext) = arena.kind(finish.id) {
            for extension in self.extensions {
                extension.render(ext, &children, &mut self.out);
            }
        }
        if let Some((before, opened)) = finish.wrapper {
            if self.out.len() == opened {
                self.out.truncate(before);
            }
        }
    }
    /// The extensions that render a node's kind through
    /// `render_kind`, or `None` when none list it — always `None` when
    /// no extension lists any kind. Raw HTML kinds reach the hooks only
    /// under the `allow` policy.
    fn kind_hooks_for(&self, id: NodeId) -> Option<&'a [usize]> {
        self.kind_hook_entry(id)
    }

    /// Whether any extension renders the node's kind through
    /// `render_kind` (see [`kind_hooks_for`](Self::kind_hooks_for)).
    fn has_kind_hooks(&self, id: NodeId) -> bool {
        self.kind_hook_entry(id).is_some()
    }

    /// The listing extensions of the node's kind, if any list it.
    fn kind_hook_entry(&self, id: NodeId) -> Option<&'a [usize]> {
        if self.kind_hooks.is_empty() {
            return None;
        }
        let node = self.arena.kind(id);
        if matches!(node, Node::HtmlBlock(_) | Node::InlineHtml(_))
            && self.raw_html != crate::extension::RawHtml::Allow
        {
            return None;
        }
        let entry = match node {
            Node::Extension(ext) => self.kind_entry(&ext.kind).hooks,
            core => self.core_hooks[core.kind_index()],
        }?;
        let kind_hooks: &'a [(String, Vec<usize>)] = self.kind_hooks;
        Some(kind_hooks[entry as usize].1.as_slice())
    }

    /// The attributes a `render_kind` hook sees for a node: the node's
    /// own data first, then the attributes a claim or its extension
    /// set (`docs/extensions/api.md`, "Rendering any node kind").
    fn kind_hook_attrs(&self, id: NodeId, tight: bool) -> Vec<(crate::extension::Name, AttrValue)> {
        let mut attrs: Vec<(crate::extension::Name, AttrValue)> = Vec::new();
        let mut push = |name: &str, value: AttrValue| attrs.push((name.into(), value));
        match self.arena.kind(id) {
            Node::List(data) => {
                push("ordered", AttrValue::Bool(data.ordered));
                push(
                    "start",
                    AttrValue::Int(i64::try_from(data.start).unwrap_or(i64::MAX)),
                );
                push("tight", AttrValue::Bool(data.tight));
            }
            Node::Item(_) | Node::Paragraph => push("tight", AttrValue::Bool(tight)),
            Node::Heading(data) => push("level", AttrValue::Int(i64::from(data.level))),
            Node::CodeBlock(data) => {
                push("fenced", AttrValue::Bool(data.fenced));
                if let Some(info) = &data.info {
                    push("info", AttrValue::Str(info.to_string()));
                }
                push("literal", AttrValue::Str(data.literal.to_string()));
            }
            Node::HtmlBlock(data) => push("literal", AttrValue::Str(data.literal.to_string())),
            Node::Text(text) | Node::InlineHtml(text) => {
                push("literal", AttrValue::Str(text.to_string()));
            }
            Node::CodeSpan(text) => push(
                "literal",
                AttrValue::Str(crate::inline::normalize_code(text)),
            ),
            Node::Link(data) => {
                push("destination", AttrValue::Str(data.url.to_string()));
                if let Some(title) = &data.title {
                    push("title", AttrValue::Str(title.to_string()));
                }
                push("image", AttrValue::Bool(data.image));
                if data.image {
                    push("alt", AttrValue::Str(self.plain_text(id)));
                }
            }
            Node::Extension(ext) => attrs.extend(ext.attrs.iter().cloned()),
            Node::Document
            | Node::BlockQuote
            | Node::ThematicBreak
            | Node::SoftBreak
            | Node::HardBreak
            | Node::Emphasis
            | Node::Strong => {}
        }
        attrs.extend(self.arena.attrs(id).iter().cloned());
        attrs
    }

    /// Offers a node, its children kept, to the extensions listed for
    /// its kind, in registration order, appending the first rendering
    /// to `buf`. Returns whether an extension rendered; a declining
    /// hook's output is dropped.
    fn offer_kind(&mut self, id: NodeId, hooks: &[usize], tight: bool, buf: &mut String) -> bool {
        let attrs = self.kind_hook_attrs(id, tight);
        let node = self.arena.kind(id);
        // Owned, since the renderer is lent out below; an extension's
        // kind name is shared, not copied.
        let kind: crate::extension::Name = match node {
            Node::Extension(ext) => ext.kind.clone(),
            core => core.kind_name().into(),
        };
        let children_ids = self.arena.children(id).to_vec();
        let (node_span, node_source) = (self.arena.span(id), self.source);
        let extensions = self.extensions;
        for &index in hooks {
            let Some(extension) = extensions.get(index) else {
                continue;
            };
            let mark = buf.len();
            let mut children = crate::extension::OverrideChildren {
                renderer: self,
                children: &children_ids,
                next: 0,
            };
            let core = crate::extension::CoreNode {
                kind: &kind,
                attrs: &attrs,
                span: node_span,
                source: node_source,
            };
            if extension.render_kind(&core, &mut children, buf) {
                self.forget_children(&children_ids);
                return true;
            }
            buf.truncate(mark);
        }
        false
    }

    /// How a hooked node's children render, and the `tight` they get:
    /// the way the node's usual rendering renders them, so a kept
    /// rendering serves both the hook and a decline.
    fn hooked_child_mode(&self, id: NodeId, inline: bool) -> (ChildMode, bool) {
        let inline_mode = |inline: bool| {
            if inline {
                ChildMode::Inline
            } else {
                ChildMode::Block
            }
        };
        match self.arena.kind(id) {
            Node::List(data) => (ChildMode::Item, data.tight),
            Node::Heading(_) | Node::Paragraph | Node::Emphasis | Node::Strong | Node::Link(_) => {
                (ChildMode::Inline, false)
            }
            Node::Extension(ext) => (
                inline_mode(inline || self.kind_entry(&ext.kind).inline),
                false,
            ),
            _ => (inline_mode(inline), false),
        }
    }

    /// Schedules `then` after keeping a rendering of each of `id`'s
    /// children, so the hook that `then` runs pulls kept renderings and
    /// a hooked node nests as deep as the input does without growing
    /// the call stack.
    fn children_first(
        &self,
        id: NodeId,
        mode: ChildMode,
        tight: bool,
        then: Step,
        stack: &mut Vec<Step>,
    ) {
        stack.push(then);
        for child in self.arena.children(id).iter().rev() {
            stack.push(Step::Prerender(*child, mode, tight));
        }
    }

    /// Starts a child's prerender (see [`Step::Prerender`]).
    fn prerender(&mut self, child: NodeId, mode: ChildMode, tight: bool, stack: &mut Vec<Step>) {
        if self.prerendered.contains_key(&child) {
            return;
        }
        let out = std::mem::take(&mut self.out);
        let empty_cr = std::mem::replace(&mut self.empty_cr, false);
        self.prerendering.push((out, empty_cr));
        stack.push(Step::EndPrerender(child));
        match mode {
            ChildMode::Inline => self.inline_child(child, stack),
            ChildMode::Item => stack.push(Step::Item(child, tight)),
            ChildMode::Block => stack.push(Step::Block(child, tight)),
        }
    }

    /// Ends the innermost prerender (see [`Step::EndPrerender`]).
    fn end_prerender(&mut self, child: NodeId) {
        let (out, empty_cr) = self.prerendering.pop().expect("a prerender is open");
        let html = std::mem::replace(&mut self.out, out);
        let leading_cr = std::mem::replace(&mut self.empty_cr, empty_cr);
        self.prerendered
            .insert(child, Prerendered { leading_cr, html });
    }

    /// Offers a node whose children are kept (see [`Step::Offer`]).
    fn offer(&mut self, id: NodeId, tight: bool, at: ChildMode, stack: &mut Vec<Step>) {
        match at {
            ChildMode::Block => {
                if !self.offer_block_kind(id, tight) {
                    self.block_plain(id, tight, stack);
                }
            }
            ChildMode::Item => {
                if !self.offer_block_kind(id, tight) {
                    self.item_plain(id, tight, stack);
                }
            }
            ChildMode::Inline => {
                let hooks = self.kind_hooks_for(id).unwrap_or_default();
                let mut out = String::new();
                if self.offer_kind(id, hooks, false, &mut out) {
                    self.out.push_str(&out);
                } else {
                    self.inline_child_plain(id, stack);
                }
            }
        }
    }

    /// Offers a block-level node (a block, an item, or a block-level
    /// extension node) to the kind hooks, writing the rendering in place
    /// after the conditional newline every block starts with (a tight
    /// paragraph starts without one, as its built-in rendering does).
    /// Returns whether an extension rendered it.
    fn offer_block_kind(&mut self, id: NodeId, tight: bool) -> bool {
        let Some(hooks) = self.kind_hooks_for(id) else {
            return false;
        };
        let before = self.out.len();
        if !(tight && matches!(self.arena.kind(id), Node::Paragraph)) {
            self.cr();
        }
        let mut out = std::mem::take(&mut self.out);
        let rendered = self.offer_kind(id, hooks, tight, &mut out);
        self.out = out;
        if !rendered {
            self.out.truncate(before);
        }
        rendered
    }

    fn run(&mut self, step: Step, stack: &mut Vec<Step>) {
        match step {
            Step::Cr => self.cr(),
            Step::Text(text) => self.out.push_str(&text),
            Step::Static(text) => self.out.push_str(text),
            Step::Escaped(id) => {
                if let Node::Text(text) = self.arena.kind(id) {
                    escape_html_into(&mut self.out, text);
                }
            }
            Step::Code(id) => {
                if let Node::CodeSpan(text) = self.arena.kind(id) {
                    self.code_span(text);
                }
            }
            Step::RawInline(id) => {
                if let Node::InlineHtml(raw) = self.arena.kind(id) {
                    self.push_filtered(raw);
                }
            }
            Step::LinkOpen(id) => {
                if let Node::Link(data) = self.arena.kind(id) {
                    self.link_open(data);
                }
            }
            Step::Image(id) => {
                if let Node::Link(data) = self.arena.kind(id) {
                    self.image_open(data);
                    self.push_alt_text(id);
                    self.image_close(data);
                }
            }
            Step::Block(id, tight) => {
                if !self.replay(id) {
                    self.block(id, tight, stack);
                }
            }
            Step::Item(id, tight) => {
                if !self.replay(id) {
                    self.item(id, tight, stack);
                }
            }
            Step::Inline(id) => self.inline(id, 0, stack),
            Step::InlineFrom(id, from) => self.inline(id, from as usize, stack),
            Step::Extension(id) => self.schedule_extension(id, None, stack),
            Step::Capture(child, inline) => self.capture(child, inline, stack),
            Step::EndCapture => self.end_capture(),
            Step::Stream(child, inline, index) => self.stream_child(child, inline, index, stack),
            Step::StreamClose(id, entry, wrapper) => self.stream_close(id, entry, wrapper),
            Step::FinishExtension(finish) => self.finish_extension(&finish),
            Step::InlineKind(id) => {
                if self.replay(id) {
                    return;
                }
                let (mode, child_tight) = self.hooked_child_mode(id, true);
                let then = Step::Offer(id, false, ChildMode::Inline);
                self.children_first(id, mode, child_tight, then, stack);
            }
            Step::Prerender(child, mode, tight) => self.prerender(child, mode, tight, stack),
            Step::EndPrerender(child) => self.end_prerender(child),
            Step::Offer(id, tight, at) => self.offer(id, tight, at, stack),
            Step::Marked(id) => {
                let claimer = self
                    .arena
                    .extension_of(id)
                    .and_then(|index| self.extensions.get(index))
                    .cloned();
                if let Some(ext) = claimer {
                    if matches!(self.arena.kind(id), Node::Heading(_)) {
                        self.render_marked_heading(&ext, id);
                    } else {
                        self.render_marked_item(&ext, id);
                    }
                }
            }
        }
    }

    /// Takes a child's kept rendering out of the cache, if a hook
    /// pulled it.
    fn take_prerendered(&mut self, id: NodeId) -> Option<Prerendered> {
        if self.prerendered.is_empty() {
            return None;
        }
        self.prerendered.remove(&id)
    }

    /// Writes a kept rendering in place of rendering the node again.
    /// Returns whether one was kept.
    fn replay(&mut self, id: NodeId) -> bool {
        let Some(done) = self.take_prerendered(id) else {
            return false;
        };
        if done.leading_cr {
            self.cr();
        }
        self.out.push_str(&done.html);
        true
    }

    /// Writes one override child's kept rendering into `out`. Every
    /// child of a node offered to a hook or to a render override was
    /// rendered before the offer (children first), so the pull renders
    /// nothing itself, and later pulls and the parent's own rendering
    /// when its hook declines reuse the rendering.
    pub(crate) fn write_kept_child(&mut self, id: NodeId, out: &mut String) {
        let Some(done) = self.prerendered.get(&id) else {
            debug_assert!(false, "an override child renders before the offer");
            return;
        };
        if done.leading_cr && !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&done.html);
    }

    /// Drops the kept renderings of a node's children once the node
    /// rendered through a hook, which used them.
    fn forget_children(&mut self, children: &[NodeId]) {
        if !self.prerendered.is_empty() {
            for child in children {
                self.prerendered.remove(child);
            }
        }
    }

    /// Writes a newline unless the output is empty, a streamed node's
    /// child starts here (see [`Renderer::fresh`]), or the output
    /// already ends with one.
    fn cr(&mut self) {
        if self.out.is_empty() || self.fresh == Some((self.out.len(), self.depth())) {
            self.empty_cr = true;
        } else if self.out.as_bytes().last() != Some(&b'\n') {
            self.out.push('\n');
        }
    }

    /// Pushes `id`'s children as block steps, in document order.
    fn push_children(&self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        for child in self.arena.children(id).iter().rev() {
            stack.push(Step::Block(*child, tight));
        }
    }

    /// Expands one block node into work-stack steps. A node the kind
    /// hooks may render is offered once its children are kept.
    fn block(&mut self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        // An item in a block's place (an extension moved it out of its
        // list) renders as a loose item through `item`, which offers it
        // to the hooks as it offers any item; offering it here as well
        // would keep its children with the enclosing block's `tight`.
        if self.has_kind_hooks(id) && !matches!(self.arena.kind(id), Node::Item(_)) {
            let (mode, child_tight) = self.hooked_child_mode(id, false);
            let then = Step::Offer(id, tight, ChildMode::Block);
            self.children_first(id, mode, child_tight, then, stack);
            return;
        }
        self.block_plain(id, tight, stack);
    }

    /// Expands one block node into work-stack steps with its usual
    /// rendering.
    fn block_plain(&mut self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        match self.arena.kind(id) {
            Node::Document => {
                // A document inside the tree (an extension can build
                // one) renders its blocks in place.
                self.push_children(id, tight, stack);
            }
            Node::BlockQuote => {
                self.cr();
                self.out.push_str("<blockquote>\n");
                stack.push(Step::Static("</blockquote>\n"));
                stack.push(Step::Cr);
                self.push_children(id, false, stack);
            }
            Node::List(data) => {
                let item_tight = data.tight;
                self.cr();
                self.push_list_open_tag(data);
                stack.push(Step::Static(if data.ordered {
                    "</ol>\n"
                } else {
                    "</ul>\n"
                }));
                for item in self.arena.children(id).iter().rev() {
                    stack.push(Step::Item(*item, item_tight));
                }
            }
            Node::Item(_) => {
                // An item renders through its list; one an extension
                // moved out of its list renders as a loose item.
                stack.push(Step::Item(id, false));
            }
            Node::Heading(data) => {
                let level = data.level;
                let level_char = char::from(b'0' + level);
                if let Some(ext_index) = self.arena.extension_of(id) {
                    if self.extensions.get(ext_index).is_some() {
                        let then = Step::Marked(id);
                        self.children_first(id, ChildMode::Inline, false, then, stack);
                        return;
                    }
                    // The claiming extension is not registered for
                    // this render; the heading falls back to its
                    // built-in rendering.
                }
                self.cr();
                self.out.push_str("<h");
                self.out.push(level_char);
                self.out.push('>');
                stack.push(
                    match HEADING_CLOSE.get(usize::from(level).wrapping_sub(1)) {
                        Some(close) => Step::Static(close),
                        None => Step::Text(format!("</h{level_char}>\n")),
                    },
                );
                self.leaf_inlines(id, stack);
            }
            Node::ThematicBreak => {
                self.cr();
                self.out.push_str("<hr />\n");
            }
            Node::Paragraph => {
                #[cfg(all(
                    feature = "native-gfm",
                    not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
                ))]
                if let Some(tables) = self.native_gfm {
                    if let Some(table) = tables.table_for(id).copied() {
                        self.render_native_table(tables, table);
                        return;
                    }
                }
                if !tight {
                    self.cr();
                    self.out.push_str("<p>");
                    stack.push(Step::Static("</p>\n"));
                }
                self.leaf_inlines(id, stack);
            }
            Node::Extension(_) => {
                // The hook emits its own line breaks; a table's rows
                // and cells are placed by its hooks. A block that
                // renders nothing here (a footnote definition, whose
                // place is the end of the document) leaves no line
                // break behind either.
                let before = self.out.len();
                self.cr();
                let opened = self.out.len();
                self.schedule_extension(id, Some((before, opened)), stack);
            }
            Node::CodeBlock(data) => {
                self.cr();
                self.out.push_str("<pre><code");
                if let Some(info) = &data.info {
                    if !info.is_empty() {
                        self.out.push_str(" class=\"");
                        if !info.starts_with("language-") {
                            self.out.push_str("language-");
                        }
                        escape_html_into(&mut self.out, language_word(info));
                        self.out.push('"');
                    }
                }
                self.out.push('>');
                // Highlighting is a render-level option: the highlighter
                // hook answers for the language token of the info
                // string, and a decline (unknown language) or a fenced
                // flag of false falls through to plain escaped code —
                // byte-identical to the non-highlighting output. A
                // block over the highlighting budget is never offered.
                let within_budget = self
                    .highlight_limit
                    .is_none_or(|limit| data.literal.len() <= limit);
                let highlighted = if data.fenced && within_budget {
                    let language = data.info.as_ref().map(|info| language_word(info));
                    match (&self.highlighter, language) {
                        (Some(hook), Some(language)) if !language.is_empty() => {
                            hook.highlight(&data.literal, language)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                match highlighted {
                    Some(tokens) => self.out.push_str(&tokens),
                    None => escape_html_into(&mut self.out, &data.literal),
                }
                self.out.push_str("</code></pre>\n");
            }
            Node::HtmlBlock(data) => {
                // The literal's lines are already newline-terminated; emit
                // it as-is between conditional newlines, as the reference
                // renderer does, so trailing blank lines inside the block
                // are preserved. Each `<` runs past the filtering
                // extensions when any are registered.
                self.cr();
                self.push_filtered(&data.literal);
                self.cr();
            }
            _ => {
                // Inline nodes only appear inside leaf blocks.
            }
        }
    }

    /// Expands one list item: `<li>`, its children, then `</li>`.
    ///
    /// An item the parse phase claimed for an extension renders through
    /// that extension's render override instead.
    fn item(&mut self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        if self.has_kind_hooks(id) {
            let then = Step::Offer(id, tight, ChildMode::Item);
            self.children_first(id, ChildMode::Block, tight, then, stack);
            return;
        }
        self.item_plain(id, tight, stack);
    }

    /// Expands one list item with its usual rendering, or its claiming
    /// extension's.
    fn item_plain(&mut self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        if let Some(ext_index) = self.arena.extension_of(id) {
            if self.extensions.get(ext_index).is_some() {
                let then = Step::Marked(id);
                self.children_first(id, ChildMode::Block, tight, then, stack);
                return;
            }
            // The claiming extension is not registered for this render;
            // the item falls back to its built-in rendering.
        }
        self.cr();
        #[cfg(all(
            feature = "native-gfm",
            not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
        ))]
        let open_tag = match self.native_gfm.map_or(0, |tables| tables.task_state(id)) {
            1 => "<li><input type=\"checkbox\" disabled=\"\" /> ",
            2 => "<li><input type=\"checkbox\" checked=\"\" disabled=\"\" /> ",
            _ => "<li>",
        };
        #[cfg(not(all(
            feature = "native-gfm",
            not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
        )))]
        let open_tag = "<li>";
        self.out.push_str(open_tag);
        stack.push(Step::Static("</li>\n"));
        self.push_children(id, tight, stack);
    }

    /// Renders a claimed item through its extension's render override:
    /// the hook writes the whole item's output, pulling the children in
    /// through the override children so each child renders with the
    /// built-in renderer's exact conventions.
    fn render_marked_item(
        &mut self,
        ext: &std::sync::Arc<dyn crate::extension::Extension>,
        id: NodeId,
    ) {
        self.cr();
        let kind = match self.arena.kind(id) {
            Node::Item(_) => "item",
            _ => return,
        };
        let attrs = self.arena.attrs(id).to_vec();
        let children_ids = self.arena.children(id).to_vec();
        let (node_span, node_source) = (self.arena.span(id), self.source);
        let mut saved = std::mem::take(&mut self.out);
        let mut children = crate::extension::OverrideChildren {
            renderer: self,
            children: &children_ids,
            next: 0,
        };
        let core = crate::extension::CoreNode {
            kind,
            attrs: &attrs,
            span: node_span,
            source: node_source,
        };
        ext.render_override(&core, &mut children, &mut saved);
        self.out = saved;
        self.forget_children(&children_ids);
    }

    /// Renders a claimed heading through its extension's render
    /// override: like a claimed item, except the children pull through
    /// as inline content, the way a heading's own rendering does.
    fn render_marked_heading(
        &mut self,
        ext: &std::sync::Arc<dyn crate::extension::Extension>,
        id: NodeId,
    ) {
        self.cr();
        let kind = match self.arena.kind(id) {
            Node::Heading(_) => "heading",
            _ => return,
        };
        let attrs = self.arena.attrs(id).to_vec();
        let children_ids = self.arena.children(id).to_vec();
        let (node_span, node_source) = (self.arena.span(id), self.source);
        let mut saved = std::mem::take(&mut self.out);
        let mut children = crate::extension::OverrideChildren {
            renderer: self,
            children: &children_ids,
            next: 0,
        };
        let core = crate::extension::CoreNode {
            kind,
            attrs: &attrs,
            span: node_span,
            source: node_source,
        };
        ext.render_override(&core, &mut children, &mut saved);
        self.out = saved;
        self.forget_children(&children_ids);
    }

    /// Writes the opening tag of a list: `<ol>` with a `start` attribute
    /// when the first item is not numbered one.
    fn push_list_open_tag(&mut self, data: &ListData) {
        if !data.ordered {
            self.out.push_str("<ul>\n");
            return;
        }
        self.out.push_str("<ol");
        if data.start != 1 {
            use std::fmt::Write as _;
            // Writing to a `String` cannot fail.
            let _ = write!(self.out, " start=\"{}\"", data.start);
        }
        self.out.push_str(">\n");
    }

    /// Writes an image's tag up to its alt text.
    fn image_open(&mut self, data: &crate::node::LinkData<'_>) {
        self.out.push_str("<img src=\"");
        if !data.url.is_empty() && !is_dangerous_url(&data.url) {
            escape_href_into(&mut self.out, &data.url);
        }
        self.out.push_str("\" alt=\"");
    }

    /// Writes the rest of an image's tag after its alt text.
    fn image_close(&mut self, data: &crate::node::LinkData<'_>) {
        if let Some(title) = &data.title {
            self.out.push_str("\" title=\"");
            escape_html_into(&mut self.out, title);
        }
        self.out.push_str("\" />");
    }

    /// Streams one native GFM table directly from `tables` into `self.out`
    /// with zero per-row or per-cell allocations (decision 0099).
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    #[inline(never)]
    fn render_native_table(
        &mut self,
        tables: &'a crate::native_gfm::TableStore,
        table: crate::native_gfm::NativeTable,
    ) {
        const TH_OPEN: [&str; 4] = [
            "<th>",
            "<th align=\"left\">",
            "<th align=\"center\">",
            "<th align=\"right\">",
        ];
        const TD_OPEN: [&str; 4] = [
            "<td>",
            "<td align=\"left\">",
            "<td align=\"center\">",
            "<td align=\"right\">",
        ];
        const TD_EMPTY: [&str; 4] = [
            "<td></td>",
            "<td align=\"left\"></td>",
            "<td align=\"center\"></td>",
            "<td align=\"right\"></td>",
        ];

        let Some(fused) = self.fused.take() else {
            return;
        };
        let columns = table.columns as usize;
        let row_start = table.row_start as usize;
        let row_len = table.row_len as usize;

        self.cr();
        self.out.push_str("<table>\n<thead>\n<tr>\n");
        let head = tables.rows[row_start];
        let head_start = head.cell_start as usize;
        let head_len = (head.cell_len as usize).min(columns);
        for col in 0..columns {
            if col > 0 {
                self.out.push('\n');
            }
            self.out.push_str(TH_OPEN[tables.align_of(&table, col)]);
            if col < head_len {
                let text = tables.cell_str(self.source, tables.cells[head_start + col]);
                crate::inline::render_inlines_native_gfm(
                    fused.session,
                    text,
                    fused.link_defs,
                    crate::native_gfm::GfmMask::ALL,
                    self,
                );
            }
            self.out.push_str("</th>");
        }
        self.out.push_str("\n</tr>\n</thead>");
        if row_len > 1 {
            self.out.push_str("\n<tbody>");
            for r in 1..row_len {
                let row = tables.rows[row_start + r];
                let cell_start = row.cell_start as usize;
                let actual = (row.cell_len as usize).min(columns);
                self.out.push_str("\n<tr>\n");
                for col in 0..actual {
                    if col > 0 {
                        self.out.push('\n');
                    }
                    self.out.push_str(TD_OPEN[tables.align_of(&table, col)]);
                    let text = tables.cell_str(self.source, tables.cells[cell_start + col]);
                    crate::inline::render_inlines_native_gfm(
                        fused.session,
                        text,
                        fused.link_defs,
                        crate::native_gfm::GfmMask::ALL,
                        self,
                    );
                    self.out.push_str("</td>");
                }
                for col in actual..columns {
                    if col > 0 {
                        self.out.push('\n');
                    }
                    self.out.push_str(TD_EMPTY[tables.align_of(&table, col)]);
                }
                self.out.push_str("\n</tr>");
            }
            self.out.push_str("\n</tbody>\n</table>\n");
        } else {
            self.out.push_str("\n</table>\n");
        }
        self.fused = Some(fused);
    }

    /// Renders a leaf block's inline content: its inline nodes, or on
    /// the one-call HTML path its text, parsed as it renders.
    fn leaf_inlines(&mut self, id: NodeId, stack: &mut Vec<Step>) {
        #[cfg(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))]
        {
            self.inline(id, 0, stack);
        }
        #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
        {
            let Some(fused) = self.fused.take_if(|fused| fused.scans(id)) else {
                self.inline(id, 0, stack);
                return;
            };
            let arena = self.arena;
            // A leaf's one text part is its inline text; several join, as
            // the parse joins them.
            let kids = arena.children(id);
            let text: &str = match kids {
                [only] => match arena.kind(*only) {
                    Node::Text(text) => text,
                    _ => "",
                },
                _ => {
                    fused.join.clear();
                    for child in kids {
                        if let Node::Text(part) = arena.kind(*child) {
                            fused.join.push_str(part);
                        }
                    }
                    fused.join
                }
            };
            let mut marked = false;
            #[cfg(feature = "native-gfm")]
            if self.native_gfm.is_some() {
                crate::inline::render_inlines_native_gfm(
                    fused.session,
                    text,
                    fused.link_defs,
                    crate::native_gfm::GfmMask::ALL,
                    self,
                );
                self.fused = Some(fused);
                return;
            }
            let links_text = !self.linkers.is_empty();
            #[cfg(all(
                any(feature = "native-gfm", feature = "stage1"),
                not(target_family = "wasm")
            ))]
            if fused.extensions.is_none() && !links_text {
                // A leaf the shortcut leaves holds a stop byte, so it is
                // no plain run: the parse takes it.
                if !crate::inline::try_render_simple_leaf(
                    text,
                    crate::prepared::GfmMask::NONE,
                    self,
                ) {
                    crate::inline::render_inlines(
                        fused.session,
                        text,
                        fused.link_defs,
                        None,
                        fused.dispatch,
                        false,
                        self,
                    );
                }
                self.fused = Some(fused);
                return;
            }
            match crate::inline::plain_run(text, fused.dispatch, &mut marked) {
                Some(len) if marked && links_text => self.linked_text(&text[..len]),
                Some(len) => escape_html_into(&mut self.out, &text[..len]),
                None => crate::inline::render_inlines(
                    fused.session,
                    text,
                    fused.link_defs,
                    fused.extensions,
                    fused.dispatch,
                    links_text,
                    self,
                ),
            }
            self.fused = Some(fused);
        }
    }

    /// Writes a link's opening tag.
    fn link_open(&mut self, data: &crate::node::LinkData<'_>) {
        self.out.push_str("<a href=\"");
        if !data.url.is_empty() && !is_dangerous_url(&data.url) {
            escape_href_into(&mut self.out, &data.url);
        }
        if let Some(title) = &data.title {
            self.out.push_str("\" title=\"");
            escape_html_into(&mut self.out, title);
        }
        self.out.push_str("\">");
    }

    /// Writes a code span, its content normalized and escaped.
    fn code_span(&mut self, text: &str) {
        self.out.push_str("<code>");
        write_normalized_code_html(&mut self.out, text);
        self.out.push_str("</code>");
    }

    /// Renders a node's inline children from the one at `from` on.
    ///
    /// With no kind hooks and nothing kept from an earlier pull, text,
    /// breaks and code spans are written as the loop meets them, and
    /// emphasis and links are walked into in place: their closing tag
    /// and the children after them wait on the work stack while the
    /// loop goes on inside. Any other child takes steps of its own,
    /// and the rest wait behind those. The output is what one step per
    /// node writes, in the same order, without the steps.
    fn inline(&mut self, id: NodeId, from: usize, stack: &mut Vec<Step>) {
        let arena = self.arena;
        if !self.kind_hooks.is_empty() || !self.prerendered.is_empty() {
            for child in arena.children(id)[from..].iter().rev() {
                self.inline_child(*child, stack);
            }
            return;
        }
        let (mut id, mut from) = (id, from);
        'node: loop {
            let children = arena.children(id);
            for (index, &child) in children.iter().enumerate().skip(from) {
                let close = match arena.kind(child) {
                    Node::Text(text) => {
                        escape_html_into(&mut self.out, text);
                        continue;
                    }
                    Node::SoftBreak => {
                        self.out.push('\n');
                        continue;
                    }
                    Node::HardBreak => {
                        self.out.push_str("<br />\n");
                        continue;
                    }
                    Node::CodeSpan(text) => {
                        self.code_span(text);
                        continue;
                    }
                    Node::Emphasis => {
                        self.out.push_str("<em>");
                        "</em>"
                    }
                    Node::Strong => {
                        self.out.push_str("<strong>");
                        "</strong>"
                    }
                    Node::Link(data) if !data.image => {
                        self.link_open(data);
                        "</a>"
                    }
                    _ => {
                        if index + 1 < children.len() {
                            stack.push(Step::InlineFrom(id, (index + 1) as u32));
                        }
                        self.inline_child_plain(child, stack);
                        return;
                    }
                };
                if index + 1 < children.len() {
                    stack.push(Step::InlineFrom(id, (index + 1) as u32));
                }
                stack.push(Step::Static(close));
                (id, from) = (child, 0);
                continue 'node;
            }
            return;
        }
    }

    /// Expands one inline node into work-stack steps.
    fn inline_child(&mut self, child: NodeId, stack: &mut Vec<Step>) {
        if let Some(done) = self.take_prerendered(child) {
            stack.push(Step::Text(done.html));
            return;
        }
        // A node a kind hook may render is offered when its step runs,
        // so hooks see nodes in document order.
        if self.has_kind_hooks(child) {
            stack.push(Step::InlineKind(child));
            return;
        }
        self.inline_child_plain(child, stack);
    }

    /// Expands one inline node into work-stack steps with its usual
    /// rendering.
    fn inline_child_plain(&mut self, child: NodeId, stack: &mut Vec<Step>) {
        {
            match self.arena.kind(child) {
                Node::Text(_) => stack.push(Step::Escaped(child)),
                Node::CodeSpan(_) => stack.push(Step::Code(child)),
                Node::InlineHtml(_) => stack.push(Step::RawInline(child)),
                Node::SoftBreak => stack.push(Step::Static("\n")),
                Node::HardBreak => stack.push(Step::Static("<br />\n")),
                Node::Emphasis => {
                    stack.push(Step::Static("</em>"));
                    stack.push(Step::Inline(child));
                    stack.push(Step::Static("<em>"));
                }
                Node::Strong => {
                    stack.push(Step::Static("</strong>"));
                    stack.push(Step::Inline(child));
                    stack.push(Step::Static("<strong>"));
                }
                Node::Link(data) if data.image => stack.push(Step::Image(child)),
                Node::Link(_) => {
                    stack.push(Step::Static("</a>"));
                    stack.push(Step::Inline(child));
                    stack.push(Step::LinkOpen(child));
                }
                Node::Extension(_) => stack.push(Step::Extension(child)),
                Node::Document
                | Node::BlockQuote
                | Node::List(_)
                | Node::Item(_)
                | Node::Heading(_)
                | Node::ThematicBreak
                | Node::Paragraph
                | Node::CodeBlock(_)
                | Node::HtmlBlock(_) => {}
            }
        }
    }

    /// The plain text of an inline subtree, as image alt text. The walk is
    /// iterative so deeply nested images cannot overflow the stack.
    fn plain_text(&self, id: NodeId) -> String {
        let mut out = String::new();
        let mut stack: Vec<NodeId> = self.arena.children(id).iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            match self.arena.kind(node) {
                Node::Text(text) | Node::InlineHtml(text) => out.push_str(text),
                Node::CodeSpan(text) => out.push_str(&crate::inline::normalized_code(text)),
                Node::SoftBreak | Node::HardBreak => out.push(' '),
                _ => stack.extend(self.arena.children(node).iter().rev().copied()),
            }
        }
        out
    }

    /// Writes the plain text of an image's description, escaped, as its
    /// alt text. The walk is iterative so deeply nested images cannot
    /// overflow the stack.
    fn push_alt_text(&mut self, id: NodeId) {
        let arena = self.arena;
        let mut stack: Vec<NodeId> = arena.children(id).iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            match arena.kind(node) {
                Node::Text(text) | Node::InlineHtml(text) => escape_html_into(&mut self.out, text),
                Node::CodeSpan(text) => {
                    write_normalized_code_html(&mut self.out, text);
                }
                Node::SoftBreak | Node::HardBreak => self.out.push(' '),
                _ => stack.extend(arena.children(node).iter().rev().copied()),
            }
        }
    }
}

/// The one-call HTML path writes each construct as the steps for the
/// node it stands for write it (decision 0088).
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
impl crate::inline::InlineSink for Renderer<'_> {
    fn text(&mut self, text: &str) {
        escape_html_into(&mut self.out, text);
    }

    #[cfg(any(feature = "native-gfm", feature = "stage1"))]
    #[inline]
    fn plain_text(&mut self, text: &str) {
        debug_assert!(
            !text
                .as_bytes()
                .iter()
                .any(|&b| matches!(b, b'&' | b'<' | b'>' | b'"')),
            "plain_text called with HTML-special byte in {text:?}"
        );
        self.out.push_str(text);
    }

    fn code(&mut self, text: &str) {
        self.code_span(text);
    }

    fn html(&mut self, raw: &str) {
        self.push_filtered(raw);
    }

    fn soft_break(&mut self) {
        self.out.push('\n');
    }

    fn hard_break(&mut self) {
        self.out.push_str("<br />\n");
    }

    fn emph_open(&mut self) {
        self.out.push_str("<em>");
    }

    fn emph_close(&mut self) {
        self.out.push_str("</em>");
    }

    fn strong_open(&mut self) {
        self.out.push_str("<strong>");
    }

    fn strong_close(&mut self) {
        self.out.push_str("</strong>");
    }

    #[cfg(feature = "native-gfm")]
    fn strike_open(&mut self) {
        self.out.push_str("<del>");
    }

    #[cfg(feature = "native-gfm")]
    fn strike_close(&mut self) {
        self.out.push_str("</del>");
    }

    #[cfg(feature = "native-gfm")]
    fn email_link(&mut self, addr: &str, auto_mailto: bool) {
        self.out.push_str("<a href=\"");
        if auto_mailto {
            self.out.push_str("mailto:");
        }
        escape_href_into(&mut self.out, addr);
        self.out.push_str("\">");
        escape_html_into(&mut self.out, addr);
        self.out.push_str("</a>");
    }

    #[cfg(feature = "native-gfm")]
    fn www_link(&mut self, addr: &str) {
        self.out.push_str("<a href=\"http://");
        escape_href_into(&mut self.out, addr);
        self.out.push_str("\">");
        escape_html_into(&mut self.out, addr);
        self.out.push_str("</a>");
    }

    fn link_open(&mut self, link: &crate::node::LinkData<'_>) {
        Renderer::link_open(self, link);
    }

    fn link_close(&mut self) {
        self.out.push_str("</a>");
    }

    fn image_open(&mut self, link: &crate::node::LinkData<'_>) {
        Renderer::image_open(self, link);
    }

    fn alt_code(&mut self, text: &str) {
        write_normalized_code_html(&mut self.out, text);
    }

    fn alt_space(&mut self) {
        self.out.push(' ');
    }

    fn image_close(&mut self, link: &crate::node::LinkData<'_>) {
        Renderer::image_close(self, link);
    }

    fn ext_open(&mut self, node: &crate::extension::ExtNode) {
        self.scanned_hooks(node, true);
    }

    fn ext_close(&mut self, node: &crate::extension::ExtNode) {
        self.scanned_hooks(node, false);
    }

    fn linked_text(&mut self, text: &str) {
        Renderer::linked_text(self, text);
    }
}

#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
impl Renderer<'_> {
    /// Runs the streaming hooks of an extension node that one-call HTML
    /// renders straight from the inline scan, which has no place in the
    /// tree: the hooks get a stand-in for it (decision 0092). The kind
    /// is looked up without the kind cache, whose keys are names that
    /// live as long as the document, which this node's need not.
    fn scanned_hooks(&mut self, node: &crate::extension::ExtNode, open: bool) {
        let entry = self
            .kinds
            .iter()
            .find(|(kind, _)| kind.as_str() == &*node.kind)
            .and_then(|(_, entry)| entry.stream);
        let Some(entry) = entry else {
            debug_assert!(
                false,
                "a scanned extension node of a kind that does not stream"
            );
            return;
        };
        let (arena, id) = self.stand_in.get_or_insert_with(|| {
            let mut arena = Arena::new();
            let id = arena.alloc(Node::Document, crate::span::Span::default());
            (arena, id)
        });
        let place = crate::extension::StreamNode::new(arena, *id, node, None);
        for &index in &self.stream_kinds[entry as usize].1 {
            let extension = &self.extensions[index];
            if open {
                extension.render_open(place, &mut self.out);
            } else {
                extension.render_close(place, &mut self.out);
            }
        }
    }

    /// Writes a run of a scanned leaf's text with the links the linking
    /// extensions find in it, as their passes would split the tree's
    /// text nodes (decision 0092).
    fn linked_text(&mut self, text: &str) {
        self.link_stretch(text, 0);
    }

    /// Writes `text` with the links that the linker at `from` and the
    /// ones after it find: the linker reads the whole stretch, and each
    /// stretch it leaves unlinked is a run of its own to the next, as
    /// the next pass meets the text nodes on either side of a new link.
    /// A link out of order, empty, overlapping or not on character
    /// boundaries is left out.
    fn link_stretch(&mut self, text: &str, from: usize) {
        let Some(&index) = self.linkers.get(from) else {
            escape_html_into(&mut self.out, text);
            return;
        };
        let mut found = Vec::new();
        self.extensions[index].text_links(text, &mut found);
        let mut at = 0;
        for link in found {
            let range = link.range;
            if range.start < at
                || range.start >= range.end
                || !text.is_char_boundary(range.start)
                || text.get(range.end..).is_none()
            {
                continue;
            }
            self.link_stretch(&text[at..range.start], from + 1);
            let data = crate::node::LinkData {
                url: std::borrow::Cow::Owned(link.url),
                title: None,
                image: false,
                reference: None,
            };
            Renderer::link_open(self, &data);
            escape_html_into(&mut self.out, &text[range.clone()]);
            self.out.push_str("</a>");
            at = range.end;
        }
        self.link_stretch(&text[at..], from + 1);
    }
}

/// Whether a URL is one the default (safe) rendering suppresses: the
/// `javascript:`, `vbscript:`, `file:` and `data:` schemes, except the
/// image data schemes (`data:image/png`, `gif`, `jpeg` and `webp`).
///
/// Schemes are case-insensitive (RFC 3986, section 3.1), so the match
/// ignores ASCII case exactly as the reference implementation does:
/// `JavaScript:` is as dangerous as `javascript:`. Matching is by bytes
/// so multi-byte characters in the URL cannot split a comparison.
///
/// The HTML renderer applies this to every link and image destination,
/// rendering an empty `href` or `src` in place of a dangerous URL.
/// Extensions that render URLs of their own call it the same way, so a
/// link an extension creates is held to the same policy as a core one.
#[must_use]
pub fn is_dangerous_url(url: &str) -> bool {
    let bytes = url.as_bytes();
    let has_prefix = |prefix: &[u8]| {
        bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
    };
    if has_prefix(b"data:image/") {
        let rest = &bytes[11..];
        for ext in [&b"png"[..], &b"gif"[..], &b"jpeg"[..], &b"webp"[..]] {
            if rest.len() >= ext.len() && rest[..ext.len()].eq_ignore_ascii_case(ext) {
                return false;
            }
        }
        return true;
    }
    has_prefix(b"javascript:")
        || has_prefix(b"vbscript:")
        || has_prefix(b"file:")
        || has_prefix(b"data:")
}

/// Escapes a URL for use in an `href` or `src` attribute: bytes outside
/// the safe set percent-encode, and `&` and `'` become entities.
/// Extensions rendering URLs of their own use the same escaping, so
/// attributes stay consistent across the built-in and extension output.
pub fn escape_href(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    escape_href_into(&mut out, url);
    out
}

/// Appends `url` to `out` escaped for an `href` or `src` attribute, as
/// [`escape_href`] returns it, without a string of its own.
pub fn escape_href_into(out: &mut String, url: &str) {
    // The bytes that are written escaped: all but ASCII letters,
    // digits, and the punctuation a URL keeps as it is.
    const HREF_ESCAPED: [bool; 256] = {
        let mut table = [true; 256];
        let mut i = 0usize;
        while i < 256 {
            let c = i as u8;
            table[i] = !(c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    b'-' | b'_'
                        | b'.'
                        | b'+'
                        | b'!'
                        | b'*'
                        | b'('
                        | b')'
                        | b','
                        | b'%'
                        | b'#'
                        | b'@'
                        | b'?'
                        | b'='
                        | b';'
                        | b':'
                        | b'/'
                        | b'$'
                        | b'~'
                ));
            i += 1;
        }
        table
    };
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.reserve(url.len());
    let bytes = url.as_bytes();
    let mut run = 0;
    // The runs of bytes written as they are go by eight at a time.
    let mut at = crate::scan::find_marked(bytes, 0, &HREF_ESCAPED);
    while let Some(&byte) = bytes.get(at) {
        // A run of safe bytes is ASCII, so a nonempty one starts and
        // ends on character boundaries; an empty one may sit inside a
        // multi-byte character, between two encoded bytes.
        if run < at {
            out.push_str(&url[run..at]);
        }
        run = at + 1;
        match byte {
            b'&' => out.push_str("&amp;"),
            b'\'' => out.push_str("&#x27;"),
            _ => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0xF)]));
            }
        }
        at = crate::scan::find_marked(bytes, run, &HREF_ESCAPED);
    }
    out.push_str(&url[run..]);
}

/// Escapes text the way the reference implementation does: `&`, `<`, `>` and
/// `"` become entities; `'` and `/` stay raw.
///
/// Public so sibling crates (the highlighting module) escape byte-for-byte
/// identically; the HTML renderer and the highlighter must agree exactly
/// on what is escaped, or a highlighted block and a plain block would
/// differ outside the spans.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    escape_html_into(&mut out, text);
    out
}

/// The language of a code block: its info string up to the first
/// whitespace, which is the reference's whitespace and the one the
/// parser trims the string by. A character reference can stand for a
/// line ending or a form feed, which HTML reads as the end of a class
/// name, so the word ends there and not only at a space or a tab.
pub(crate) fn language_word(info: &str) -> &str {
    let end = info
        .bytes()
        .position(|byte| matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'))
        .unwrap_or(info.len());
    &info[..end]
}

/// Writes a code span's normalized and HTML-escaped content directly
/// into `out` without allocating a temporary `String` even when the
/// code span contains line endings (CommonMark §6.1). On WebAssembly,
/// delegates to the shared [`crate::inline::normalized_code`] helper to
/// keep browser bundles compact.
#[cfg(target_family = "wasm")]
#[inline]
pub(crate) fn write_normalized_code_html(out: &mut String, content: &str) {
    escape_html_into(out, &crate::inline::normalized_code(content));
}

/// Writes a code span's normalized and HTML-escaped content directly
/// into `out` without allocating a temporary `String` even when the
/// code span contains line endings (CommonMark §6.1).
#[cfg(not(target_family = "wasm"))]
pub(crate) fn write_normalized_code_html(out: &mut String, content: &str) {
    let bytes = content.as_bytes();
    let len = bytes.len();
    if !bytes.iter().any(|&b| b == b'\r' || b == b'\n') {
        let stripped = len >= 2
            && bytes[0] == b' '
            && bytes[len - 1] == b' '
            && bytes.iter().any(|&b| b != b' ');
        escape_html_into(
            out,
            if stripped {
                &content[1..len - 1]
            } else {
                content
            },
        );
        return;
    }

    // With line endings, every `\r\n`, `\r`, or `\n` normalizes to a
    // single space. Strip one leading and one trailing normalized space
    // iff the normalized text is at least 2 bytes long, starts and ends
    // with a space/line-ending, and contains at least one non-space byte.
    let mut start = 0usize;
    let mut end = len;
    let starts_space = matches!(bytes[0], b' ' | b'\r' | b'\n');
    let ends_space = matches!(bytes[len - 1], b' ' | b'\r' | b'\n');
    if starts_space && ends_space && bytes.iter().any(|&b| !matches!(b, b' ' | b'\r' | b'\n')) {
        start = if bytes[0] == b'\r' && bytes.get(1) == Some(&b'\n') {
            2
        } else {
            1
        };
        end = if end >= 2 && bytes[end - 2] == b'\r' && bytes[end - 1] == b'\n' {
            end - 2
        } else {
            end - 1
        };
        debug_assert!(start < end);
    }

    let slice = &content[start..end];
    let sbytes = slice.as_bytes();
    out.reserve(sbytes.len());
    let mut run = 0usize;
    let mut i = 0usize;
    while i < sbytes.len() {
        let b = sbytes[i];
        if b == b'\r' || b == b'\n' {
            if i > run {
                escape_html_into(out, &slice[run..i]);
            }
            out.push(' ');
            i += if b == b'\r' && sbytes.get(i + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            run = i;
        } else {
            i += 1;
        }
    }
    if run < sbytes.len() {
        escape_html_into(out, &slice[run..]);
    }
}

#[cfg(not(target_family = "wasm"))]
#[inline(always)]
fn html_entity(byte: u8) -> &'static str {
    match byte {
        b'&' => "&amp;",
        b'<' => "&lt;",
        b'>' => "&gt;",
        _ => "&quot;",
    }
}

/// Appends `text` to `out` with `&`, `<`, `>` and `"` escaped, as
/// [`escape_html`] returns it, without a string of its own.
pub fn escape_html_into(out: &mut String, text: &str) {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS {
        zmark_simd::escape_html_into(text, out);
        return;
    }
    escape_html_into_scalar(out, text);
}

/// [`escape_html_into`] without vector instructions: what a build
/// without the `simd` feature runs, and what a `simd` build runs on a
/// target with no vectors.
#[inline(always)]
fn escape_html_into_scalar(out: &mut String, text: &str) {
    // Byte-level scan with bulk runs between escapes: the escapable bytes
    // are all ASCII, so a non-ASCII byte can never start an escape and
    // runs may be copied verbatim, including multi-byte characters.
    let bytes = text.as_bytes();

    #[cfg(target_family = "wasm")]
    {
        out.reserve(text.len());
        let mut run = 0usize;
        loop {
            let at = crate::scan::find_html_special(bytes, run);
            out.push_str(&text[run..at]);
            out.push_str(match bytes.get(at) {
                Some(b'&') => "&amp;",
                Some(b'<') => "&lt;",
                Some(b'>') => "&gt;",
                Some(b'"') => "&quot;",
                _ => return,
            });
            run = at + 1;
        }
    }

    #[cfg(not(target_family = "wasm"))]
    {
        if bytes.is_empty() {
            return;
        }
        out.reserve(bytes.len());
        if bytes.len() < 16 {
            let mut run = 0usize;
            for (at, &b) in bytes.iter().enumerate() {
                if matches!(b, b'&' | b'<' | b'>' | b'"') {
                    if at > run {
                        out.push_str(&text[run..at]);
                    }
                    out.push_str(html_entity(b));
                    run = at + 1;
                }
            }
            if run < bytes.len() {
                out.push_str(&text[run..]);
            }
            return;
        }

        let first = crate::scan::find_html_special(bytes, 0);
        if first == bytes.len() {
            out.push_str(text);
            return;
        }
        if first > 0 {
            out.push_str(&text[..first]);
        }
        out.push_str(html_entity(bytes[first]));
        let mut run = first + 1;
        let len = bytes.len();

        // Borrow-free 8-byte SWAR dense-escape fallback (non-SIMD / scalar targets).
        const LO: u64 = 0x0101_0101_0101_0101;
        const HI: u64 = 0x8080_8080_8080_8080;
        #[inline(always)]
        fn eq_exact(word: u64, byte: u8) -> u64 {
            let x = word ^ (LO * u64::from(byte));
            !(((x & !HI).wrapping_add(!HI)) | x | !HI)
        }
        let mut pos = run;
        while pos + 8 <= len {
            let w = u64::from_le_bytes(bytes[pos..pos + 8].try_into().expect("8 bytes"));
            let mut hits = eq_exact(w & !(LO * 0x04), b'"') | eq_exact(w & !(LO * 0x02), b'<');
            while hits != 0 {
                let at = pos + (hits.trailing_zeros() >> 3) as usize;
                if at > run {
                    out.push_str(&text[run..at]);
                }
                out.push_str(html_entity(bytes[at]));
                run = at + 1;
                hits &= hits - 1;
            }
            pos += 8;
        }
        for (offset, &b) in bytes[pos..].iter().enumerate() {
            if matches!(b, b'&' | b'<' | b'>' | b'"') {
                let at = pos + offset;
                if at > run {
                    out.push_str(&text[run..at]);
                }
                out.push_str(html_entity(b));
                run = at + 1;
            }
        }
        if run < len {
            out.push_str(&text[run..]);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Scratch {
    /// Total heap backing capacity retained by this HTML renderer scratch, in
    /// bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        self.stack
            .capacity()
            .saturating_mul(core::mem::size_of::<Step>())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        escape_html, escape_html_into, escape_html_into_scalar, write_normalized_code_html,
    };

    fn escape_html_naive(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                _ => out.push(ch),
            }
        }
        out
    }

    #[test]
    fn dense_escape_html_matches_scalar_across_lengths_and_tile_boundaries() {
        let patterns = [
            "",
            "a",
            "<",
            "&<>\"",
            "plain text without escapes at all across more than sixty-four bytes of input",
            "<p><a href=\"https://example.com/?a=1&b=2\">link</a></p>\n",
            "\"\"\"&&&<<<>>>",
            "caf\u{e9} <tag attr=\"v&1\"> \u{1f600}",
        ];
        for p in patterns {
            let mut got = String::new();
            escape_html_into(&mut got, p);
            assert_eq!(got, escape_html_naive(p), "pattern {p:?}");
            got.clear();
            escape_html_into_scalar(&mut got, p);
            assert_eq!(got, escape_html_naive(p), "scalar, pattern {p:?}");
        }
        // Sweep across 16, 64, and 1024-byte SIMD tile boundaries with dense specials.
        let unit = "<p id=\"x\">&amp;</p>\n";
        let mut buf = String::new();
        for reps in [0usize, 1, 2, 4, 8, 50, 60, 80] {
            let dense = unit.repeat(reps);
            for pad in [0usize, 1, 7, 15, 16, 31, 63, 64] {
                let sample = format!("{}{dense}{}", "a".repeat(pad), "z".repeat(pad));
                buf.clear();
                escape_html_into(&mut buf, &sample);
                assert_eq!(buf, escape_html_naive(&sample), "reps={reps} pad={pad}");
                // The scalar path, which a `simd` build skips where the
                // target has vectors.
                buf.clear();
                escape_html_into_scalar(&mut buf, &sample);
                assert_eq!(
                    buf,
                    escape_html_naive(&sample),
                    "scalar, reps={reps} pad={pad}"
                );
            }
        }
    }

    #[test]
    fn streaming_normalized_code_matches_allocating_reference() {
        for sample in [
            "",
            " ",
            "  ",
            "   ",
            " a ",
            "  a  ",
            "\n",
            "\r",
            "\r\n",
            " \r\n",
            "\r\n ",
            "\r\na\r\n",
            "\na\n",
            "\n a \n",
            "a\nb\rc\r\nd",
            " <a&\"b>\n<c> ",
            "\n<tag & \"attr\">\r\n",
            "  \n\r\n  ",
        ] {
            let mut got = String::new();
            write_normalized_code_html(&mut got, sample);
            let expected = escape_html(&crate::inline::normalize_code(sample));
            assert_eq!(got, expected, "sample {sample:?}");
        }
    }

    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    #[test]
    fn direct_native_gfm_and_fused_paths_match_tree_even_with_stage1() {
        use crate::extension::{Options, RawHtml};

        let mut gfm = Options::new();
        gfm.extension(crate::native_gfm::tables())
            .extension(crate::native_gfm::strikethrough())
            .extension(crate::native_gfm::autolink())
            .extension(crate::native_gfm::tasklist())
            .extension(crate::native_gfm::tagfilter());

        let docs = [
            "# Heading *em* ~~strike~~\n\nParagraph with `code`, **bold**, [link](/u \"t\"), ![img](/i \"a\"), www.example.com, https://example.com/a, alice@example.com, and a&#64;example.com.\n",
            "| Left | Center | Right |\n| :--- | :---: | ---: |\n| `a` | *b* | ~~c~~ |\n| x\\|y | alice@example.com | <script>1</script> |\n| short |\n| 1 | 2 | 3 | 4 |\n",
            "- [x] done\n- [ ] todo\n  - [X] nested\n- plain\n\n1. [x] ordered task\n2. normal\n",
            "> quote\n>\n> | a | b |\n> | - | - |\n> | c | d |\n\n```rust\nlet x = 1 < 2 && 3 > 2;\n```\n\n    indented\n\n---\n\n<div>raw</div>\n\n<script>bad()</script>\n",
            "line1  \nline2\\\nline3\n\n[ref]: /dest \"title\"\n\n[ref] [[a](b)[x]](c)\n",
            "simple plain leaf without specials\n\n`single code`\n\n*single em*\n\n**single strong**\n\n~~single strike~~\n\n[single](https://example.com)\n",
            "intraword_under_score and a_b_c\n\n| plain cell | a_b | `code` | *em* | **strong** | ~~del~~ | [l](u) |\n| - | - | - | - | - | - | - |\n| 1 | 2 | 3 | 4 | 5 | 6 | 7 |\n",
        ];

        for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
            let mut opts = gfm.clone();
            opts.raw_html(policy);
            let mut parse_scratch = crate::parser::Scratch::default();
            let mut render_scratch = super::Scratch::default();
            let mut out = String::new();
            for src in docs {
                let tree = super::render_with(&crate::parser::parse_with(src, &opts), &opts);
                let doc =
                    crate::parser::parse_native_gfm_blocks_reusing(src, &opts, &mut parse_scratch);
                out.clear();
                let (inline, join, tables) = parse_scratch.native_gfm_parts();
                super::render_native_gfm(
                    &doc,
                    &opts,
                    &mut render_scratch,
                    &mut out,
                    inline,
                    join,
                    tables,
                );
                assert_eq!(
                    out, tree,
                    "direct native_gfm mismatch ({policy:?}): {src:?}"
                );
                parse_scratch.keep(doc);

                // Also exercise M31 fused scan path directly (which stage1 shadows on plain CM).
                let mut cm = Options::new();
                cm.raw_html(policy);
                let cm_tree = super::render_with(&crate::parser::parse_with(src, &cm), &cm);
                let parsing = cm.begin_parse();
                let cm_doc = crate::parser::parse_blocks_reusing(src, &parsing, &mut parse_scratch);
                out.clear();
                let (inline, join, deferred) = parse_scratch.inline_parts();
                super::render_fused(
                    &cm_doc,
                    &cm,
                    &mut render_scratch,
                    &mut out,
                    super::LeafScan {
                        parsing: &parsing,
                        inline,
                        join,
                        deferred: None,
                    },
                );
                let _ = deferred;
                assert_eq!(out, cm_tree, "direct fused mismatch ({policy:?}): {src:?}");
                parse_scratch.keep(cm_doc);
            }
        }
    }
}
