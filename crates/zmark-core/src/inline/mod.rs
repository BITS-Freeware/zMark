//! Phase 2 of the parser: inline content.
//!
//! The implementation follows the reference algorithm's inline phase: a
//! single left-to-right scan over the block's text that emits inline nodes
//! into a linked list, records emphasis delimiters and link brackets as it
//! goes, and resolves both stacks at the end. Emphasis handling mirrors the
//! delimiter-stack algorithm exactly, including the "rule of three" and the
//! per-delimiter-class opener boundaries that keep lookups linear.

mod entities;
mod entity_table;
pub(crate) mod fold;
pub(crate) mod unicode;

use std::borrow::Cow;
use std::collections::HashMap;

use crate::node::{LinkDef, Node};
use crate::parser::gathered::within;
use unicode::{is_ascii_punct_byte, is_punct_or_symbol, is_space};

/// The longest link label the inline phase will scan.
const MAX_LINK_LABEL_LENGTH: usize = 1000;

/// An inline node in the parser's working pool.
#[derive(Clone, Copy)]
struct Cell<'a> {
    alive: bool,
    kind: Kind<'a>,
    prev: Option<u32>,
    next: Option<u32>,
    first_child: Option<u32>,
    last_child: Option<u32>,
    /// The container holding this cell, if any; lets `unlink` repair the
    /// container's child endpoints in constant time.
    parent: Option<u32>,
    /// The cell's byte range in the block's inline text (not the source
    /// document: the offset mapping to source coordinates happens when
    /// the pool is attached to the tree). Containers' ranges cover their
    /// delimiters; break cells cover the trimmed whitespace and the
    /// line ending they stand for.
    start: u32,
    end: u32,
}

/// What a [`Cell`] holds.
///
/// A cell owns nothing (decision 0091): text is a slice of the block's
/// inline text wherever it is that text's bytes unchanged, or a stretch
/// of the parser's `owned` string where it is decoded (a character
/// reference) or replaced (an extension's text); an extension's node
/// waits in the parser's `exts`. So the pool empties without a look at
/// its cells, and a cell is copied rather than moved.
#[derive(Clone, Copy)]
pub(crate) enum Kind<'a> {
    /// Literal text; emphasis processing shortens these in place.
    Text(Txt<'a>),
    /// A code span's raw content; the renderers normalize it.
    Code(Txt<'a>),
    /// Raw inline HTML, verbatim.
    Html(Txt<'a>),
    /// A line break inside a paragraph.
    SoftBreak,
    /// A hard line break.
    HardBreak,
    /// Emphasis; children are its content.
    Emph,
    /// Strong emphasis; children are its content.
    Strong,
    /// A backslash-escaped character; its only child is the character
    /// as text. The wrapper keeps hooks that read the sibling chain —
    /// the footnote claim, for one — from seeing the escaped character
    /// as ordinary text, exactly as the reference's own wrapper does.
    Escaped,
    /// An extension's node; children are its content, and the kind
    /// name selects the extension's renderer. The number is the node's
    /// place in the parser's `exts`, whose box becomes the tree node's
    /// own when the cell is attached, without a copy.
    Ext(u32),
    /// A link or image; children are its content. The number is the
    /// link's place in the parser's `links`, which holds its
    /// destination, title and reference: few cells are links, and
    /// keeping those fields out of line keeps every cell small.
    Link(u32),
}

/// A text cell's characters: a slice that lives as long as the inline
/// text (a stretch of that text or a fixed string), or the byte range
/// of the parser's `owned` string that holds them.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Txt<'a> {
    Slice(&'a str),
    Owned(u32, u32),
}

impl<'a> Txt<'a> {
    /// The characters, reading an owned range from `owned`.
    #[inline(always)]
    fn get<'r>(self, owned: &'r str) -> &'r str
    where
        'a: 'r,
    {
        match self {
            Txt::Slice(text) => text,
            Txt::Owned(start, end) => &owned[start as usize..end as usize],
        }
    }

    /// The length in bytes.
    #[inline]
    fn len(self) -> usize {
        match self {
            Txt::Slice(text) => text.len(),
            Txt::Owned(start, end) => (end - start) as usize,
        }
    }

    /// Whether the characters are a slice: no owned range.
    #[inline]
    fn slice(self) -> Option<&'a str> {
        match self {
            Txt::Slice(text) => Some(text),
            Txt::Owned(..) => None,
        }
    }

    /// The first `len` bytes; `len` is on a character boundary.
    fn truncated(self, len: usize) -> Self {
        match self {
            Txt::Slice(text) => Txt::Slice(&text[..len]),
            Txt::Owned(start, _) => Txt::Owned(start, start + len as u32),
        }
    }

    /// All but the first `len` bytes; `len` is on a character boundary.
    fn without_front(self, len: usize) -> Self {
        match self {
            Txt::Slice(text) => Txt::Slice(&text[len..]),
            Txt::Owned(start, end) => Txt::Owned(start + len as u32, end),
        }
    }
}

// The pool empties without a walk over its cells only while a cell
// owns nothing (decision 0091).
const _: () = assert!(!std::mem::needs_drop::<Cell<'static>>());

/// Appends `text` to `owned` and returns its range there.
fn keep_owned(owned: &mut String, text: &str) -> Txt<'static> {
    let start = owned.len();
    owned.push_str(text);
    let range = |at: usize| u32::try_from(at).expect("inline text is at most 4 GiB");
    Txt::Owned(range(start), range(owned.len()))
}

/// One emphasis delimiter run.
pub(crate) struct DelimCell {
    alive: bool,
    ch: u8,
    can_open: bool,
    can_close: bool,
    length: usize,
    /// The position in the input the run starts at.
    position: usize,
    /// The text node holding the delimiter characters.
    node: u32,
    /// For a run an extension pushed: the extension node kind its
    /// pairs wrap their content in. `None` for the built-in emphasis
    /// delimiters, whose pairing the engine owns.
    ext_kind: Option<crate::extension::Name>,
    /// For a quote an extension pushed: the texts its text node takes
    /// when it opens and when it closes a matched pair.
    quote: Option<(&'static str, &'static str)>,
    prev: Option<u32>,
    next: Option<u32>,
}

/// The delimiter stack, a doubly-linked list walked from the tail.
#[derive(Default)]
struct DelimList {
    cells: Vec<DelimCell>,
    last: Option<u32>,
}

impl DelimList {
    /// The text node of the last run on the stack.
    fn last_node(&self) -> Option<u32> {
        self.last.map(|id| self.cells[id as usize].node)
    }

    fn push(&mut self, cell: DelimCell) {
        let id = self.cells.len() as u32;
        self.cells.push(DelimCell {
            prev: self.last,
            next: None,
            ..cell
        });
        if let Some(prev) = self.last {
            self.cells[prev as usize].next = Some(id);
        }
        self.last = Some(id);
    }

    fn remove(&mut self, id: u32) {
        let (prev, next) = {
            let cell = &self.cells[id as usize];
            (cell.prev, cell.next)
        };
        if let Some(p) = prev {
            self.cells[p as usize].next = next;
        }
        if let Some(n) = next {
            self.cells[n as usize].prev = prev;
        }
        if self.last == Some(id) {
            self.last = prev;
        }
        self.cells[id as usize].alive = false;
    }
}

/// One open link or image bracket.
struct Bracket {
    image: bool,
    /// The text node holding `[`.
    node: u32,
    /// For an image bracket, the text node holding the `!` before the
    /// `[`. A footnote claim consumes the bracket but leaves the
    /// marker; a matched link removes both.
    bang: Option<u32>,
    /// The input position of the bracket's start.
    position: usize,
    /// Whether another bracket opened between this one and the current
    /// position.
    bracket_after: bool,
    /// Whether this bracket is the retry a failed attempt's rewind
    /// opened: the same author mistake seen twice, so its failure
    /// records no second problem.
    rescued: bool,
    /// For a bracket an extension's trigger opened (`open_bracket`),
    /// the node its closing `]` makes and the length of the marker
    /// before the content, the `[` included.
    ext: Option<Box<ExtBracket>>,
    /// Whether this bracket or one below it opens link or image text,
    /// so a trigger inside it is inside a bracket (`in_bracket`).
    /// Extension brackets alone do not count.
    linkish: bool,
}

/// An extension bracket's node: see `Bracket::ext`.
struct ExtBracket {
    kind: crate::extension::Name,
    attrs: Vec<(crate::extension::Name, crate::extension::AttrValue)>,
    marker: usize,
}

/// The inline parser state.
struct Parser<'defs, 'a, 'ext> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    pool: Vec<Cell<'a>>,
    /// The fields of the pool's link cells, by the number each cell
    /// holds.
    links: Vec<crate::node::LinkData<'a>>,
    /// The text of the pool's owned text cells, each a range of it (see
    /// [`Txt::Owned`]).
    owned: String,
    /// The nodes of the pool's extension cells, by the number each cell
    /// holds; a node leaves when its cell is attached.
    exts: Vec<Option<Box<crate::extension::ExtNode>>>,
    /// Whether any cell was made outside the output list: a container
    /// or a child of one. Until then the pool is one flat list, and
    /// no container's range needs widening over its children.
    nested: bool,
    /// The first and last nodes of the output list.
    head: Option<u32>,
    tail: Option<u32>,
    delims: DelimList,
    brackets: Vec<Bracket>,
    no_link_openers: bool,
    /// Raw HTML scans that failed for lack of a closer, per the reference
    /// parser's guards against rescanning them.
    skip_comment: bool,
    skip_cdata: bool,
    skip_declaration: bool,
    skip_pi: bool,
    /// The registered extensions, or `None` on the plain path; the
    /// hook sites short-circuit on `None`.
    extensions: Option<&'ext [std::sync::Arc<dyn crate::extension::Extension>]>,
    /// The extensions' trigger and skip bytes, built once per parse.
    dispatch: &'defs Dispatch,
    /// The furthest position of each length of backtick run seen while
    /// scanning for code-span closers, as in the reference parser's memo
    /// table (which keeps the latest instead; see the scanner), with the
    /// recording call's generation in the high bits. Entries persist
    /// across scans, including successful ones that exited early, which
    /// is what the reference implementation does; the generation makes
    /// entries from earlier subjects read as "never seen" without
    /// re-zeroing the table.
    backticks_memo: Vec<u64>,
    memo_gen: u64,
    /// Whether a code-span scan has run to the end of this subject
    /// without finding a closer; only then do memo entries prove
    /// absence, exactly as the reference parser gates them.
    scanned_for_backticks: bool,
    link_defs: &'defs HashMap<String, LinkDef<'a>>,
    /// What is left of the parse's reference expansion budget; taken
    /// from the session and given back, so the leaf blocks share it.
    reference_budget: usize,
    /// Whether this text passed a reference over at the limit.
    reference_capped: bool,
    /// How many bytes of bracket groups this text may still offer the
    /// extensions' hooks (see [`BRACKET_OFFERS`]).
    bracket_budget: usize,
    /// Reusable buffer for normalized link-label lookups; taken from the
    /// session so one document's lookups share its capacity.
    label_scratch: String,
    /// The span of the leaf block whose inline text this is; the span
    /// recorded for problems found at inline level, since inline nodes
    /// keep no spans of their own.
    block_span: crate::span::Span,
    /// Problems noticed while parsing this block's inline content,
    /// drained by the caller after `run`.
    problems: Vec<crate::problems::Problem>,
    /// Where a failed bracket attempt rewound to, so the bracket the
    /// re-scan opens there is recognized as the parser's own retry —
    /// the same author mistake seen twice — and stays silent.
    rescue_position: Option<usize>,
    /// Positions of the subject's line ends (`\n` and `\r`), found on
    /// the first trigger hook that asks for its line's bounds. A hook
    /// fires once per trigger byte, so finding the bounds by scanning
    /// the line made a long line full of triggers quadratic; a binary
    /// search over these keeps it linear.
    line_breaks: std::cell::OnceCell<Vec<usize>>,
    /// Literal-span scans that found no closer: for each trigger byte,
    /// run length and rule set, the position after which no closer
    /// exists. The closer test does not depend on the opener, so any
    /// later opener of the same key fails at once, which keeps a
    /// paragraph of unclosed openers linear (see `literal_span`).
    literal_failed: Vec<(u32, usize)>,
    /// Whether code spans follow cmark 0.31.2's backtick memo.
    reference_memo: bool,
    /// Whether a text node of the block may hold one of the dispatch's
    /// mark bytes (see `Extension::text_marks`): set wherever text
    /// comes from bytes the text runs did not read past, or from a
    /// decoded or substituted string.
    marked: bool,
    /// A stretch of bytes the flanking walk steps over, `start..end`,
    /// as far as the last long walk saw it. Delimiter runs of different
    /// extensions can stand side by side (`=~=~`), each transparent to
    /// the others, so without it every run would walk over all of them.
    transparent: (usize, usize),
}

/// Runs of a literal span's trigger byte longer than this never open,
/// so the number of distinct run lengths scanned for stays bounded.
const MAX_LITERAL_RUN: usize = 32;

/// How many times over a text's bytes may reach the extensions' bracket
/// hooks as the content of groups they are in. A group inside another
/// is offered on its own and then as part of the outer one, so without
/// a bound a run of nested brackets would be copied once per level,
/// which is quadratic in its length. Past the bound a group's content
/// reads as absent, as it does for a group that is not plain text.
const BRACKET_OFFERS: usize = 16;

/// What a text may offer beyond [`BRACKET_OFFERS`] times its length, so
/// a short text's groups may nest deeper than that.
const BRACKET_OFFER_FLOOR: usize = 4096;

/// Backtick runs longer than this are never scanned for closers, as in
/// the reference implementation's `MAXBACKTICKS`.
const MAXBACKTICKS: usize = 1000;

/// The bits of a memo entry that hold the recorded run position; the
/// bits above them hold the recording call's generation.
const MEMO_POS_MASK: u64 = (1 << 40) - 1;

/// The generation bits a memo entry has room for: the generation
/// counts every leaf block a session parses, so an entry keeps the
/// count's low bits, and the memo empties each time they wrap to zero.
const MEMO_GEN_MASK: u64 = (1 << 24) - 1;

/// Parses one block's inline content.
///
/// Trailing whitespace comes off the subject first, as the reference
/// parser rtrims each block's inline text. `link_defs` holds the
/// document's reference definitions; every leaf block sees them all.
/// Scratch buffers reused across one document's inline parses: the cell
/// pool, delimiter list, bracket stack and backtick memo would otherwise
/// be reallocated for every leaf block.
#[derive(Default)]
pub(crate) struct InlineSession {
    /// The cell pool's storage, empty between leaf blocks; its cells
    /// borrow each block's text, so it changes lifetime on the way in
    /// and out (see [`crate::session::reuse`]).
    pool: Vec<Cell<'static>>,
    delims: DelimList,
    brackets: Vec<Bracket>,
    backticks_memo: Vec<u64>,
    memo_gen: u64,
    /// Scratch buffer reused for normalized link-label lookups.
    label_scratch: String,
    /// The attach walk's stack, reused across leaf blocks.
    attach: Vec<AttachFrame>,
    /// The attach walk's nodes made for lists not yet ended, reused
    /// likewise.
    made: Vec<crate::arena::NodeId>,
    /// The one-call HTML path's walk stack, reused likewise.
    walk: Vec<Walk>,
    /// The links' fields, kept out of their cells; empty between leaf
    /// blocks like the pool.
    links: Vec<crate::node::LinkData<'static>>,
    /// The owned text and extension nodes of the pool's cells, empty
    /// between leaf blocks likewise.
    owned: String,
    exts: Vec<Option<Box<crate::extension::ExtNode>>>,
    /// How many bytes of link destinations and titles the parse's
    /// reference links may still take from their definitions (see
    /// [`REFERENCE_EXPANSION_FLOOR`]).
    reference_budget: usize,
    /// The budget the parse began with.
    reference_limit: usize,
    /// Whether the parse passed a reference over at the limit.
    reference_capped: bool,
    /// Whether code spans follow cmark 0.31.2's backtick memo (see
    /// `Options::reference_code_span_memo`); set for each parse.
    pub(crate) reference_memo: bool,
}

/// The least a document's reference links may expand to, in bytes of
/// destination and title; a document larger than this may expand to
/// its own size. One long definition and many short references to it
/// would otherwise write an output quadratic in the input. The limit
/// and its floor are the reference implementation's.
pub(crate) const REFERENCE_EXPANSION_FLOOR: usize = 100_000;

impl InlineSession {
    /// Readies the session for the inline phase of a parse of
    /// `source_len` bytes: sets the budget its reference links share.
    /// The buffers keep their capacity.
    pub(crate) fn begin_parse(&mut self, source_len: usize) {
        self.reference_limit = source_len.max(REFERENCE_EXPANSION_FLOOR);
        self.reference_budget = self.reference_limit;
        self.reference_capped = false;
    }

    /// How many bytes the parse's reference links took from the budget,
    /// or `None` when one was passed over at the limit.
    pub(crate) fn reference_expansion(&self) -> Option<usize> {
        (!self.reference_capped).then(|| self.reference_limit - self.reference_budget)
    }
}

/// The length of `text` without the trailing whitespace a leaf
/// block's inline text loses, as the reference's `cmark_isspace` rtrim
/// does; the spec's whitespace definition includes vertical tab and
/// form feed.
fn rtrimmed_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut len = bytes.len();
    while len > 0
        && matches!(
            bytes[len - 1],
            b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\r' | b'\n'
        )
    {
        len -= 1;
    }
    len
}

/// The position of the first byte at or after `from` that `stops`
/// marks, or `bytes.len()` when none is. Eight bytes are looked up
/// together, without a branch between them, while none stops.
#[inline]
fn find_stop(bytes: &[u8], from: usize, stops: &[bool; 256]) -> usize {
    let mut at = from;
    while let Some(chunk) = bytes.get(at..at + 8) {
        if chunk
            .iter()
            .fold(false, |hit, &byte| hit | stops[usize::from(byte)])
        {
            break;
        }
        at += 8;
    }
    while at < bytes.len() && !stops[usize::from(bytes[at])] {
        at += 1;
    }
    at
}

/// When a leaf block's inline `text` is one run of plain text (no
/// byte in it can start an inline construct or call an extension, and
/// something is left after the trailing whitespace goes), the length
/// of that run. Such a text is its own and only inline node, so the
/// caller keeps the text node it has and skips the inline parse. A
/// mark byte in the run sets `marked`.
pub(crate) fn plain_run(text: &str, dispatch: &Dispatch, marked: &mut bool) -> Option<usize> {
    let len = rtrimmed_len(text);
    if len == 0 {
        return None;
    }
    (dispatch.next_stop(&text.as_bytes()[..len], 0, marked) == len).then_some(len)
}

// The parse-scoped arguments are all needed and read in one place;
// bundling them would trade a clear call for an args struct.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_inlines_into<'a>(
    session: &mut InlineSession,
    text: &str,
    source: &'a str,
    link_defs: &HashMap<String, LinkDef<'_>>,
    arena: &mut crate::arena::Arena<'a>,
    parent: crate::arena::NodeId,
    block_span: crate::span::Span,
    problems: &mut Vec<crate::problems::Problem>,
    extensions: Option<&[std::sync::Arc<dyn crate::extension::Extension>]>,
    dispatch: &Dispatch,
    span_map: crate::parser::SpanMap<'_>,
    spare: Option<crate::arena::NodeId>,
) -> bool {
    // The paragraph's text loses trailing whitespace.
    let text = &text[..rtrimmed_len(text)];
    let mut parser = Parser::begin(session, text, link_defs, extensions, dispatch, block_span);
    parser.run();
    problems.append(&mut parser.problems);
    // Move the surviving cells straight into the arena: no intermediate
    // node tree, no second copy of the text. Cells' byte ranges map back
    // to source offsets through the text's span map.
    attach_pool(
        &parser.pool,
        &mut parser.links,
        &parser.owned,
        &mut parser.exts,
        parser.head,
        parser.nested,
        text,
        source,
        arena,
        parent,
        spare,
        span_map,
        &mut session.attach,
        &mut session.made,
    );
    let marked = parser.marked;
    parser.give_back(session);
    #[cfg(debug_assertions)]
    if dispatch.marking && !marked {
        dispatch.assert_unmarked(arena, parent);
    }
    marked
}

/// What the one-call HTML path writes a leaf block's inline content
/// into, construct by construct in document order (decision 0088). An
/// image's description comes between [`image_open`](Self::image_open)
/// and [`image_close`](Self::image_close) as alt text: its text and
/// inline HTML through [`text`](Self::text), its code spans through
/// [`alt_code`](Self::alt_code), each break as
/// [`alt_space`](Self::alt_space), and the content of every container
/// in it.
pub(crate) trait InlineSink {
    /// Literal text.
    fn text(&mut self, text: &str);
    /// A code span's raw content; the sink normalizes it.
    fn code(&mut self, text: &str);
    /// Raw inline HTML.
    fn html(&mut self, raw: &str);
    fn soft_break(&mut self);
    fn hard_break(&mut self);
    fn emph_open(&mut self);
    fn emph_close(&mut self);
    fn strong_open(&mut self);
    fn strong_close(&mut self);
    fn link_open(&mut self, link: &crate::node::LinkData<'_>);
    fn link_close(&mut self);
    fn image_open(&mut self, link: &crate::node::LinkData<'_>);
    /// A code span's raw content in an image's description.
    fn alt_code(&mut self, text: &str);
    /// A break in an image's description.
    fn alt_space(&mut self);
    fn image_close(&mut self, link: &crate::node::LinkData<'_>);
}

/// One step the pool walk has put off: where a container's list goes on
/// once its content is done, and what closes the container.
pub(crate) enum Walk {
    Resume(Option<u32>),
    EmphClose,
    StrongClose,
    LinkClose,
    ImageClose(u32),
}

/// Parses one leaf block's inline content and writes it into `sink`,
/// without building tree nodes: the one-call HTML path (decision 0088).
/// The sink gets what the attached tree gives the renderer, in the same
/// order; text the tree would join into one node comes in its pieces,
/// which escape to the same HTML. The extensions' hooks run as in a
/// parse; a leaf they could make nodes of their own in never comes here
/// (decision 0089).
pub(crate) fn render_inlines(
    session: &mut InlineSession,
    text: &str,
    link_defs: &HashMap<String, LinkDef<'_>>,
    extensions: Option<&[std::sync::Arc<dyn crate::extension::Extension>]>,
    dispatch: &Dispatch,
    sink: &mut impl InlineSink,
) {
    let text = &text[..rtrimmed_len(text)];
    let mut parser = Parser::begin(
        session,
        text,
        link_defs,
        extensions,
        dispatch,
        crate::span::Span::default(),
    );
    parser.run();
    walk_pool(
        &parser.pool,
        &parser.links,
        &parser.owned,
        parser.head,
        &mut session.walk,
        sink,
    );
    parser.give_back(session);
}

/// Writes the alive cells from `head` on into `sink`, as
/// [`render_inlines`] describes. The walk keeps its own stack, so a
/// 10,000-deep emphasis tree cannot overflow the call stack. Dead cells
/// are skipped with their content, and an escaped character's wrapper
/// gives its content in its place, as the attach walk does.
fn walk_pool(
    pool: &[Cell<'_>],
    links: &[crate::node::LinkData<'_>],
    owned: &str,
    head: Option<u32>,
    stack: &mut Vec<Walk>,
    sink: &mut impl InlineSink,
) {
    stack.clear();
    // How many images the walk is inside: their content is alt text.
    let mut images = 0usize;
    let mut next = head;
    loop {
        let Some(id) = next else {
            match stack.pop() {
                None => return,
                Some(Walk::Resume(at)) => next = at,
                Some(Walk::EmphClose) => sink.emph_close(),
                Some(Walk::StrongClose) => sink.strong_close(),
                Some(Walk::LinkClose) => sink.link_close(),
                Some(Walk::ImageClose(index)) => {
                    images -= 1;
                    sink.image_close(&links[index as usize]);
                }
            }
            continue;
        };
        let cell = &pool[id as usize];
        next = cell.next;
        if !cell.alive {
            continue;
        }
        let close = match cell.kind {
            Kind::Text(text) => {
                sink.text(text.get(owned));
                continue;
            }
            Kind::Code(text) if images > 0 => {
                sink.alt_code(text.get(owned));
                continue;
            }
            Kind::Code(text) => {
                sink.code(text.get(owned));
                continue;
            }
            Kind::Html(text) if images > 0 => {
                sink.text(text.get(owned));
                continue;
            }
            Kind::Html(text) => {
                sink.html(text.get(owned));
                continue;
            }
            Kind::SoftBreak | Kind::HardBreak if images > 0 => {
                sink.alt_space();
                continue;
            }
            Kind::SoftBreak => {
                sink.soft_break();
                continue;
            }
            Kind::HardBreak => {
                sink.hard_break();
                continue;
            }
            // In alt text a container gives only its content; so does
            // an escaped character's wrapper anywhere.
            _ if images > 0 => None,
            Kind::Escaped => None,
            Kind::Emph => {
                sink.emph_open();
                Some(Walk::EmphClose)
            }
            Kind::Strong => {
                sink.strong_open();
                Some(Walk::StrongClose)
            }
            Kind::Link(index) => {
                let link = &links[index as usize];
                if link.image {
                    images += 1;
                    sink.image_open(link);
                    Some(Walk::ImageClose(index))
                } else {
                    sink.link_open(link);
                    Some(Walk::LinkClose)
                }
            }
            // An extension that makes nodes of its own sends every leaf
            // holding one of its trigger bytes through the tree.
            Kind::Ext(_) => {
                debug_assert!(false, "an extension node in a scanned leaf");
                None
            }
        };
        stack.push(Walk::Resume(next));
        if let Some(close) = close {
            stack.push(close);
        }
        next = cell.first_child;
    }
}

/// The dispatch tables of a parse with no extensions: the core's
/// special characters and the UTF-8 continuation bytes, fixed at
/// compile time.
pub(crate) const PLAIN_DISPATCH: Dispatch = Dispatch {
    triggers: Vec::new(),
    follows: Vec::new(),
    stops: SPECIAL_CHARS,
    #[cfg(feature = "simd")]
    stop_set: zmark_simd::ByteSet::new(&SPECIAL_CHARS),
    guarded: [false; 256],
    walk_through: CONTINUATION_BYTES,
    next_byte: [0; 256],
    marks: [false; 256],
    marking: false,
};

/// What the registered extensions add to the inline scan, the same for
/// every leaf block of a parse, so a session builds it once.
pub(crate) struct Dispatch {
    /// `(trigger byte, extension index)` pairs, in registration order;
    /// empty on the plain path. Only ASCII bytes trigger: a byte of a
    /// multi-byte character is not a character of its own, and a
    /// delimiter run scanned from one would end inside the character.
    triggers: Vec<(u8, usize)>,
    /// For each entry of `triggers`, the bytes that must follow the
    /// trigger byte for the hook to be called (see
    /// `Extension::inline_trigger_follow`); empty for a trigger that
    /// fires at every occurrence.
    follows: Vec<Box<[u8]>>,
    /// The bytes a text run stops at: the core's special characters
    /// and every trigger byte, so the triggers' hooks can fire.
    stops: [bool; 256],
    /// `stops` with the tables a vector search reads (decision 0087).
    #[cfg(feature = "simd")]
    stop_set: zmark_simd::ByteSet,
    /// The stop bytes that stop a text run only where one of their
    /// triggers' follow bytes come next: a trigger byte that is not one
    /// of the core's special characters and whose every hook declared
    /// follow bytes.
    guarded: [bool; 256],
    /// The bytes the flanking walk steps over: UTF-8 continuation bytes
    /// and the extensions' skip bytes (see
    /// `Extension::inline_skip_bytes`).
    walk_through: [bool; 256],
    /// For a guarded byte, the byte that must come right after it for
    /// any of its triggers to fire, when all of their follow bytes
    /// begin with the same one (the second `w` of `www.`); zero when
    /// they do not, and for a mark.
    next_byte: [u8; 256],
    /// The extensions' mark bytes (see `Extension::text_marks`), which
    /// are guarded stops no trigger fires at: a text run reads past
    /// them, noting that it did. All false unless `marking`.
    pub(crate) marks: [bool; 256],
    /// Whether the parse notes the leaf blocks whose text holds a mark
    /// byte: some extension declared marks, and every one is a byte the
    /// inline parser can note (decision 0086).
    pub(crate) marking: bool,
}

impl Dispatch {
    pub(crate) fn new(
        extensions: Option<&[std::sync::Arc<dyn crate::extension::Extension>]>,
    ) -> Self {
        let mut triggers = Vec::new();
        let mut follows: Vec<Box<[u8]>> = Vec::new();
        let mut stops = SPECIAL_CHARS;
        let mut guarded = [false; 256];
        let mut walk_through = CONTINUATION_BYTES;
        for (index, ext) in extensions.unwrap_or_default().iter().enumerate() {
            // The same byte from several extensions asks each hook in
            // registration order until one takes it.
            for &byte in ext.inline_triggers().iter().filter(|byte| byte.is_ascii()) {
                let follow = ext.inline_trigger_follow(byte);
                // A byte stays guarded while every hook on it declared
                // follow bytes; one that fires everywhere, on a byte
                // seen before or now, makes the byte a plain stop.
                let seen = stops[usize::from(byte)];
                guarded[usize::from(byte)] = !follow.is_empty()
                    && !SPECIAL_CHARS[usize::from(byte)]
                    && (!seen || guarded[usize::from(byte)]);
                triggers.push((byte, index));
                follows.push(follow.into());
                stops[usize::from(byte)] = true;
            }
            for &byte in ext
                .inline_skip_bytes()
                .iter()
                .filter(|byte| byte.is_ascii())
            {
                walk_through[usize::from(byte)] = true;
            }
        }
        // A mark is noted where a text run reads past it, so it must be
        // a byte that only a text run reads: not a special character,
        // which its own handler reads, nor a trigger, whose hook does.
        let mut marks = [false; 256];
        let mut noted = true;
        for ext in extensions.unwrap_or_default() {
            for &byte in ext.text_marks() {
                noted &= byte.is_ascii() && !stops[usize::from(byte)];
                marks[usize::from(byte)] = true;
            }
        }
        // A guarded byte's triggers all declared follow bytes; where they
        // agree on the first, a text run rules them out by that byte.
        let mut next_byte = [0u8; 256];
        for (byte, &guard) in guarded.iter().enumerate() {
            if !guard {
                continue;
            }
            let mut firsts = triggers
                .iter()
                .zip(&follows)
                .filter(|((trigger, _), _)| usize::from(*trigger) == byte)
                .map(|(_, follow)| follow.first().copied().unwrap_or(0));
            let first = firsts.next().unwrap_or(0);
            if firsts.all(|other| other == first) {
                next_byte[byte] = first;
            }
        }
        let marking = noted && marks.contains(&true);
        if marking {
            for (byte, &mark) in marks.iter().enumerate() {
                if mark {
                    stops[byte] = true;
                    guarded[byte] = true;
                }
            }
        } else {
            marks = [false; 256];
        }
        Dispatch {
            triggers,
            follows,
            #[cfg(feature = "simd")]
            stop_set: zmark_simd::ByteSet::new(&stops),
            stops,
            guarded,
            walk_through,
            next_byte,
            marks,
            marking,
        }
    }

    /// Whether the trigger in `slot` may fire at `at`: its follow
    /// bytes, when it declared any, come right after the trigger byte.
    #[inline]
    fn follows_at(&self, slot: usize, bytes: &[u8], at: usize) -> bool {
        let follow = &self.follows[slot];
        let rest = &bytes[at + 1..];
        // A few bytes, compared in place rather than through a call.
        follow.len() <= rest.len() && follow.iter().zip(rest).all(|(want, have)| want == have)
    }

    /// The position of the first byte at or after `from` that ends a
    /// text run: a stop byte, read past where it is guarded and none of
    /// its triggers' follow bytes come next. `bytes.len()` when the
    /// text runs to the end. A mark byte read past sets `marked`.
    #[inline(always)]
    fn next_stop(&self, bytes: &[u8], from: usize, marked: &mut bool) -> usize {
        let mut at = self.find_stop(bytes, from);
        while at < bytes.len() && self.guarded[usize::from(bytes[at])] {
            // Most guarded bytes are ruled out by the byte after them.
            let next = self.next_byte[usize::from(bytes[at])];
            if next == 0 || bytes.get(at + 1) == Some(&next) {
                match self.guarded_stop(bytes, at) {
                    GuardedStop::Stops => break,
                    GuardedStop::Text => {}
                    GuardedStop::Mark => *marked = true,
                }
            }
            at = self.find_stop(bytes, at + 1);
        }
        at
    }

    /// The position of the first stop byte at or after `from`, or
    /// `bytes.len()` when none is. With the `simd` feature, a text of
    /// sixteen bytes or more is searched sixteen bytes at a time
    /// (decision 0087).
    #[inline(always)]
    fn find_stop(&self, bytes: &[u8], from: usize) -> usize {
        #[cfg(feature = "simd")]
        if zmark_simd::VECTORS && bytes.len() >= 16 {
            return self.stop_set.find(bytes, from);
        }
        find_stop(bytes, from, &self.stops)
    }

    /// What the guarded byte at `at` is to a text run: a mark, a byte
    /// none of whose triggers may fire there, or a trigger that may.
    #[inline(never)]
    fn guarded_stop(&self, bytes: &[u8], at: usize) -> GuardedStop {
        let byte = bytes[at];
        if self.marks[usize::from(byte)] {
            GuardedStop::Mark
        } else if self
            .triggers
            .iter()
            .enumerate()
            .any(|(slot, &(trigger, _))| trigger == byte && self.follows_at(slot, bytes, at))
        {
            GuardedStop::Stops
        } else {
            GuardedStop::Text
        }
    }

    /// Whether `text` holds a mark byte.
    pub(crate) fn holds_mark(&self, text: &[u8]) -> bool {
        self.marking && text.iter().any(|&byte| self.marks[usize::from(byte)])
    }

    /// Checks that no text node under `leaf`, which the inline parser
    /// did not mark, holds a mark byte: the promise
    /// `TreeCtx::marked_leaves` makes, checked wherever debug
    /// assertions are on, as in every test run.
    #[cfg(debug_assertions)]
    pub(crate) fn assert_unmarked(
        &self,
        arena: &crate::arena::Arena<'_>,
        leaf: crate::arena::NodeId,
    ) {
        let mut stack = vec![leaf];
        while let Some(id) = stack.pop() {
            if let crate::node::Node::Text(text) = arena.kind(id) {
                assert!(
                    !self.holds_mark(text.as_bytes()),
                    "a leaf block the inline parser did not mark holds the text {text:?}"
                );
            }
            stack.extend_from_slice(arena.children(id));
        }
    }
}

/// What a guarded stop byte is to the text run that reaches it.
enum GuardedStop {
    /// A trigger that may fire here: the run ends.
    Stops,
    /// A trigger byte that cannot fire here: the run reads on.
    Text,
    /// A mark byte, which no trigger is on: the run reads on, and the
    /// block is marked.
    Mark,
}

/// One list the attach walk is part way through: the tree node its
/// cells go under, the next cell of the list, and where the nodes made
/// for the list begin on the walk's stack of made nodes.
pub(crate) struct AttachFrame {
    parent: crate::arena::NodeId,
    next: Option<u32>,
    base: usize,
    /// The container cell whose children the list holds; `None` for
    /// the leaf block's own list.
    cell: Option<u32>,
    /// The byte range the list's cells cover together, as far as the
    /// walk has come: `lo` past `hi` while it covers nothing. Kept only
    /// while the leaf holds containers (see [`AttachFrame::cover`]).
    lo: u32,
    hi: u32,
}

impl AttachFrame {
    fn new(
        parent: crate::arena::NodeId,
        next: Option<u32>,
        base: usize,
        cell: Option<u32>,
    ) -> Self {
        AttachFrame {
            parent,
            next,
            base,
            cell,
            lo: u32::MAX,
            hi: 0,
        }
    }

    /// Takes the range `[start, end)` of one of the list's cells into
    /// the range the list covers. A `(0, 0)` range means "never
    /// recorded", not "the text's first byte", and is left out.
    #[inline]
    fn cover(&mut self, start: u32, end: u32) {
        if start != 0 || end != 0 {
            self.lo = self.lo.min(start);
            self.hi = self.hi.max(end);
        }
    }
}

/// Whether `cell` goes on the stretch of plain text `before` is part
/// of: both are plain text, and `cell` starts where `before` ends. The
/// two then make one text node. What costs least and fails most often
/// is asked first.
#[inline]
fn joins(before: &Cell<'_>, cell: &Cell<'_>, input: &str, owned: &str) -> bool {
    matches!(cell.kind, Kind::Text(_))
        && matches!(before.kind, Kind::Text(_))
        && before.end == cell.start
        && is_plain(before, input, owned)
        && is_plain(cell, input, owned)
}

/// Whether a cell is plain text: a text cell that reads exactly as the
/// bytes of the inline text its range covers. Text an escape, a
/// character reference or an extension changed is not, and neither is a
/// cell whose range was never recorded. Most plain cells are slices of
/// the inline text, which where they point says without a look at
/// their bytes; the others are the one-byte marks the scan leaves as
/// text.
fn is_plain(cell: &Cell<'_>, input: &str, owned: &str) -> bool {
    let Kind::Text(text) = cell.kind else {
        return false;
    };
    let (start, end) = (cell.start as usize, cell.end as usize);
    start < end
        && text.len() == end - start
        && input.as_bytes().get(start..end).is_some_and(|bytes| {
            let text = text.get(owned);
            std::ptr::eq(bytes.as_ptr(), text.as_ptr()) || bytes == text.as_bytes()
        })
}

/// Moves the surviving pool cells into the arena as children of `parent`,
/// in document order, in one walk. The walk is iterative, with its own
/// stack, so a 10,000-deep emphasis tree cannot overflow the call
/// stack. Consumed cells become soft breaks; the pool is cleared
/// right after, so the placeholder is never observed.
///
/// Nodes are made parent first, left to right, so their ids run in
/// document order, and each records its parent as it is made. The ids
/// of a list's nodes wait on `made` until the list ends, and then go
/// into the arena as their parent's child list at once, in exactly its
/// length (decision 0090). `spare`, the leaf's emptied text node,
/// becomes the first node made instead of staying behind dead.
///
/// When the leaf holds containers (`nested`), each container's span
/// widens to cover its whole subtree as its list ends: nested emphasis
/// matches can share a delimiter run, so a child's matched range may
/// reach past its parent's own closer, and the union keeps every
/// container's span enclosing its content.
///
/// Text and inline HTML that read exactly as the source bytes their span
/// covers borrow those bytes instead of keeping their own copy, so a
/// tree's nodes own memory only where the text differs from its source
/// (decision 0068).
#[allow(clippy::too_many_arguments)]
fn attach_pool<'a, 'i>(
    pool: &[Cell<'i>],
    links: &mut [crate::node::LinkData<'_>],
    owned: &str,
    exts: &mut [Option<Box<crate::extension::ExtNode>>],
    head: Option<u32>,
    nested: bool,
    input: &'i str,
    source: &'a str,
    arena: &mut crate::arena::Arena<'a>,
    parent: crate::arena::NodeId,
    mut spare: Option<crate::arena::NodeId>,
    span_map: crate::parser::SpanMap<'_>,
    stack: &mut Vec<AttachFrame>,
    made: &mut Vec<crate::arena::NodeId>,
) {
    stack.clear();
    made.clear();
    stack.push(AttachFrame::new(parent, head, 0, None));
    // An escaped character's wrapper dissolves: the cells under it
    // take its place among its siblings, so nothing past the inline
    // phase ever sees the wrapper. While `under_escape` is set, the
    // top frame's `next` walks a wrapper's children, and `resume` is
    // where the wrapper's own list goes on.
    let mut under_escape: Option<Option<u32>> = None;
    while let Some(frame) = stack.last_mut() {
        let Some(cell_id) = frame.next else {
            if let Some(resume) = under_escape.take() {
                frame.next = resume;
                continue;
            }
            let (list, base, cell, lo, hi) =
                (frame.parent, frame.base, frame.cell, frame.lo, frame.hi);
            stack.pop();
            arena.fill_children(list, &made[base..]);
            made.truncate(base);
            if let (Some(cell), true) = (cell, nested) {
                let own = &pool[cell as usize];
                let (start, end) = (own.start.min(lo), own.end.max(hi));
                if (start, end) != (own.start, own.end) {
                    arena.set_new_span(list, span_map.map_span(start as usize, end as usize));
                }
                if let Some(up) = stack.last_mut() {
                    up.cover(start, end);
                }
            }
            continue;
        };
        let cell = &pool[cell_id as usize];
        frame.next = cell.next;
        if !cell.alive {
            continue;
        }
        let (start, mut end) = (cell.start as usize, cell.end as usize);
        // A run of plain text cells, each starting where the one before
        // it ends, is one stretch of the inline text and makes one text
        // node: the text between two constructs is not cut in pieces
        // at the marks inside it that began nothing.
        let mut joined = false;
        if under_escape.is_none() && matches!(cell.kind, Kind::Text(_)) {
            let mut last = cell;
            let mut ahead = frame.next;
            while let Some(next_id) = ahead {
                let next = &pool[next_id as usize];
                if next.alive {
                    if !joins(last, next, input, owned) {
                        break;
                    }
                    end = next.end as usize;
                    joined = true;
                    last = next;
                }
                ahead = next.next;
                frame.next = ahead;
            }
        }
        let first_child = cell.first_child;
        if matches!(cell.kind, Kind::Escaped) && under_escape.is_none() {
            if nested {
                // The wrapper's range, widened over its children's,
                // counts toward its list's as the wrapper would.
                let (mut lo, mut hi) = (cell.start, cell.end);
                let mut child = first_child;
                while let Some(current) = child {
                    let kid = &pool[current as usize];
                    if kid.alive && (kid.start != 0 || kid.end != 0) {
                        lo = lo.min(kid.start);
                        hi = hi.max(kid.end);
                    }
                    child = kid.next;
                }
                frame.cover(lo, hi);
            }
            under_escape = Some(frame.next);
            frame.next = first_child;
            continue;
        }
        let kind = if joined {
            Kind::Text(Txt::Slice(&input[start..end]))
        } else {
            cell.kind
        };
        let list = frame.parent;
        let span = span_map.map_span(start, end);
        let node = node_from_kind(kind, links, owned, exts, span, source, input, &span_map);
        let id = match spare.take() {
            Some(id) => {
                arena.remake_under(id, node, span, list);
                id
            }
            None => arena.alloc_under(node, span, list),
        };
        made.push(id);
        // A wrapper's children hold no cells of their own, and its
        // range already covers theirs.
        if under_escape.is_some() {
            continue;
        }
        match first_child {
            Some(_) => stack.push(AttachFrame::new(id, first_child, made.len(), Some(cell_id))),
            None if nested => frame.cover(start as u32, end as u32),
            None => {}
        }
    }
}

/// `text`, a string of a node that covers `span` of `source`, with the
/// lifetime of `source`: borrowed when it is a slice of `source`
/// already or equals the bytes `span` covers, copied otherwise. Most
/// strings are slices of the leaf's text, which is itself a slice of
/// the source: where they point says so, without a look at their
/// bytes.
#[inline(always)]
fn whole<'a>(text: &str, source: &'a str, span: crate::span::Span) -> Cow<'a, str> {
    if let Some(bytes) = within(text, source) {
        return Cow::Borrowed(bytes);
    }
    settled(text, source, span)
}

/// [`whole`] for a string that is not a slice of the source, out of
/// line so the common case stays small where it is inlined.
#[inline(never)]
fn settled<'a>(text: &str, source: &'a str, span: crate::span::Span) -> Cow<'a, str> {
    match source.get(span.start..span.end) {
        Some(bytes) if bytes == text => Cow::Borrowed(bytes),
        _ => Cow::Owned(text.to_owned()),
    }
}

/// A link's field with the lifetime of `source`. The field is a slice
/// of the source when the leaf's text is, and otherwise most often a
/// slice of the leaf's own copy of its lines: where it sits in that
/// copy says where to look for it in the source, so finding it is one
/// comparison and never a search. A field an extension made is looked
/// for only as the whole of the link's `span`.
fn found<'a>(
    text: Cow<'_, str>,
    source: &'a str,
    input: &str,
    span: crate::span::Span,
    span_map: &crate::parser::SpanMap<'_>,
) -> Cow<'a, str> {
    if text.is_empty() {
        return Cow::Borrowed("");
    }
    if let Some(bytes) = within(&text, source) {
        return Cow::Borrowed(bytes);
    }
    let placed = match within(&text, input) {
        Some(slice) => {
            let at = slice.as_ptr() as usize - input.as_ptr() as usize;
            let from = span_map.map_byte(at);
            from.checked_add(text.len())
                .and_then(|to| source.get(from..to))
        }
        None => source.get(span.start..span.end),
    };
    match placed {
        Some(bytes) if bytes == text => Cow::Borrowed(bytes),
        _ => Cow::Owned(text.into_owned()),
    }
}

/// The node of one pool cell, which covers `span` of `source`. A string
/// that reads as bytes of `source` borrows them instead of owning a
/// copy (decision 0068): text and inline HTML that are a slice of the
/// source already, or equal the bytes their span covers; a code span's
/// content likewise, or when it sits centered between the span's
/// backtick runs; a link's fields when they came from a definition
/// that borrows the source, or read as the source's bytes where the
/// leaf's text places them, or as the whole of the link's span.
#[inline]
#[allow(clippy::too_many_arguments)]
fn node_from_kind<'a>(
    kind: Kind<'_>,
    links: &mut [crate::node::LinkData<'_>],
    owned: &str,
    exts: &mut [Option<Box<crate::extension::ExtNode>>],
    span: crate::span::Span,
    source: &'a str,
    input: &str,
    span_map: &crate::parser::SpanMap<'_>,
) -> Node<'a> {
    match kind {
        Kind::Text(text) => Node::Text(whole(text.get(owned), source, span)),
        Kind::Code(text) => {
            if let Some(text) = text.slice() {
                if let Some(bytes) = within(text, source) {
                    return Node::CodeSpan(Cow::Borrowed(bytes));
                }
            }
            let text = text.get(owned);
            let centered = source.get(span.start..span.end).and_then(|bytes| {
                let pad = bytes.len().checked_sub(text.len())?;
                (pad % 2 == 0)
                    .then(|| bytes.get(pad / 2..pad / 2 + text.len()))
                    .flatten()
                    .filter(|middle| *middle == text)
            });
            Node::CodeSpan(match centered {
                Some(bytes) => Cow::Borrowed(bytes),
                None => Cow::Owned(text.to_owned()),
            })
        }
        Kind::Html(text) => Node::InlineHtml(whole(text.get(owned), source, span)),
        Kind::SoftBreak => Node::SoftBreak,
        Kind::HardBreak => Node::HardBreak,
        Kind::Emph => Node::Emphasis,
        Kind::Strong => Node::Strong,
        // Dissolved in `attach_pool` before this match; a stray one
        // would be a wrapper the walk skipped.
        Kind::Escaped => unreachable!("escaped wrapper survived to the arena"),
        Kind::Ext(index) => Node::Extension(
            exts[index as usize]
                .take()
                .expect("an extension cell attaches once"),
        ),
        Kind::Link(index) => {
            let link = std::mem::replace(
                &mut links[index as usize],
                crate::node::LinkData {
                    url: Cow::Borrowed(""),
                    title: None,
                    image: false,
                    reference: None,
                },
            );
            let found = |text| found(text, source, input, span, span_map);
            Node::Link(Box::new(crate::node::LinkData {
                url: found(link.url),
                title: link.title.map(found),
                image: link.image,
                reference: link.reference.map(|reference| crate::node::LinkRef {
                    label: found(reference.label),
                    kind: reference.kind,
                }),
            }))
        }
    }
}

/// The state an inline bracket hook drives. Private to the engine; the
/// public wrapper is `crate::extension::InlineBracketCtx`.
pub(crate) struct BracketInner<'p, 'defs, 'a, 'ext> {
    parser: &'p mut Parser<'defs, 'a, 'ext>,
    /// The text node holding the bracket's `[`.
    opener_node: u32,
    /// The input position of the bracket's start.
    opener_position: usize,
    /// The group's text content, built on first use: `None` is not yet
    /// built, `Some(None)` is a group with a non-text node inside,
    /// `Some(Some)` is the built text.
    content: Option<Option<String>>,
    /// Set by a claim: the kind and attributes of the node that
    /// replaces the group.
    claimed: Option<BracketClaim>,
}

/// A bracket claim: the node's kind, its attributes, and the content
/// bytes a decision keeps as the node's inline children — `None`
/// discards the content, the footnote marker's shape.
type BracketClaim = (
    crate::extension::Name,
    Vec<(crate::extension::Name, crate::extension::AttrValue)>,
    Option<usize>,
);

impl<'p, 'defs, 'a, 'ext> BracketInner<'p, 'defs, 'a, 'ext> {
    /// The group's first content node's text, if any.
    fn first_text(&self) -> Option<&str> {
        let next = self.parser.pool[self.opener_node as usize].next?;
        match self.parser.pool[next as usize].kind {
            crate::inline::Kind::Text(t) | crate::inline::Kind::Html(t) => {
                Some(t.get(&self.parser.owned))
            }
            _ => None,
        }
    }

    /// Builds the group's text content when it is not built yet: `None`
    /// when a non-text node sits inside the brackets, or when the text
    /// has offered as much as it may (see [`BRACKET_OFFERS`]).
    fn build_content(&mut self) {
        if self.content.is_some() {
            return;
        }
        // Paid for before the walk, which costs as much as the copy.
        let size = self.parser.pos.saturating_sub(self.opener_position);
        let Some(left) = self.parser.bracket_budget.checked_sub(size) else {
            self.content = Some(None);
            return;
        };
        self.parser.bracket_budget = left;
        let mut text = String::new();
        let mut ok = true;
        let mut id = self.parser.pool[self.opener_node as usize].next;
        while let Some(cur) = id {
            match self.parser.pool[cur as usize].kind {
                crate::inline::Kind::Text(t) | crate::inline::Kind::Html(t) => {
                    text.push_str(t.get(&self.parser.owned));
                }
                _ => {
                    ok = false;
                    break;
                }
            }
            id = self.parser.pool[cur as usize].next;
        }
        self.content = Some(ok.then_some(text));
    }
}

impl<'p, 'defs, 'a, 'ext> crate::extension::InlineBracketCtx<'p, 'defs, 'a, 'ext> {
    /// Whether the `[`…`]` group's text content starts with `prefix`.
    /// This reads only the group's first node, so a hook that checks it
    /// before building the content stays cheap on bracket-heavy input.
    pub fn content_starts_with(&mut self, prefix: &[u8]) -> bool {
        self.inner
            .first_text()
            .is_some_and(|t| t.as_bytes().starts_with(prefix))
    }

    /// The `[`…`]` group's text content: every Text and inline HTML
    /// node between the brackets, concatenated, already entity-decoded
    /// where the inline phase decoded it. `None` when a code span,
    /// emphasis, break or other non-text node sits inside the brackets,
    /// or when groups nest so deep that a block's hooks have been offered
    /// its text many times over (sixteen, and 4 KiB more), which keeps a
    /// run of brackets from costing its length at every level.
    /// Build this only after [`content_starts_with`](Self::content_starts_with)
    /// passed, so bracket-heavy input stays linear.
    pub fn content(&mut self) -> Option<&str> {
        self.inner.build_content();
        self.inner.content.as_ref().and_then(|c| c.as_deref())
    }

    /// The input position of the bracket's opening `[`.
    #[must_use]
    pub fn opener_position(&self) -> usize {
        self.inner.opener_position
    }

    /// Claims the whole `[`…`]` group — the opening bracket, its
    /// content nodes and the closing bracket — as one inline node of
    /// `kind` with `attrs`, discarding the content: the marker-node
    /// shape the footnote reference uses, where the label lives in the
    /// extension's own state, not in the tree.
    pub fn claim(
        &mut self,
        kind: impl Into<crate::extension::Name>,
        attrs: Vec<(crate::extension::Name, crate::extension::AttrValue)>,
    ) {
        if self.inner.claimed.is_none() {
            self.inner.claimed = Some((kind.into(), attrs, None));
        }
    }

    /// Claims the `[`…`]` group as one inline node of `kind` with
    /// `attrs`, keeping the group's content: the content's bytes up to
    /// `end` become the node's inline children (the whole content when
    /// `end` reaches past it); bytes from `end` on stay literal text
    /// after the node. The world's `inline-bracket` node decision
    /// carries this `end`.
    pub fn claim_with_content(
        &mut self,
        kind: impl Into<crate::extension::Name>,
        attrs: Vec<(crate::extension::Name, crate::extension::AttrValue)>,
        end: usize,
    ) {
        if self.inner.claimed.is_none() {
            self.inner.claimed = Some((kind.into(), attrs, Some(end)));
        }
    }
}

/// The state an inline trigger hook drives. Private to the engine; the
/// public wrapper is `crate::extension::InlineTriggerCtx`.
pub(crate) struct TriggerInner<'p, 'defs, 'a, 'ext> {
    /// The byte the hook was called for.
    byte: u8,
    /// The run `scan_run` created but `push_delim` has not consumed.
    pending: Option<(u32, usize)>,
    parser: &'p mut Parser<'defs, 'a, 'ext>,
}

impl<'p, 'defs, 'a, 'ext> crate::extension::InlineTriggerCtx<'p, 'defs, 'a, 'ext> {
    /// The trigger byte the hook was called for.
    #[must_use]
    pub fn byte(&self) -> u8 {
        self.inner.byte
    }

    /// The cursor's position in the inline subject, in bytes.
    #[must_use]
    pub fn position(&self) -> usize {
        self.inner.parser.pos
    }

    /// Scans a delimiter run of the trigger byte at the cursor: the
    /// run's characters are consumed and their text node is pushed,
    /// exactly as the emphasis machinery scans `*` and `_` runs,
    /// including the flanking rules. The run stays pending;
    /// [`push_delim`](crate::extension::InlineTriggerCtx::push_delim)
    /// decides whether it joins the delimiter stack.
    ///
    /// Where the hook has already consumed the trigger byte, there is
    /// no run: its length is zero and it neither opens nor closes.
    pub fn scan_run(&mut self) -> crate::extension::Run {
        if !self.at_trigger() {
            return self.empty_run();
        }
        let (length, can_open, can_close) = self.inner.parser.scan_delims(self.inner.byte);
        let text = Txt::Slice(
            &self.inner.parser.input[self.inner.parser.pos - length..self.inner.parser.pos],
        );
        let node = self.inner.parser.push_spanned(
            Kind::Text(text),
            self.inner.parser.pos - length,
            self.inner.parser.pos,
        );
        self.inner.pending = Some((node, self.inner.parser.pos));
        crate::extension::Run {
            length,
            can_open,
            can_close,
        }
    }

    /// Scans exactly one byte, the trigger byte, as a delimiter run of
    /// length one: the byte is consumed, its text node is pushed, and
    /// the flanking rules are applied to it alone, the way the
    /// reference scans a quote. The run stays pending, as after
    /// [`scan_run`](crate::extension::InlineTriggerCtx::scan_run), and
    /// is empty where a run would be.
    pub fn scan_one(&mut self) -> crate::extension::Run {
        if !self.at_trigger() {
            return self.empty_run();
        }
        let (can_open, can_close) = self.inner.parser.scan_one_delim();
        let end = self.inner.parser.pos;
        let text = Txt::Slice(&self.inner.parser.input[end - 1..end]);
        let node = self
            .inner
            .parser
            .push_spanned(Kind::Text(text), end - 1, end);
        self.inner.pending = Some((node, end));
        crate::extension::Run {
            length: 1,
            can_open,
            can_close,
        }
    }

    /// Whether the byte at the cursor is still the trigger byte.
    fn at_trigger(&self) -> bool {
        let parser = &*self.inner.parser;
        parser.bytes.get(parser.pos) == Some(&self.inner.byte)
    }

    /// The pending run of a scan that finds none.
    fn empty_run(&mut self) -> crate::extension::Run {
        let parser = &mut *self.inner.parser;
        let at = parser.pos;
        let node = parser.push_spanned(Kind::Text(Txt::Slice("")), at, at);
        self.inner.pending = Some((node, at));
        crate::extension::Run {
            length: 0,
            can_open: false,
            can_close: false,
        }
    }

    /// Turns the pending one-byte run from
    /// [`scan_one`](crate::extension::InlineTriggerCtx::scan_one) into
    /// a quote: its text becomes `unmatched`, and when the run may open
    /// or close it joins the delimiter stack. A later quote of the same
    /// byte that closes against it turns the opener's text into `open`
    /// and its own into `close`; the content between them is left
    /// where it is, so emphasis may cross a quote pair, as in the
    /// reference's smart punctuation. A closing quote that finds no
    /// opener takes `close` anyway.
    ///
    /// # Panics
    ///
    /// Panics when no run is pending.
    pub fn push_quote(
        &mut self,
        run: &crate::extension::Run,
        open: &'static str,
        close: &'static str,
        unmatched: &'static str,
    ) {
        let Some((node, position)) = self.inner.pending.take() else {
            panic!("push_quote without a pending scan_one");
        };
        let dispatch = self.inner.parser.dispatch;
        self.inner.parser.marked |= [open, close, unmatched]
            .iter()
            .any(|text| dispatch.holds_mark(text.as_bytes()));
        self.inner.parser.pool[node as usize].kind = Kind::Text(Txt::Slice(unmatched));
        if run.can_open || run.can_close {
            self.inner.parser.delims.push(DelimCell {
                alive: true,
                ch: self.inner.byte,
                can_open: run.can_open,
                can_close: run.can_close,
                length: 1,
                position,
                node,
                ext_kind: None,
                quote: Some((open, close)),
                prev: None,
                next: None,
            });
        }
    }

    /// Consumes the next `take` bytes from the cursor and emits a text
    /// node holding `text` in their place, spanning the consumed bytes:
    /// a replacement such as a dash for a run of hyphens. A count that
    /// ends inside a character runs on to that character's end, and one
    /// past the subject stops at its end.
    pub fn emit_text(&mut self, take: usize, text: String) {
        let start = self.inner.parser.pos;
        let end = self.inner.parser.char_end(start.saturating_add(take));
        self.inner.parser.pos = end;
        self.inner.parser.marked |= self.inner.parser.dispatch.holds_mark(text.as_bytes());
        let text = keep_owned(&mut self.inner.parser.owned, &text);
        self.inner.parser.push_spanned(Kind::Text(text), start, end);
    }

    /// Consumes the next `take` bytes from the cursor (at least the
    /// trigger byte) and emits an extension node of `kind` with
    /// `attrs` in their place, spanning the consumed bytes: a whole
    /// span such as a tag (`#name`) or a placeholder (`{{name}}`)
    /// claimed as one node. The node has no children; whatever the
    /// span holds travels in its attributes. `kind` must be one the
    /// extension declared. The count is kept to character boundaries
    /// and the subject as [`emit_text`](Self::emit_text)'s is.
    pub fn emit_node(
        &mut self,
        take: usize,
        kind: impl Into<crate::extension::Name>,
        attrs: Vec<(crate::extension::Name, crate::extension::AttrValue)>,
    ) {
        let start = self.inner.parser.pos;
        let end = self
            .inner
            .parser
            .char_end(start.saturating_add(take.max(1)));
        self.inner.parser.pos = end;
        let ext = self.inner.parser.keep_ext(crate::extension::ExtNode {
            kind: kind.into(),
            attrs,
        });
        self.inner.parser.push_spanned(Kind::Ext(ext), start, end);
    }

    /// Opens a bracket whose content becomes the children of one
    /// inline node of `kind`: the `take` bytes at the cursor are its
    /// marker and must end with `[` (such as `^[` for an inline note).
    /// The content is parsed as Markdown, across line breaks within
    /// the paragraph, with links, code, emphasis and other brackets
    /// inside; the matching `]` closes it, with no link looked for
    /// after it. A marker never closed stays literal text, as an
    /// unclosed `[` does. Returns `false`, consuming nothing, when the
    /// marker does not end with `[` or runs past the subject.
    pub fn open_bracket(
        &mut self,
        take: usize,
        kind: impl Into<crate::extension::Name>,
        attrs: Vec<(crate::extension::Name, crate::extension::AttrValue)>,
    ) -> bool {
        let parser = &mut *self.inner.parser;
        let start = parser.pos;
        let Some(end) = start.checked_add(take) else {
            return false;
        };
        if take == 0 || end > parser.bytes.len() || parser.bytes[end - 1] != b'[' {
            return false;
        }
        if !parser.input.is_char_boundary(start) {
            return false;
        }
        let node = parser.push_spanned(
            Kind::Text(Txt::Slice(&parser.input[start..end])),
            start,
            end,
        );
        parser.pos = end;
        if let Some(last) = parser.brackets.last_mut() {
            last.bracket_after = true;
        }
        parser.brackets.push(Bracket {
            image: false,
            node,
            bang: None,
            position: end,
            bracket_after: false,
            rescued: false,
            linkish: parser.brackets.last().is_some_and(|b| b.linkish),
            ext: Some(Box::new(ExtBracket {
                kind: kind.into(),
                attrs,
                marker: take,
            })),
        });
        true
    }

    /// Finds a literal span opened at the cursor: a run of `open`
    /// trigger bytes, then content the parser does not read as
    /// Markdown, then a closing run of exactly `open` trigger bytes,
    /// anywhere in the rest of the subject (a span may cross line
    /// breaks within its paragraph). This is the shape of a code span,
    /// for syntax such as `$…$` math whose content is source text.
    ///
    /// With `escapes`, a backslash makes the byte after it content, so
    /// `\$` does not close. With `space_guard`, a run right after a
    /// space, tab or line ending does not close. Nothing is consumed;
    /// the hook claims the span with [`emit_node`](Self::emit_node)
    /// (`span.len`) or leaves it. Runs longer than 32 bytes never
    /// open. A scan that finds no closer is remembered for the rest of
    /// the subject, so a paragraph full of unclosed openers stays
    /// linear.
    #[must_use]
    pub fn literal_span(
        &mut self,
        open: usize,
        escapes: bool,
        space_guard: bool,
    ) -> Option<crate::extension::LiteralSpan<'a>> {
        let parser = &mut *self.inner.parser;
        let byte = self.inner.byte;
        let start = parser.pos;
        let bytes = parser.bytes;
        if open == 0
            || open > MAX_LITERAL_RUN
            || bytes
                .get(start..start + open)
                .is_none_or(|run| run.iter().any(|&b| b != byte))
        {
            return None;
        }
        let key = (u32::from(byte) << 16)
            | ((open as u32) << 2)
            | (u32::from(escapes) << 1)
            | u32::from(space_guard);
        if parser
            .literal_failed
            .iter()
            .any(|&(k, from)| k == key && from <= start)
        {
            return None;
        }
        let content_start = start + open;
        let mut at = content_start;
        while at < bytes.len() {
            let b = bytes[at];
            if escapes && b == b'\\' {
                at += 2;
                continue;
            }
            if b != byte {
                at += 1;
                continue;
            }
            let run_start = at;
            while bytes.get(at) == Some(&byte) {
                at += 1;
            }
            let guarded =
                space_guard && matches!(bytes[run_start - 1], b' ' | b'\t' | b'\n' | b'\r');
            if at - run_start == open && run_start > content_start && !guarded {
                return Some(crate::extension::LiteralSpan {
                    content: &parser.input[content_start..run_start],
                    len: at - start,
                });
            }
        }
        match parser.literal_failed.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = entry.1.min(start),
            None => parser.literal_failed.push((key, start)),
        }
        None
    }

    /// Puts the pending run from
    /// [`scan_run`](crate::extension::InlineTriggerCtx::scan_run) on
    /// the delimiter stack, tagged with `kind`. When a later run of the
    /// same byte and the same kind closes against it, the content
    /// between the two runs is wrapped in an extension node of `kind`.
    ///
    /// # Panics
    ///
    /// Panics when no run was scanned, or when `scan_run` was followed
    /// by another `scan_run` without an intervening `push_delim`.
    pub fn push_delim(
        &mut self,
        run: &crate::extension::Run,
        kind: impl Into<crate::extension::Name>,
    ) {
        let Some((node, position)) = self.inner.pending.take() else {
            panic!("push_delim without a pending scan_run");
        };
        self.inner.parser.delims.push(DelimCell {
            alive: true,
            ch: self.inner.byte,
            can_open: run.can_open,
            can_close: run.can_close,
            length: run.length,
            position,
            node,
            ext_kind: Some(kind.into()),
            quote: None,
            prev: None,
            next: None,
        });
    }

    /// The subject's bytes from the trigger position to the end of the
    /// current line, as the reference scanners work on them: a match
    /// extends past ordinary bytes to a line end, not to the next
    /// special character.
    #[must_use]
    pub fn rest_of_line(&self) -> &'a [u8] {
        self.inner.rest_of_line()
    }

    /// Whether a line break follows [`rest_of_line`](Self::rest_of_line)
    /// in the subject, so the subject goes on past the current line.
    /// The reference's matchers see the whole subject; a scan whose
    /// bound is the subject's end, not the line's, needs to know.
    #[must_use]
    pub fn line_break_follows(&self) -> bool {
        self.inner.parser.pos + self.inner.rest_of_line().len() < self.inner.parser.bytes.len()
    }

    /// The subject's bytes from the start of the current line to the
    /// cursor, as the reference's chunk view lets a matcher rewind
    /// before the trigger byte: a newline or carriage return bounds
    /// the view on the left, the cursor bounds it on the right.
    #[must_use]
    pub fn line_prefix(&self) -> &'a [u8] {
        self.inner.line_prefix()
    }

    /// The whole current line, [`line_prefix`](Self::line_prefix) and
    /// [`rest_of_line`](Self::rest_of_line) together, as one borrowed
    /// string, with the cursor's byte offset in it and a serial that
    /// tells the lines of one parse apart. Every trigger on one line
    /// sees the same text and serial, so a host that converts the line
    /// into its own string type can do it once per line, which keeps a
    /// long line full of triggers linear.
    #[must_use]
    pub fn line(&self) -> crate::extension::TriggerLine<'a> {
        let parser = &*self.inner.parser;
        let at = parser.pos;
        let breaks = parser.line_breaks();
        let index = breaks.partition_point(|&brk| brk < at);
        let start = match index {
            0 => 0,
            index => breaks[index - 1] + 1,
        };
        let end = breaks.get(index).copied().unwrap_or(parser.bytes.len());
        crate::extension::TriggerLine {
            text: &parser.input[start..end],
            column: at - start,
            serial: (parser.memo_gen << 32) | (index as u64 & 0xffff_ffff),
        }
    }

    /// The byte before the cursor, when there is one.
    #[must_use]
    pub fn preceding(&self) -> Option<u8> {
        self.inner.preceding()
    }

    /// Whether an open link or image bracket encloses the position.
    /// Matches never fire inside brackets, so a bare URL in unresolved
    /// or resolved link syntax stays literal. A bracket an extension
    /// opened (`open_bracket`) does not count on its own.
    #[must_use]
    pub fn in_bracket(&self) -> bool {
        self.inner.in_bracket()
    }

    /// Whether the innermost open bracket is one an extension opened
    /// (`open_bracket`). Its `]` will close it, so a match that could
    /// run over a `]`, such as a bare URL, stops before an unbalanced
    /// one.
    #[must_use]
    pub fn in_extension_bracket(&self) -> bool {
        self.inner
            .parser
            .brackets
            .last()
            .is_some_and(|bracket| bracket.ext.is_some())
    }

    /// Unwrites `n` bytes of trailing text: walks back over the text
    /// cells before the cursor shortening them, as the reference's
    /// node_unput does for an extended URL autolink's scheme. Stops at
    /// a non-text cell, at a delimiter run or a bracket that may still
    /// match, or at the list's start. A count that ends inside a
    /// character unwrites the whole character.
    pub fn unput(&mut self, n: usize) {
        self.inner.unput(n);
    }

    /// Emits a link whose text is the source bytes from `rewind` bytes
    /// before the cursor through `take` bytes after it, consuming that
    /// span. The `rewind` bytes must be trailing text, unwritten first
    /// as by [`unput`](Self::unput); the link's destination is `url`.
    /// A link's children are its text, so emphasis runs inside the span
    /// never pair, exactly as the reference's inline autolinks swallow
    /// the characters they match. The link starts where the unwriting
    /// stopped, and `take` is kept to character boundaries and the
    /// subject as [`emit_text`](Self::emit_text)'s count is.
    pub fn emit_link(&mut self, rewind: usize, take: usize, url: String) {
        self.inner.emit_link(rewind, take, url);
    }
}

impl<'p, 'defs, 'a, 'ext> TriggerInner<'p, 'defs, 'a, 'ext> {
    /// The subject's bytes from the cursor to the end of the current
    /// line: a newline or carriage return bounds the view, as the
    /// reference's NUL-terminated per-line buffers do.
    fn rest_of_line(&self) -> &'a [u8] {
        let start = self.parser.pos;
        let bytes = self.parser.bytes;
        let breaks = self.parser.line_breaks();
        let end = breaks
            .get(breaks.partition_point(|&at| at < start))
            .copied()
            .unwrap_or(bytes.len());
        &bytes[start..end]
    }

    /// The byte before the cursor, when there is one.
    fn preceding(&self) -> Option<u8> {
        self.parser
            .bytes
            .get(self.parser.pos.checked_sub(1)?)
            .copied()
    }

    /// The subject's bytes from the start of the current line to the
    /// cursor: the mirror of `rest_of_line` on the left, for matchers
    /// that rewind before the trigger byte, as the scheme autolink's
    /// `cmark_chunk_strchr` does over the reference's chunk.
    fn line_prefix(&self) -> &'a [u8] {
        let end = self.parser.pos;
        let bytes = self.parser.bytes;
        let breaks = self.parser.line_breaks();
        let start = match breaks.partition_point(|&at| at < end) {
            0 => 0,
            index => breaks[index - 1] + 1,
        };
        &bytes[start..end]
    }

    /// Whether any link or image bracket is open: the reference's
    /// in-bracket flags accumulate over the whole bracket stack, and
    /// both match kinds decline when either is set.
    fn in_bracket(&self) -> bool {
        self.parser.brackets.last().is_some_and(|b| b.linkish)
    }

    /// Unwrites `n` bytes of trailing text, walking back over text
    /// cells exactly as the reference's node_unput does, and returns
    /// how many it unwrote: fewer at a cell it stops at or the list's
    /// start, more when `n` ends inside a character, which goes whole.
    fn unput(&mut self, mut n: usize) -> usize {
        let mut unwritten = 0;
        let mut cursor = self.parser.tail;
        while n > 0 {
            let Some(id) = cursor else { break };
            let parser = &mut *self.parser;
            // The text of a delimiter run or a bracket that may still
            // match belongs to that match, which counts its bytes. The
            // walk meets the latest of each first.
            if parser.delims.last_node() == Some(id)
                || parser.brackets.last().map(|bracket| bracket.node) == Some(id)
            {
                break;
            }
            let cell = &mut parser.pool[id as usize];
            let Kind::Text(text) = cell.kind else {
                break;
            };
            if text.len() < n {
                n -= text.len();
                unwritten += text.len();
                cell.kind = Kind::Text(text.truncated(0));
                cell.end = cell.start;
                cursor = cell.prev;
            } else {
                let chars = text.get(&parser.owned);
                let mut keep = chars.len() - n;
                while !chars.is_char_boundary(keep) {
                    keep -= 1;
                }
                let gone = chars.len() - keep;
                cell.kind = Kind::Text(text.truncated(keep));
                // Text an extension emitted in place of a shorter span
                // has more bytes than the span to take them from.
                cell.end = cell.end.saturating_sub(gone as u32).max(cell.start);
                unwritten += gone;
                n = 0;
            }
        }
        unwritten
    }

    /// Emits a link around the span `[pos - rewind, pos + take)`,
    /// unwriting the rewind first and consuming the whole span.
    fn emit_link(&mut self, rewind: usize, take: usize, url: String) {
        let url = Cow::Owned(url);
        let mut rewind = if rewind > 0 { self.unput(rewind) } else { 0 };
        // Unwritten text is normally the source's bytes before the
        // cursor; after an escape or a character reference it is
        // shorter, so the start is kept to a boundary of the source.
        rewind = rewind.min(self.parser.pos);
        while !self.parser.input.is_char_boundary(self.parser.pos - rewind) {
            rewind += 1;
        }
        let take = self.parser.char_end(self.parser.pos.saturating_add(take)) - self.parser.pos;
        let text = Txt::Slice(&self.parser.input[self.parser.pos - rewind..self.parser.pos + take]);
        let kind = self.parser.link_kind(crate::node::LinkData {
            url,
            title: None,
            image: false,
            reference: None,
        });
        let link = self.parser.alloc(kind);
        let child = self.parser.alloc(Kind::Text(text));
        {
            let (start, end) = (
                (self.parser.pos - rewind) as u32,
                (self.parser.pos + take) as u32,
            );
            let lc = &mut self.parser.pool[link as usize];
            lc.start = start;
            lc.end = end;
            let cc = &mut self.parser.pool[child as usize];
            cc.start = start;
            cc.end = end;
        }
        self.parser.pool[link as usize].first_child = Some(child);
        self.parser.pool[link as usize].last_child = Some(child);
        self.parser.pool[child as usize].parent = Some(link);
        // Append the link to the open list after whatever precedes it.
        let id = link;
        self.parser.pool[id as usize].prev = self.parser.tail;
        if let Some(prev) = self.parser.tail {
            self.parser.pool[prev as usize].next = Some(id);
        } else {
            self.parser.head = Some(id);
        }
        self.parser.tail = Some(id);
        self.parser.pos += take;
    }
}

impl<'defs, 'a, 'ext> Parser<'defs, 'a, 'ext> {
    /// A parser for one leaf block's inline text, `text`, working in the
    /// buffers `session` kept from the leaf blocks before it.
    fn begin(
        session: &mut InlineSession,
        text: &'a str,
        link_defs: &'defs HashMap<String, LinkDef<'a>>,
        extensions: Option<&'ext [std::sync::Arc<dyn crate::extension::Extension>]>,
        dispatch: &'defs Dispatch,
        block_span: crate::span::Span,
    ) -> Self {
        let parser = Parser {
            input: text,
            bytes: text.as_bytes(),
            pos: 0,
            pool: {
                let mut pool = crate::session::reuse(std::mem::take(&mut session.pool));
                // About one cell for every eight bytes of text, so a
                // block's cells fit in one allocation rather than a
                // chain of doublings.
                pool.reserve(text.len() / 8 + 8);
                pool
            },
            links: crate::session::reuse(std::mem::take(&mut session.links)),
            owned: std::mem::take(&mut session.owned),
            exts: std::mem::take(&mut session.exts),
            nested: false,
            head: None,
            tail: None,
            delims: std::mem::take(&mut session.delims),
            brackets: std::mem::take(&mut session.brackets),
            no_link_openers: true,
            skip_comment: false,
            skip_cdata: false,
            skip_declaration: false,
            skip_pi: false,
            extensions,
            dispatch,
            backticks_memo: {
                // An entry keeps the generation's low bits only; when
                // they wrap, the entries of the generation they wrap
                // back to would read as this one's, so the memo starts
                // empty, as a fresh one reads.
                let mut memo = std::mem::take(&mut session.backticks_memo);
                if session.memo_gen.wrapping_add(1) & MEMO_GEN_MASK == 0 {
                    memo.clear();
                }
                memo
            },
            memo_gen: session.memo_gen.wrapping_add(1),
            scanned_for_backticks: false,
            link_defs,
            reference_budget: session.reference_budget,
            bracket_budget: text
                .len()
                .saturating_mul(BRACKET_OFFERS)
                .saturating_add(BRACKET_OFFER_FLOOR),
            reference_capped: false,
            label_scratch: std::mem::take(&mut session.label_scratch),
            block_span,
            problems: Vec::new(),
            rescue_position: None,
            line_breaks: std::cell::OnceCell::new(),
            literal_failed: Vec::new(),
            reference_memo: session.reference_memo,
            marked: false,
            transparent: (0, 0),
        };
        session.memo_gen = parser.memo_gen;
        parser
    }

    /// Gives the grown buffers back to the session, so the next leaf
    /// block reuses their capacity instead of allocating from scratch,
    /// with what is left of the reference budget.
    fn give_back(self, session: &mut InlineSession) {
        session.pool = crate::session::reuse(self.pool);
        session.links = crate::session::reuse(self.links);
        let mut owned = self.owned;
        owned.clear();
        session.owned = owned;
        let mut exts = self.exts;
        exts.clear();
        session.exts = exts;
        let mut delims = self.delims;
        delims.cells.clear();
        delims.last = None;
        session.delims = delims;
        let mut brackets = self.brackets;
        brackets.clear();
        session.brackets = brackets;
        session.backticks_memo = self.backticks_memo;
        session.reference_budget = self.reference_budget;
        session.reference_capped |= self.reference_capped;
        session.label_scratch = self.label_scratch;
    }

    /// `at` kept within the subject and moved forward to the end of
    /// the character it falls inside: where a byte count an extension
    /// gives from the cursor may end.
    fn char_end(&self, at: usize) -> usize {
        let mut at = at.min(self.input.len());
        while !self.input.is_char_boundary(at) {
            at += 1;
        }
        at
    }

    /// The subject's line-end positions, in order (see the field).
    fn line_breaks(&self) -> &[usize] {
        self.line_breaks.get_or_init(|| {
            self.bytes
                .iter()
                .enumerate()
                .filter(|(_, byte)| matches!(byte, b'\n' | b'\r'))
                .map(|(at, _)| at)
                .collect()
        })
    }

    /// The main scan loop.
    fn run(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\n' | b'\r' => self.handle_newline(),
                b'`' => self.handle_backticks(),
                b'\\' => self.handle_backslash(),
                b'&' => self.handle_entity(),
                b'<' => self.handle_pointy_brace(),
                b'*' | b'_' => self.handle_delim(self.bytes[self.pos]),
                b'[' => self.handle_open_bracket(),
                b'!' => {
                    if self.bytes.get(self.pos + 1) == Some(&b'[') {
                        // The image marker stays a text node of its own,
                        // as the reference keeps it: a footnote claim
                        // leaves it behind, a matched link removes it.
                        let bang =
                            self.push_spanned(Kind::Text(Txt::Slice("!")), self.pos, self.pos + 1);
                        self.pos += 1;
                        let id =
                            self.push_spanned(Kind::Text(Txt::Slice("[")), self.pos, self.pos + 1);
                        self.pos += 1;
                        self.push_bracket(true, id, Some(bang));
                    } else {
                        self.pos += 1;
                        self.push_spanned(Kind::Text(Txt::Slice("!")), self.pos - 1, self.pos);
                    }
                }
                b']' => self.handle_close_bracket(),
                _ => self.handle_text_or_trigger(),
            }
        }
        self.process_emphasis(0);
    }

    /// Either hands the cursor to the extensions whose trigger byte is
    /// here, or takes the byte as literal text. The hooks on the byte
    /// are asked in registration order until one takes it; a hook that
    /// leaves the cursor where it is took nothing, and the next is
    /// asked. The byte is literal text when none took it.
    fn handle_text_or_trigger(&mut self) {
        let byte = self.bytes[self.pos];
        // Most text starts with a byte that is neither a trigger nor a
        // mark, the only stops that reach here.
        if self.dispatch.stops[usize::from(byte)] && self.trigger_or_mark(byte) {
            return;
        }
        self.handle_text();
    }

    /// Whether a hook on the trigger `byte` at the cursor took it. A
    /// mark is never a trigger: the text run starts at it, and the
    /// block is marked, since the run reads on from the byte after its
    /// first.
    fn trigger_or_mark(&mut self, byte: u8) -> bool {
        let before = self.pos;
        let dispatch = self.dispatch;
        if dispatch.marks[usize::from(byte)] {
            self.marked = true;
        }
        for slot in 0..dispatch.triggers.len() {
            let (trigger, index) = dispatch.triggers[slot];
            // A trigger whose follow bytes are not here has nothing to
            // match: its hook would leave the cursor where it is.
            if trigger != byte || !dispatch.follows_at(slot, self.bytes, before) {
                continue;
            }
            let extensions = self.extensions.expect("triggers imply extensions");
            let mut ctx = crate::extension::InlineTriggerCtx {
                inner: TriggerInner {
                    byte,
                    pending: None,
                    parser: self,
                },
            };
            extensions[index].inline_trigger(&mut ctx);
            if self.pos != before {
                // What the hook consumed may be text now, in its own
                // node or a link's.
                if self.pos > before && dispatch.holds_mark(&self.bytes[before..self.pos]) {
                    self.marked = true;
                }
                return true;
            }
        }
        false
    }

    /// The kind of a link cell with these fields, which go to `links`.
    fn link_kind(&mut self, link: crate::node::LinkData<'a>) -> Kind<'a> {
        let index = self.links.len() as u32;
        self.links.push(link);
        Kind::Link(index)
    }

    /// Allocates a cell and appends it to the output list.
    fn push(&mut self, kind: Kind<'a>) -> u32 {
        let id = self.pool.len() as u32;
        self.pool.push(Cell {
            alive: true,
            kind,
            prev: self.tail,
            next: None,
            first_child: None,
            last_child: None,
            parent: None,
            start: 0,
            end: 0,
        });
        if let Some(prev) = self.tail {
            self.pool[prev as usize].next = Some(id);
        } else {
            self.head = Some(id);
        }
        self.tail = Some(id);
        id
    }

    /// Allocates a cell with its byte range in the inline text and
    /// appends it to the output list.
    fn push_spanned(&mut self, kind: Kind<'a>, start: usize, end: usize) -> u32 {
        let id = self.push(kind);
        let cell = &mut self.pool[id as usize];
        cell.start = start as u32;
        cell.end = end as u32;
        id
    }

    /// `text` as a cell's text: a borrowed string as it is, an owned
    /// one copied into `owned` (see [`Txt`]).
    fn keep(&mut self, text: Cow<'a, str>) -> Txt<'a> {
        match text {
            Cow::Borrowed(text) => Txt::Slice(text),
            Cow::Owned(text) => keep_owned(&mut self.owned, &text),
        }
    }

    /// Keeps an extension's node for a cell to name (see [`Kind::Ext`]).
    fn keep_ext(&mut self, node: crate::extension::ExtNode) -> u32 {
        let at = self.exts.len() as u32;
        self.exts.push(Some(Box::new(node)));
        at
    }

    /// Allocates a detached container cell (not in any list yet).
    fn alloc(&mut self, kind: Kind<'a>) -> u32 {
        self.nested = true;
        let id = self.pool.len() as u32;
        self.pool.push(Cell {
            alive: true,
            kind,
            prev: None,
            next: None,
            first_child: None,
            last_child: None,
            parent: None,
            start: 0,
            end: 0,
        });
        id
    }

    /// Inserts an allocated container before `at` in its list.
    fn insert_before(&mut self, id: u32, at: u32) {
        let prev = self.pool[at as usize].prev;
        self.pool[id as usize].prev = prev;
        self.pool[id as usize].next = Some(at);
        self.pool[at as usize].prev = Some(id);
        match prev {
            Some(p) => self.pool[p as usize].next = Some(id),
            None => {
                if self.head == Some(at) {
                    self.head = Some(id);
                }
            }
        }
    }

    /// Removes a cell from its list without freeing it. The container
    /// holding this cell has its child endpoints repaired through the
    /// cell's parent pointer, in constant time.
    fn unlink(&mut self, id: u32) {
        let (prev, next, parent) = {
            let cell = &self.pool[id as usize];
            (cell.prev, cell.next, cell.parent)
        };
        if let Some(p) = parent {
            let container = &mut self.pool[p as usize];
            if container.first_child == Some(id) {
                container.first_child = next;
            }
            if container.last_child == Some(id) {
                container.last_child = prev;
            }
        }
        if let Some(p) = prev {
            self.pool[p as usize].next = next;
        } else if self.head == Some(id) {
            self.head = next;
        }
        if let Some(n) = next {
            self.pool[n as usize].prev = prev;
        } else if self.tail == Some(id) {
            self.tail = prev;
        }
        let cell = &mut self.pool[id as usize];
        cell.prev = None;
        cell.next = None;
    }

    /// Marks a cell dead and drops it from its list. `unlink` already
    /// repaired any container that held it as a child endpoint.
    fn kill(&mut self, id: u32) {
        self.unlink(id);
        self.pool[id as usize].alive = false;
    }

    /// Removes every delimiter run opened after `position`, the way
    /// the reference parser cleans up when a bracket group is claimed:
    /// the runs inside the group never pair with anything after it.
    fn remove_delimiters_since(&mut self, position: usize) {
        let mut id = self.delims.last;
        while let Some(cur) = id {
            let (prev, cell_position) = {
                let cell = &self.delims.cells[cur as usize];
                (cell.prev, cell.position)
            };
            if cell_position <= position {
                break;
            }
            self.delims.remove(cur);
            id = prev;
        }
    }

    /// Pushes a bracket onto the bracket stack.
    fn push_bracket(&mut self, image: bool, node: u32, bang: Option<u32>) {
        if let Some(last) = self.brackets.last_mut() {
            last.bracket_after = true;
        }
        // A bracket opening exactly where a failed attempt rewound is
        // that attempt's own retry, not a second mistake: flag it and
        // consume the marker. Anything opening elsewhere clears it.
        // `self.pos` sits just past the `[` here, so the `[` right
        // after the rewind matches `rescue + 1`.
        let rescued = self.rescue_position.take() == Some(self.pos - 1);
        self.brackets.push(Bracket {
            image,
            node,
            bang,
            position: self.pos,
            bracket_after: false,
            rescued,
            ext: None,
            linkish: true,
        });
        if !image {
            self.no_link_openers = false;
        }
    }

    /// Scans plain text up to the next special character. The run
    /// reads on from the byte after its first, which the caller looked
    /// at: a mark there is noted already.
    fn handle_text(&mut self) {
        let start = self.pos;
        let end = self
            .dispatch
            .next_stop(self.bytes, start + 1, &mut self.marked);
        let mut text = &self.input[start..end];
        // A text run ending at a newline loses its trailing whitespace,
        // as the reference's newline handling does; the spec's whitespace
        // definition includes vertical tab and form feed.
        if end < self.bytes.len() && matches!(self.bytes[end], b'\n' | b'\r') {
            text = text.trim_end_matches([' ', '\t', '\x0B', '\x0C']);
        }
        let text_len = text.len();
        self.pos = end;
        // A run that was all trailing whitespace contributes nothing; its
        // bytes belong to no node, so the following break or text keeps
        // the reference's span.
        if text_len == 0 {
            return;
        }
        self.push_spanned(Kind::Text(Txt::Slice(text)), start, start + text_len);
    }

    /// Handles a line break inside the block's text.
    fn handle_newline(&mut self) {
        let nlpos = self.pos;
        if self.bytes[nlpos] == b'\r' {
            self.pos += 1;
        }
        if self.bytes.get(self.pos) == Some(&b'\n') {
            self.pos += 1;
        }
        let nl_end = self.pos;
        let hard = nlpos >= 2 && self.bytes[nlpos - 1] == b' ' && self.bytes[nlpos - 2] == b' ';
        // The break cell covers the trailing whitespace the preceding
        // text run dropped plus the line ending itself — for a hard break,
        // whose two spaces are its own syntax. A soft break's dropped
        // whitespace belongs to nobody: the cell starts at the line
        // ending, so text merged across it starts there too.
        let mut bstart = nlpos;
        if hard {
            while bstart > 0 && matches!(self.bytes[bstart - 1], b' ' | b'\t' | b'\x0B' | b'\x0C') {
                bstart -= 1;
            }
        }
        self.push_spanned(
            if hard {
                Kind::HardBreak
            } else {
                Kind::SoftBreak
            },
            bstart,
            nl_end,
        );
        // Leading whitespace of the next line does not belong to the text.
        while matches!(self.bytes.get(self.pos), Some(b' ') | Some(b'\t')) {
            self.pos += 1;
        }
    }

    /// Handles a backslash escape, hard break or literal backslash.
    fn handle_backslash(&mut self) {
        self.pos += 1;
        match self.bytes.get(self.pos).copied() {
            Some(next) if is_ascii_punct_byte(next) => {
                self.pos += 1;
                self.marked |= self.dispatch.marks[usize::from(next)];
                // The escaped character sits in a wrapper of its own,
                // matching the reference's node for an escape: hooks
                // reading the sibling chain see the wrapper, not text.
                let esc = self.alloc(Kind::Escaped);
                let text = self.alloc(Kind::Text(Txt::Slice(&self.input[self.pos - 1..self.pos])));
                {
                    let cell = &mut self.pool[esc as usize];
                    cell.start = (self.pos - 2) as u32;
                    cell.end = self.pos as u32;
                }
                {
                    let cell = &mut self.pool[text as usize];
                    // The character's span covers its backslash too: the
                    // wrapper dissolves, and the surviving text node's
                    // position then covers the escape as the source wrote
                    // it, as the reference's text chunk does.
                    cell.start = (self.pos - 2) as u32;
                    cell.end = self.pos as u32;
                }
                self.pool[text as usize].parent = Some(esc);
                self.pool[esc as usize].first_child = Some(text);
                self.pool[esc as usize].last_child = Some(text);
                self.append(esc);
            }
            Some(b'\r') | Some(b'\n') => {
                let bs = (self.pos - 1) as u32;
                let nl_end = self.handle_newline_raw() as u32;
                self.push_spanned(Kind::HardBreak, bs as usize, nl_end as usize);
            }
            _ => {
                self.push_spanned(Kind::Text(Txt::Slice("\\")), self.pos - 1, self.pos);
            }
        }
    }

    /// Consumes a line ending at the cursor for a backslash break.
    /// Returns the position just past the line ending, before any
    /// leading whitespace of the next line.
    fn handle_newline_raw(&mut self) -> usize {
        if self.bytes.get(self.pos) == Some(&b'\r') {
            self.pos += 1;
        }
        if self.bytes.get(self.pos) == Some(&b'\n') {
            self.pos += 1;
        }
        let nl_end = self.pos;
        while matches!(self.bytes.get(self.pos), Some(b' ') | Some(b'\t')) {
            self.pos += 1;
        }
        nl_end
    }

    /// Handles a code span or a run of literal backticks, following the
    /// reference parser: scan forward for a closer of exactly the opener's
    /// length, remembering the position of every run passed on the way. If
    /// no closer exists, remember that fact and treat the opener as literal.
    fn handle_backticks(&mut self) {
        let mut numticks = 0usize;
        while self.bytes.get(self.pos) == Some(&b'`') {
            self.pos += 1;
            numticks += 1;
        }
        let startpos = self.pos;
        // The reference parser's optimistic check: only after a scan has
        // run to the end without a closer does the memo prove absence.
        // The generation makes entries from earlier subjects read as
        // zero — the fresh-table state — without re-zeroing the buffer.
        let optimistic_fail = if self.scanned_for_backticks && numticks <= MAXBACKTICKS {
            let entry = self.backticks_memo.get(numticks).copied().unwrap_or(0);
            let last_seen = if entry >> 40 == self.memo_gen & MEMO_GEN_MASK {
                (entry & MEMO_POS_MASK) as usize
            } else {
                0
            };
            last_seen <= startpos
        } else {
            false
        };
        if numticks > MAXBACKTICKS || optimistic_fail {
            let tstart = self.pos - numticks;
            self.push_spanned(
                Kind::Text(Txt::Slice(&self.input[tstart..self.pos])),
                tstart,
                self.pos,
            );
            return;
        }
        match self.scan_to_closing_backticks(numticks) {
            Some(closer) => {
                // The cell keeps the code span's raw source content — line
                // endings and edge whitespace included — because the mdast
                // export's `value` is the raw text; the renderers normalize
                // per CommonMark when they emit.
                let content = &self.input[startpos..closer - numticks];
                self.pos = closer;
                self.push_spanned(Kind::Code(Txt::Slice(content)), startpos - numticks, closer);
            }
            None => {
                self.scanned_for_backticks = true;
                self.pos = startpos;
                self.push_spanned(
                    Kind::Text(Txt::Slice(&self.input[startpos - numticks..startpos])),
                    startpos - numticks,
                    startpos,
                );
            }
        }
    }

    /// Scans forward for a backtick run of exactly `length` backticks.
    /// Returns the position just past the closing run, or `None`. Records
    /// every run it passes in the memo table, exactly as the reference
    /// scanner does — including on the way to a successful match.
    fn scan_to_closing_backticks(&mut self, length: usize) -> Option<usize> {
        let mut pos = crate::scan::find_any(self.bytes, self.pos, *b"`");
        while pos < self.bytes.len() {
            {
                let run_start = pos;
                while self.bytes.get(pos) == Some(&b'`') {
                    pos += 1;
                }
                let numticks = pos - run_start;
                if numticks <= MAXBACKTICKS {
                    if self.backticks_memo.len() <= numticks {
                        self.backticks_memo.resize(numticks + 1, 0);
                    }
                    // Keep the furthest run of each length. A scan that
                    // starts after an earlier full scan sees only runs
                    // before the ones that scan recorded; overwriting
                    // them would make the optimistic check reject a
                    // later run that does have a closer (`` ```a `c` `c` ``
                    // left the second span literal), which the reference
                    // parser does too, though the specification and
                    // commonmark.js do not.
                    let slot = &mut self.backticks_memo[numticks];
                    let current = if *slot >> 40 == self.memo_gen & MEMO_GEN_MASK {
                        (*slot & MEMO_POS_MASK) as usize
                    } else {
                        0
                    };
                    if self.reference_memo || run_start >= current {
                        *slot = ((self.memo_gen & MEMO_GEN_MASK) << 40)
                            | (run_start as u64 & MEMO_POS_MASK);
                    }
                }
                if numticks == length {
                    self.pos = pos;
                    return Some(pos);
                }
            }
            pos = crate::scan::find_any(self.bytes, pos, *b"`");
        }
        None
    }

    /// Handles an entity reference or a literal ampersand.
    fn handle_entity(&mut self) {
        self.pos += 1;
        let amp = self.pos - 1;
        match entities::scan_entity(&self.input[self.pos..]) {
            Some((text, len)) => {
                self.pos += len;
                self.marked |= self.dispatch.holds_mark(text.as_bytes());
                let text = self.keep(text);
                self.push_spanned(Kind::Text(text), amp, self.pos);
            }
            None => {
                self.push_spanned(Kind::Text(Txt::Slice("&")), amp, self.pos);
            }
        }
    }

    /// Scans an emphasis delimiter run and records it.
    fn handle_delim(&mut self, ch: u8) {
        let (numdelims, can_open, can_close) = self.scan_delims(ch);
        let text = Txt::Slice(&self.input[self.pos - numdelims..self.pos]);
        let id = self.push_spanned(Kind::Text(text), self.pos - numdelims, self.pos);
        if can_open || can_close {
            self.delims.push(DelimCell {
                alive: true,
                ch,
                can_open,
                can_close,
                length: numdelims,
                // The position after the run, as in the reference parser.
                position: self.pos,
                node: id,
                ext_kind: None,
                quote: None,
                prev: None,
                next: None,
            });
        }
    }

    /// Measures a delimiter run at the cursor, applying the flanking rules.
    ///
    /// Extension trigger bytes are transparent when measuring the
    /// characters around a run, as in the reference implementations'
    /// skip-character walk: in `a\~~b` the run's preceding character is
    /// `a`, not the escaped tilde.
    fn scan_delims(&mut self, ch: u8) -> (usize, bool, bool) {
        let before_char = self.char_before(self.pos);
        let mut numdelims = 0usize;
        while self.bytes.get(self.pos) == Some(&ch) {
            self.pos += 1;
            numdelims += 1;
        }
        let after_char = self.char_at(self.pos);
        let left_flanking = numdelims > 0
            && !after_char.is_some_and(is_space)
            && (!after_char.is_some_and(is_punct_or_symbol)
                || before_char.is_some_and(is_space)
                || before_char.is_some_and(is_punct_or_symbol));
        let right_flanking = numdelims > 0
            && !before_char.is_some_and(is_space)
            && (!before_char.is_some_and(is_punct_or_symbol)
                || after_char.is_some_and(is_space)
                || after_char.is_some_and(is_punct_or_symbol));
        let (can_open, can_close) = if ch == b'_' {
            (
                left_flanking && (!right_flanking || before_char.is_some_and(is_punct_or_symbol)),
                right_flanking && (!left_flanking || after_char.is_some_and(is_punct_or_symbol)),
            )
        } else {
            (left_flanking, right_flanking)
        };
        (numdelims, can_open, can_close)
    }

    /// Scans the one byte at the cursor as a quote delimiter, as the
    /// reference scans `'` and `"`: it may open when left-flanking and
    /// either not right-flanking or right after `(` or `[`, never right
    /// after `]` or `)`, and it may close when right-flanking.
    fn scan_one_delim(&mut self) -> (bool, bool) {
        let before_char = self.char_before(self.pos);
        self.pos += 1;
        let after_char = self.char_at(self.pos);
        let left_flanking = !after_char.is_some_and(is_space)
            && (!after_char.is_some_and(is_punct_or_symbol)
                || before_char.is_some_and(is_space)
                || before_char.is_some_and(is_punct_or_symbol));
        let right_flanking = !before_char.is_some_and(is_space)
            && (!before_char.is_some_and(is_punct_or_symbol)
                || after_char.is_some_and(is_space)
                || after_char.is_some_and(is_punct_or_symbol));
        let can_open = left_flanking
            && (!right_flanking || matches!(before_char, Some('(' | '[')))
            && before_char != Some(']')
            && before_char != Some(')');
        (can_open, right_flanking)
    }

    /// Whether a byte is transparent in the flanking walk: a UTF-8
    /// continuation byte, or an extension trigger byte on the
    /// extension path.
    fn is_walk_through(&self, byte: u8) -> bool {
        self.dispatch.walk_through[usize::from(byte)]
    }

    /// The character before `pos`, or a newline stand-in at the start.
    ///
    /// The walk steps over transparent bytes; when it reaches the
    /// subject's start through them, the before-character is the
    /// newline stand-in, as in the reference implementation.
    fn char_before(&mut self, pos: usize) -> Option<char> {
        let mut start = pos;
        while start > 0 && self.is_walk_through(self.bytes[start - 1]) {
            let (from, to) = self.transparent;
            start = if from < start && start <= to {
                from
            } else {
                start - 1
            };
        }
        self.note_transparent(start, pos);
        if start == 0 {
            return Some('\n');
        }
        // The byte before is no continuation byte, so a character starts
        // there, and the bytes after it hold all of it.
        self.char_starting(start - 1)
    }

    /// The character at `pos`, or a newline stand-in at the end of the
    /// input, as the reference parser's decoder yields. Transparent
    /// bytes are stepped over first.
    fn char_at(&mut self, pos: usize) -> Option<char> {
        let mut end = pos;
        while end < self.bytes.len() && self.is_walk_through(self.bytes[end]) {
            let (from, to) = self.transparent;
            end = if from <= end && end < to { to } else { end + 1 };
        }
        self.note_transparent(pos, end);
        if end == self.bytes.len() {
            return Some('\n');
        }
        self.char_starting(end)
    }

    /// Remembers that every byte of `from..to` is transparent to the
    /// flanking walk. A stretch that continues the remembered one
    /// extends it; a short one is cheaper to walk again than to keep.
    fn note_transparent(&mut self, from: usize, to: usize) {
        const WORTH_KEEPING: usize = 16;
        let known = &mut self.transparent;
        if to - from >= WORTH_KEEPING {
            *known = if from <= known.1 && known.0 <= to {
                (known.0.min(from), known.1.max(to))
            } else {
                (from, to)
            };
        }
    }

    /// The character whose first byte is at `at`.
    fn char_starting(&self, at: usize) -> Option<char> {
        let first = self.bytes[at];
        if first.is_ascii() {
            return Some(char::from(first));
        }
        let end = (at + utf8_len(first)).min(self.bytes.len());
        std::str::from_utf8(&self.bytes[at..end])
            .ok()
            .and_then(|s| s.chars().next())
            .or(Some('\n'))
    }

    /// Opens a link or image bracket.
    fn handle_open_bracket(&mut self) {
        let id = self.push_spanned(Kind::Text(Txt::Slice("[")), self.pos, self.pos + 1);
        self.pos += 1;
        self.push_bracket(false, id, None);
    }

    /// Closes a bracket an extension's trigger opened: everything after
    /// its marker becomes the children of the extension's node, which
    /// spans the marker through the `]`. No link is looked for, and the
    /// brackets before it stay as they were.
    fn close_ext_bracket(&mut self, opener_index: usize, end: usize) {
        let bracket = self.brackets.pop().expect("the opener is on the stack");
        let ExtBracket {
            kind,
            attrs,
            marker,
        } = *bracket.ext.expect("an extension bracket");
        let opener_node = bracket.node;
        let opener_position = bracket.position;
        debug_assert_eq!(opener_index, self.brackets.len());
        let ext = self.keep_ext(crate::extension::ExtNode { kind, attrs });
        let ext_id = self.alloc(Kind::Ext(ext));
        {
            let cell = &mut self.pool[ext_id as usize];
            cell.start = opener_position.saturating_sub(marker) as u32;
            cell.end = end as u32;
        }
        let first = self.pool[opener_node as usize].next;
        let last = self.tail;
        if let Some(f) = first {
            self.pool[ext_id as usize].first_child = Some(f);
            self.pool[ext_id as usize].last_child = last;
            self.pool[f as usize].prev = None;
            let mut id = Some(f);
            while let Some(current) = id {
                self.pool[current as usize].parent = Some(ext_id);
                id = self.pool[current as usize].next;
            }
            if let Some(l) = last {
                self.pool[l as usize].next = None;
            }
        }
        self.pool[opener_node as usize].next = None;
        self.tail = Some(opener_node);
        self.insert_before(ext_id, opener_node);
        self.kill(opener_node);
        // Emphasis inside the brackets pairs inside them, as in a link.
        self.process_emphasis(opener_position);
    }

    /// Closes a bracket: an inline link, a reference link, or plain text.
    fn handle_close_bracket(&mut self) {
        self.pos += 1;
        let initial_pos = self.pos;
        let Some(opener_index) = (self.brackets.len()).checked_sub(1) else {
            self.push_spanned(Kind::Text(Txt::Slice("]")), initial_pos - 1, initial_pos);
            return;
        };
        if self.brackets[opener_index].ext.is_some() {
            self.close_ext_bracket(opener_index, initial_pos);
            return;
        }
        let is_image = self.brackets[opener_index].image;
        if !is_image && self.no_link_openers {
            self.brackets.pop();
            self.push_spanned(Kind::Text(Txt::Slice("]")), initial_pos - 1, initial_pos);
            return;
        }
        let after_link_text_pos = self.pos;

        // An inline link: `(url "title")`.
        let mut matched: Option<(Cow<'a, str>, Option<Cow<'a, str>>)> = None;
        if self.bytes.get(self.pos) == Some(&b'(') {
            let after_paren = self.pos + 1;
            let sps = scan_spacechars(self.bytes, after_paren);
            let url_scan_pos = after_paren + sps;
            if let Some((total, url_start, url_len)) = scan_link_url(self.bytes, url_scan_pos) {
                let endurl = url_scan_pos + total;
                let starttitle = endurl + scan_spacechars(self.bytes, endurl);
                // A title must be separated from the destination by spaces.
                let endtitle = if starttitle == endurl {
                    starttitle
                } else {
                    starttitle + scan_link_title(self.bytes, starttitle).unwrap_or(0)
                };
                let endall = endtitle + scan_spacechars(self.bytes, endtitle);
                if self.bytes.get(endall) == Some(&b')') {
                    let title_raw = if endtitle > starttitle {
                        Some(&self.input[starttitle..endtitle])
                    } else {
                        None
                    };
                    matched = Some((
                        clean_url(&self.input[url_start..url_start + url_len]),
                        title_raw.and_then(clean_title),
                    ));
                    self.pos = endall + 1;
                }
            }
        }

        // The reference-style label, when the inline form failed and a
        // lookup was attempted; kept for the problem message when
        // nothing matched.
        let mut broken_label: Option<&str> = None;
        // Whether a definition was found for the label and passed over
        // because the parse's reference links have expanded as far as
        // they may.
        let mut over_budget = false;
        // The reference provenance, when the link resolved through a
        // definition: the exported trees show `linkReference` nodes for
        // these, with the label as written and the reference form the
        // source used.
        let mut reference: Option<crate::node::LinkRef<'a>> = None;
        if matched.is_none() {
            // A reference link: a following label or the link text itself.
            self.pos = after_link_text_pos;
            let mut scanned_label: Option<&'a str> = None;
            if let Some((label, len)) = scan_link_label(self.input, self.pos) {
                self.pos += len;
                scanned_label = Some(label);
            } else {
                self.pos = initial_pos;
            }
            let shortcut = scanned_label.is_none_or(str::is_empty)
                && !self.brackets[opener_index].bracket_after;
            let mut raw_label = scanned_label;
            if shortcut {
                // The link text itself becomes the label.
                let text_start = self.brackets[opener_index].position;
                raw_label = Some(&self.input[text_start..initial_pos - 1]);
            }
            if let Some(label) = raw_label {
                self.label_scratch.clear();
                crate::parser::normalize_label_into(label, &mut self.label_scratch);
                let found = self.link_defs.get(self.label_scratch.as_str());
                // A reference spends its definition's destination and
                // title from the budget; one the budget cannot pay for
                // is no reference, and its brackets stay text.
                let cost = found.map_or(0, |def| {
                    def.destination.len() + def.title.as_ref().map_or(0, |title| title.len())
                });
                over_budget = cost > self.reference_budget;
                self.reference_capped |= over_budget;
                if let Some(def) = found.filter(|_| !over_budget) {
                    self.reference_budget -= cost;
                    matched = Some((def.destination.clone(), def.title.clone()));
                    // The scanned label decides the form: a non-empty
                    // one is a full reference, an empty one a collapsed
                    // reference, none a shortcut reference.
                    let kind = match scanned_label {
                        Some(label) if !label.is_empty() => crate::node::LinkRefKind::Full,
                        Some(_) => crate::node::LinkRefKind::Collapsed,
                        None => crate::node::LinkRefKind::Shortcut,
                    };
                    reference = Some(crate::node::LinkRef {
                        label: Cow::Borrowed(label),
                        kind,
                    });
                }
            }
            broken_label = raw_label;
        }

        match matched {
            Some((url, title)) => {
                let opener_node = self.brackets[opener_index].node;
                let opener_position = self.brackets[opener_index].position;
                let kind = self.link_kind(crate::node::LinkData {
                    url,
                    title,
                    image: is_image,
                    reference,
                });
                let link_id = self.alloc(kind);
                // The link covers the whole group: the image marker and
                // the opening bracket when there is one, through the
                // closing `)` or the reference label. The bracket stack
                // records the position just past the `[`.
                {
                    let start = if is_image {
                        opener_position.saturating_sub(2)
                    } else {
                        opener_position.saturating_sub(1)
                    };
                    let cell = &mut self.pool[link_id as usize];
                    cell.start = start as u32;
                    cell.end = self.pos as u32;
                }
                // Move every node after the opener's text node into the
                // link, as the reference parser does.
                let first = self.pool[opener_node as usize].next;
                let last = self.tail;
                if let Some(f) = first {
                    self.pool[link_id as usize].first_child = Some(f);
                    self.pool[link_id as usize].last_child = last;
                    self.pool[f as usize].prev = None;
                    let mut id = Some(f);
                    while let Some(current) = id {
                        self.pool[current as usize].parent = Some(link_id);
                        id = self.pool[current as usize].next;
                    }
                    if let Some(l) = last {
                        self.pool[l as usize].next = None;
                    }
                }
                self.pool[opener_node as usize].next = None;
                self.tail = Some(opener_node);
                self.insert_before(link_id, opener_node);
                self.kill(opener_node);
                // A matched image takes its marker with it.
                if let Some(bang) = self.brackets[opener_index].bang {
                    self.kill(bang);
                }
                self.process_emphasis(opener_position);
                self.brackets.pop();
                if !is_image {
                    self.no_link_openers = true;
                }
            }
            None => {
                // An extension may claim the group as one inline node.
                // The hooks materialize the group's text lazily —
                // through content_starts_with first — so the plain
                // path and bracket-heavy input stay linear.
                let opener_node = self.brackets[opener_index].node;
                let opener_position = self.brackets[opener_index].position;
                let mut claimed: Option<BracketClaim> = None;
                if let Some(extensions) = self.extensions {
                    let inner = BracketInner {
                        parser: &mut *self,
                        opener_node,
                        opener_position,
                        content: None,
                        claimed: None,
                    };
                    let mut ctx = crate::extension::InlineBracketCtx { inner };
                    for extension in extensions {
                        extension.inline_bracket(&mut ctx);
                    }
                    claimed = ctx.inner.claimed;
                }
                if let Some((kind, attrs, end)) = claimed {
                    self.pos = initial_pos;
                    let ext = self.keep_ext(crate::extension::ExtNode { kind, attrs });
                    let ext_id = self.alloc(Kind::Ext(ext));
                    // The node covers the bracket group like a link
                    // does: from the `[` (or `![`) through the bytes
                    // the claim kept. The bracket stack records the
                    // position just past the `[`. A content claim's
                    // real end arrives from the walk below; this
                    // stays zero-width until then.
                    {
                        let group_start = if self.brackets[opener_index].image {
                            opener_position.saturating_sub(2)
                        } else {
                            opener_position.saturating_sub(1)
                        };
                        let cell = &mut self.pool[ext_id as usize];
                        cell.start = group_start as u32;
                        cell.end = match end {
                            None => initial_pos as u32,
                            Some(_) => opener_position as u32,
                        };
                    }
                    self.insert_before(ext_id, opener_node);
                    match end {
                        // The marker-node claim: the group's content is
                        // consumed, the node stays empty.
                        None => {
                            let mut id = self.pool[opener_node as usize].next;
                            while let Some(cur) = id {
                                let next = self.pool[cur as usize].next;
                                self.kill(cur);
                                id = next;
                            }
                            // The opener dies here too: a marker claim
                            // consumes the group's bytes, so its `[`
                            // must not survive as literal text. The
                            // Some arm kills it in its own rewiring
                            // below; this arm has no rewiring to
                            // protect, only the node it claims in
                            // front of.
                            self.kill(opener_node);
                            self.tail = Some(ext_id);
                        }
                        // The world's inline-bracket decision: the
                        // content's bytes up to `end` become the node's
                        // inline children; the rest stays literal text
                        // after the node. The content cells are the
                        // plain text the hook saw, so byte offsets
                        // accumulate over their text.
                        Some(end) => {
                            let mut kept: Vec<u32> = Vec::new();
                            let mut literal_first: Option<u32> = None;
                            let mut consumed = 0usize;
                            let mut id = self.pool[opener_node as usize].next;
                            while let Some(cur) = id {
                                id = self.pool[cur as usize].next;
                                if literal_first.is_some() {
                                    continue;
                                }
                                let text = match self.pool[cur as usize].kind {
                                    Kind::Text(t) | Kind::Html(t) => t,
                                    // Unreachable through the world — a
                                    // decision needs `content`, which is
                                    // `None` then — but stay safe: the
                                    // cell and the rest stay literal.
                                    _ => {
                                        literal_first = Some(cur);
                                        continue;
                                    }
                                };
                                if consumed >= end {
                                    literal_first = Some(cur);
                                    continue;
                                }
                                let len = text.len();
                                if consumed + len <= end {
                                    kept.push(cur);
                                    consumed += len;
                                    continue;
                                }
                                // The cell straddles `end`: split it.
                                // A cut inside a character rounds down,
                                // so both halves stay valid UTF-8 no
                                // matter what `end` named. The cut maps
                                // onto the cell's span only when its
                                // text is the subject's bytes there; a
                                // decoded cell (a character reference,
                                // an escape) is not, and cannot be cut
                                // without a span inside what it decoded,
                                // so it rounds down whole and stays
                                // literal after the node.
                                let (head, rest, cut) = {
                                    let cell = &self.pool[cur as usize];
                                    let chars = text.get(&self.owned);
                                    let exact = self
                                        .input
                                        .as_bytes()
                                        .get(cell.start as usize..cell.end as usize)
                                        == Some(chars.as_bytes());
                                    let mut cut = if exact { end - consumed } else { 0 };
                                    if cut > chars.len() {
                                        cut = chars.len();
                                    }
                                    while cut > 0 && !chars.is_char_boundary(cut) {
                                        cut -= 1;
                                    }
                                    (text.truncated(cut), text.without_front(cut), cut)
                                };
                                self.pool[cur as usize].kind = Kind::Text(head);
                                let cell_end = self.pool[cur as usize].end;
                                {
                                    let cell = &mut self.pool[cur as usize];
                                    cell.end = cell.start + cut as u32;
                                }
                                kept.push(cur);
                                consumed = end;
                                if rest.len() > 0 {
                                    let rest_id = self.alloc(Kind::Text(rest));
                                    {
                                        let head_end = self.pool[cur as usize].end;
                                        let rc = &mut self.pool[rest_id as usize];
                                        rc.start = head_end;
                                        rc.end = cell_end;
                                    }
                                    let cur_next = self.pool[cur as usize].next;
                                    self.pool[cur as usize].next = Some(rest_id);
                                    self.pool[rest_id as usize].prev = Some(cur);
                                    self.pool[rest_id as usize].next = cur_next;
                                    match cur_next {
                                        Some(n) => self.pool[n as usize].prev = Some(rest_id),
                                        None => self.tail = Some(rest_id),
                                    }
                                    literal_first = Some(rest_id);
                                }
                            }
                            // The opener dies before the rewiring below:
                            // killing it splices it out of the root
                            // chain, which would otherwise overwrite
                            // the `ext.next` the adoption sets.
                            self.kill(opener_node);
                            if let Some(&first_kept) = kept.first() {
                                let last_kept = kept[kept.len() - 1];
                                self.pool[ext_id as usize].first_child = Some(first_kept);
                                self.pool[ext_id as usize].last_child = Some(last_kept);
                                self.pool[first_kept as usize].prev = None;
                                self.pool[last_kept as usize].next = None;
                                for &cell in &kept {
                                    self.pool[cell as usize].parent = Some(ext_id);
                                }
                                // The claimed cells leave the root chain
                                // with the node: the literal remainder
                                // follows it instead. Left in the root
                                // chain as well, the cells would stay
                                // reachable twice and the tree walk
                                // would visit them a second time as
                                // empty husks under the paragraph.
                                match literal_first {
                                    Some(l) => {
                                        self.pool[ext_id as usize].next = Some(l);
                                        self.pool[l as usize].prev = Some(ext_id);
                                    }
                                    None => {
                                        self.pool[ext_id as usize].next = None;
                                        self.tail = Some(ext_id);
                                    }
                                }
                            }
                            // The node spans exactly the bytes its hook
                            // kept: the last kept cell's end, or zero
                            // width at the content start when nothing
                            // was kept. The `end` the hook named is the
                            // cut it asked for, not the byte the walk
                            // actually reached.
                            let kept_end = match kept.last() {
                                Some(&last) => self.pool[last as usize].end,
                                None => opener_position as u32,
                            };
                            self.pool[ext_id as usize].end = kept_end;
                        }
                    }
                    self.remove_delimiters_since(opener_position);
                    self.brackets.pop();
                } else {
                    // A retried group — the parser's own re-scan after
                    // the rewind below — has already had its author
                    // mistake reported by the attempt it retries; its
                    // failure records nothing new.
                    let retried = self.brackets[opener_index].rescued;
                    self.brackets.pop();
                    self.pos = initial_pos;
                    self.push_spanned(Kind::Text(Txt::Slice("]")), initial_pos - 1, initial_pos);
                    if !retried {
                        // The group matched nothing: no inline link, no
                        // reference definition, no extension claim. The
                        // output stays exactly the literal text
                        // CommonMark asks for, and the broken reference
                        // is recorded as a problem for checkers to
                        // surface. The rewind re-scans the text after
                        // the literal `]`; the marker arms so the
                        // bracket opening at the rewind point — the
                        // parser's retry of this same mistake — stays
                        // silent, while anything further away is
                        // reported as the fresh mistake it is.
                        self.rescue_position = Some(initial_pos);
                        let message = match broken_label.filter(|label| !label.is_empty()) {
                            Some(label) if over_budget => format!(
                                "the link reference '{label}' is left as text: the \
                                 document's references passed the expansion limit"
                            ),
                            Some(label) => {
                                format!("no link reference definition for '{label}'")
                            }
                            None => {
                                String::from("no link reference definition for the bracket group")
                            }
                        };
                        self.problems
                            .push(crate::problems::Problem::new(message, self.block_span));
                    }
                }
            }
        }
    }

    /// Resolves the delimiter stack from `stack_bottom` onward.
    ///
    /// The built-in emphasis delimiters follow the CommonMark 0.31.2
    /// reference's openers-bottom indexing; extension delimiters follow
    /// the reference implementations' `[length % 3][char]` indexing and
    /// the same odd-match rule, which is what makes `~a~~b~` wrap
    /// around the middle run.
    fn process_emphasis(&mut self, stack_bottom: usize) {
        let mut openers_bottom = [stack_bottom; 15];
        // The extensions' delimiters keep their bottoms by character
        // and run length modulo three, only for the few pairs a closer
        // without an opener has set; any other pair's bottom is the
        // stack bottom. A full table would be cleared on every call.
        let mut ext_openers_bottom: Vec<(u8, usize, usize)> = Vec::new();
        // Move back to the first relevant delimiter: the last one whose
        // position is at or after the stack bottom.
        let mut closer: Option<u32> = None;
        let mut candidate = self.delims.last;
        while let Some(id) = candidate {
            let cell = &self.delims.cells[id as usize];
            if cell.position < stack_bottom {
                break;
            }
            closer = Some(id);
            candidate = cell.prev;
        }
        // Now move forward, looking for closers and handling each.
        while let Some(closer_id) = closer {
            let closer_cell = &self.delims.cells[closer_id as usize];
            let (closer_can_close, closer_ch, closer_can_open, closer_len, closer_position) = (
                closer_cell.can_close,
                closer_cell.ch,
                closer_cell.can_open,
                closer_cell.length,
                closer_cell.position,
            );
            let closer_ext_kind = closer_cell.ext_kind.clone();
            let closer_quote = closer_cell.quote;
            let next_of = |parser: &Self, id: u32| parser.delims.cells[id as usize].next;
            if !closer_can_close {
                closer = next_of(self, closer_id);
                continue;
            }
            let openers_bottom_index = match closer_ch {
                b'"' => 0,
                b'\'' => 1,
                b'_' => 2 + (if closer_can_open { 3 } else { 0 }) + (closer_len % 3),
                b'*' => 8 + (if closer_can_open { 3 } else { 0 }) + (closer_len % 3),
                _ => 0,
            };
            let ext_bottom_len = closer_len % 3;
            let is_ext = closer_ext_kind.is_some();
            let ext_bottom = if is_ext {
                ext_openers_bottom
                    .iter()
                    .find(|(ch, len, _)| *ch == closer_ch && *len == ext_bottom_len)
                    .map_or(stack_bottom, |entry| entry.2)
            } else {
                stack_bottom
            };
            // Look backwards for the first matching opener.
            let mut opener = self.delims.cells[closer_id as usize].prev;
            let mut opener_found = false;
            let mut opener_id = None;
            while let Some(o) = opener {
                let cell = &self.delims.cells[o as usize];
                let bottom = if is_ext {
                    ext_bottom
                } else {
                    openers_bottom[openers_bottom_index]
                };
                if cell.position < bottom {
                    break;
                }
                if cell.can_open
                    && cell.ch == closer_ch
                    && cell.ext_kind == closer_ext_kind
                    && cell.quote.is_some() == closer_quote.is_some()
                    && (!(closer_can_open || cell.can_close)
                        || closer_len % 3 == 0
                        || (cell.length + closer_len) % 3 != 0)
                {
                    opener_found = true;
                    opener_id = Some(o);
                    break;
                }
                opener = cell.prev;
            }
            let old_closer = closer_id;
            if let Some((open, close)) = closer_quote {
                // A closing quote takes its closing text whether or not
                // it found an opener; a pair also turns the opener's.
                let closer_node = self.delims.cells[closer_id as usize].node;
                self.pool[closer_node as usize].kind = Kind::Text(Txt::Slice(close));
                closer = next_of(self, closer_id);
                if let Some(opener_id) = opener_id {
                    let opener_node = self.delims.cells[opener_id as usize].node;
                    self.pool[opener_node as usize].kind = Kind::Text(Txt::Slice(open));
                    self.delims.remove(opener_id);
                    self.delims.remove(closer_id);
                }
            } else if let Some(kind) = closer_ext_kind {
                if opener_found {
                    let opener_id = opener_id.expect("checked above");
                    closer = self.insert_extension(opener_id, closer_id, kind);
                } else {
                    closer = next_of(self, closer_id);
                }
            } else if closer_ch == b'*' || closer_ch == b'_' {
                if opener_found {
                    let opener_id = opener_id.unwrap();
                    closer = self.insert_emphasis(opener_id, closer_id);
                } else {
                    closer = next_of(self, closer_id);
                }
            } else {
                closer = next_of(self, closer_id);
            }
            if !opener_found {
                if is_ext {
                    match ext_openers_bottom
                        .iter_mut()
                        .find(|(ch, len, _)| *ch == closer_ch && *len == ext_bottom_len)
                    {
                        Some(entry) => entry.2 = closer_position,
                        None => {
                            ext_openers_bottom.push((closer_ch, ext_bottom_len, closer_position))
                        }
                    }
                } else {
                    openers_bottom[openers_bottom_index] = closer_position;
                }
                if !closer_can_open {
                    self.delims.remove(old_closer);
                }
            }
        }
        // Free all delimiters from stack_bottom on.
        while let Some(id) = self.delims.last {
            if self.delims.cells[id as usize].position < stack_bottom {
                break;
            }
            self.delims.remove(id);
        }
    }

    /// Wraps the content between an extension's opener and closer runs
    /// in an extension node of `kind`, the way the reference
    /// implementations pair extension delimiters: the opener's whole
    /// text node becomes the node, the closer's whole text node
    /// disappears, and every delimiter between the two is freed. A
    /// mismatched pair — different run lengths — wraps nothing but
    /// still clears the whole range, so a failed match cannot rescan.
    /// Returns the delimiter to continue from.
    fn insert_extension(
        &mut self,
        opener: u32,
        closer: u32,
        kind: crate::extension::Name,
    ) -> Option<u32> {
        let opener_cell = &self.delims.cells[opener as usize];
        let opener_node = opener_cell.node;
        let closer_node = self.delims.cells[closer as usize].node;
        let opener_len = self.text_len(opener_node);
        let closer_len = self.text_len(closer_node);
        // The container covers the whole matched range, delimiters
        // included, captured before the closer's node is freed.
        let ext_start = self.pool[opener_node as usize].start;
        let ext_end = self.pool[closer_node as usize].end;
        let next_after_closer = self.delims.cells[closer as usize].next;
        if opener_len == closer_len {
            // Remove the delimiters between opener and closer.
            let mut between = self.delims.cells[closer as usize].prev;
            while let Some(id) = between {
                if id == opener {
                    break;
                }
                between = self.delims.cells[id as usize].prev;
                self.delims.remove(id);
            }
            // The opener's text node becomes the extension container.
            self.nested = true;
            let ext = self.keep_ext(crate::extension::ExtNode {
                kind,
                attrs: Vec::new(),
            });
            self.pool[opener_node as usize].kind = Kind::Ext(ext);
            {
                let cell = &mut self.pool[opener_node as usize];
                cell.start = ext_start;
                cell.end = ext_end;
            }
            let first = self.pool[opener_node as usize].next;
            let last = self.pool[closer_node as usize].prev;
            if first.is_some() && first != Some(closer_node) {
                self.pool[opener_node as usize].first_child = first;
                self.pool[opener_node as usize].last_child = last;
                let mut id = first;
                while let Some(current) = id {
                    if current == closer_node {
                        break;
                    }
                    let next = self.pool[current as usize].next;
                    self.pool[current as usize].prev = None;
                    self.pool[current as usize].parent = Some(opener_node);
                    self.pool[current as usize].next = if next == Some(closer_node) {
                        None
                    } else {
                        next
                    };
                    id = next;
                }
            }
            // Splice through the closer's node and let `kill` unlink it:
            // its neighbors' pointers then come out right, exactly as in
            // `insert_emphasis`.
            self.pool[opener_node as usize].next = Some(closer_node);
            self.pool[closer_node as usize].prev = Some(opener_node);
            self.kill(closer_node);
            self.delims.remove(opener);
            self.delims.remove(closer);
        } else {
            // A failed match still clears the whole range, as in the
            // reference implementations.
            let mut delim = Some(closer);
            while let Some(id) = delim {
                if id == opener {
                    break;
                }
                delim = self.delims.cells[id as usize].prev;
                self.delims.remove(id);
            }
            self.delims.remove(opener);
        }
        next_after_closer
    }

    /// Splices one emphasis or strong node between an opener and a closer.
    /// Returns the delimiter to continue from.
    fn insert_emphasis(&mut self, opener: u32, closer: u32) -> Option<u32> {
        let opener_node = self.delims.cells[opener as usize].node;
        let closer_node = self.delims.cells[closer as usize].node;
        let opener_len = self.text_len(opener_node);
        let closer_len = self.text_len(closer_node);
        let use_delims = if closer_len >= 2 && opener_len >= 2 {
            2
        } else {
            1
        };
        // The emphasis's span is the delimiters it consumes: the opener
        // run's last `use_delims` bytes and the closer run's first
        // `use_delims` bytes. A run's leftover keeps the run's other end —
        // the opener's leftover is the run's head, the closer's leftover
        // its tail — so constructs sharing a run nest by position, the
        // later pair's delimiters enclosing the earlier pair's.
        let emph_start = self.pool[opener_node as usize].end - use_delims as u32;
        let emph_end = self.pool[closer_node as usize].start + use_delims as u32;
        let new_opener_len = opener_len - use_delims;
        let new_closer_len = closer_len - use_delims;
        self.set_text_len(opener_node, new_opener_len);
        {
            // The closer's leftover run is its tail: drop the consumed
            // bytes from the text's head and move the span's start past
            // them.
            let cell = &mut self.pool[closer_node as usize];
            if let Kind::Text(text) = cell.kind {
                cell.kind = Kind::Text(text.without_front(use_delims));
            }
            cell.start += use_delims as u32;
        }
        // Free the delimiters between opener and closer.
        let mut between = self.delims.cells[closer as usize].prev;
        while let Some(id) = between {
            if id == opener {
                break;
            }
            between = self.delims.cells[id as usize].prev;
            self.delims.remove(id);
        }
        let emph = self.alloc(if use_delims == 1 {
            Kind::Emph
        } else {
            Kind::Strong
        });
        {
            let cell = &mut self.pool[emph as usize];
            cell.start = emph_start;
            cell.end = emph_end;
        }
        // Move the nodes between the two text nodes into the emphasis.
        let first = self.pool[opener_node as usize].next;
        let last = self.pool[closer_node as usize].prev;
        let emph_parent = self.pool[opener_node as usize].parent;
        self.pool[emph as usize].parent = emph_parent;
        if first.is_some() && first != Some(closer_node) {
            self.pool[emph as usize].first_child = first;
            self.pool[emph as usize].last_child = last;
            let mut id = first;
            while let Some(current) = id {
                if current == closer_node {
                    break;
                }
                let next = self.pool[current as usize].next;
                self.pool[current as usize].prev = None;
                self.pool[current as usize].parent = Some(emph);
                self.pool[current as usize].next = if next == Some(closer_node) {
                    None
                } else {
                    next
                };
                id = next;
            }
            self.pool[opener_node as usize].next = Some(emph);
            self.pool[emph as usize].prev = Some(opener_node);
            self.pool[emph as usize].next = Some(closer_node);
            self.pool[closer_node as usize].prev = Some(emph);
        } else {
            self.pool[opener_node as usize].next = Some(emph);
            self.pool[emph as usize].prev = Some(opener_node);
            self.pool[emph as usize].next = Some(closer_node);
            self.pool[closer_node as usize].prev = Some(emph);
        }
        if new_opener_len == 0 {
            self.kill(opener_node);
            self.delims.remove(opener);
        }
        if new_closer_len == 0 {
            let next = self.delims.cells[closer as usize].next;
            self.kill(closer_node);
            self.delims.remove(closer);
            return next;
        }
        Some(closer)
    }

    /// A text cell's current length.
    fn text_len(&self, id: u32) -> usize {
        match self.pool[id as usize].kind {
            Kind::Text(text) => text.len(),
            _ => 0,
        }
    }

    /// Shortens a text cell in place, keeping the first `len` bytes.
    fn set_text_len(&mut self, id: u32, len: usize) {
        let cell = &mut self.pool[id as usize];
        if let Kind::Text(text) = cell.kind {
            cell.kind = Kind::Text(text.truncated(len));
        }
        cell.end = cell.start + len as u32;
    }

    /// Links an already-allocated cell at the end of the output list.
    fn append(&mut self, id: u32) {
        self.pool[id as usize].prev = self.tail;
        self.pool[id as usize].next = None;
        if let Some(prev) = self.tail {
            self.pool[prev as usize].next = Some(id);
        } else {
            self.head = Some(id);
        }
        self.tail = Some(id);
    }

    /// Handles `<...>`: autolinks, raw HTML, or a literal `<`.
    fn handle_pointy_brace(&mut self) {
        self.pos += 1; // past '<'
        let lt = self.pos - 1;
        if let Some(len) = scan_autolink_uri(self.bytes, self.pos) {
            let contents = &self.input[self.pos..self.pos + len - 1];
            self.pos += len;
            let url = clean_autolink(contents, false);
            let text = entities::unescape_html_f(contents);
            self.append_autolink(url, text, lt, self.pos);
            return;
        }
        if let Some(len) = scan_autolink_email(self.bytes, self.pos) {
            let contents = &self.input[self.pos..self.pos + len - 1];
            self.pos += len;
            let url = clean_autolink(contents, true);
            let text = entities::unescape_html_f(contents);
            self.append_autolink(url, text, lt, self.pos);
            return;
        }
        if let Some(len) = self.scan_inline_html() {
            let raw = Txt::Slice(&self.input[self.pos - 1..self.pos - 1 + len]);
            self.pos += len - 1;
            self.push_spanned(Kind::Html(raw), lt, self.pos);
        } else {
            self.push_spanned(Kind::Text(Txt::Slice("<")), lt, self.pos);
        }
    }

    /// Builds an autolink node with its single text child and appends it.
    /// The node's range is `[lt, end)`; the child covers the angle
    /// brackets' contents.
    fn append_autolink(&mut self, url: Cow<'a, str>, text: Cow<'a, str>, lt: usize, end: usize) {
        self.marked |= self.dispatch.holds_mark(text.as_bytes());
        let kind = self.link_kind(crate::node::LinkData {
            url,
            title: None,
            image: false,
            reference: None,
        });
        let link = self.alloc(kind);
        let text = self.keep(text);
        let text_id = self.alloc(Kind::Text(text));
        {
            let lc = &mut self.pool[link as usize];
            lc.start = lt as u32;
            lc.end = end as u32;
            let tc = &mut self.pool[text_id as usize];
            tc.start = (lt + 1) as u32;
            tc.end = (end - 1) as u32;
        }
        self.pool[text_id as usize].parent = Some(link);
        self.pool[link as usize].first_child = Some(text_id);
        self.pool[link as usize].last_child = Some(text_id);
        self.append(link);
    }

    /// Scans raw inline HTML starting at the byte after a `<`.
    /// Returns the total length including that `<`.
    fn scan_inline_html(&mut self) -> Option<usize> {
        let len = self.bytes.len();
        let &c = self.bytes.get(self.pos)?;
        let at = |i: usize| self.bytes.get(i).copied();
        // A construct of `total` bytes starting at the `<` (index `pos - 1`)
        // must fit inside the input.
        let fits = |total: usize| self.pos - 1 + total <= len;
        if c == b'!' {
            if at(self.pos + 1) == Some(b'-') && at(self.pos + 2) == Some(b'-') {
                // The two minimal comments HTML5 accepts, then full ones.
                if at(self.pos + 3) == Some(b'>') {
                    return Some(5);
                }
                if at(self.pos + 3) == Some(b'-') && at(self.pos + 4) == Some(b'>') {
                    return Some(6);
                }
                if !self.skip_comment {
                    if let Some(body) = scan_html_comment(self.bytes, self.pos + 3) {
                        let total = body + 7; // `<!--` + body + `-->`
                        if fits(total) {
                            return Some(total);
                        }
                    }
                    // No closing `-->` anywhere: later `<!--` scans would
                    // fail again, so remember that.
                    self.skip_comment = true;
                }
                return None;
            }
            if at(self.pos + 1) == Some(b'[') {
                if !self.skip_cdata {
                    if let Some(body) = scan_html_cdata(self.bytes, self.pos + 2) {
                        let total = body + 6; // `<![` + body + `]]>`
                        if fits(total) {
                            return Some(total);
                        }
                        // The body ran to the end of the text with no
                        // `]]>`: an opener after this one would run
                        // there too, so none is scanned again.
                        self.skip_cdata = true;
                    }
                }
                return None;
            }
            if !self.skip_declaration {
                if let Some(body) = scan_html_declaration(self.bytes, self.pos + 1) {
                    let total = body + 3; // `<!` + body + `>`
                    if fits(total) {
                        return Some(total);
                    }
                    self.skip_declaration = true;
                }
            }
            return None;
        }
        if c == b'?' {
            if !self.skip_pi {
                // An empty processing instruction body is allowed.
                let body = scan_html_pi(self.bytes, self.pos + 1).unwrap_or(0);
                let total = body + 4; // `<?` + body + `?>`
                if fits(total) {
                    return Some(total);
                }
                self.skip_pi = true;
            }
            return None;
        }
        scan_html_tag(self.bytes, self.pos).map(|tag| tag + 1)
    }
}

/// The byte length of the UTF-8 sequence starting with `first`.
fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
    }
}

/// The mdast value of a code span: the raw source content with one
/// leading and one trailing whitespace byte (a space or a line ending)
/// removed when both edges have one and the content is not all
/// whitespace. Line endings inside stay as the source wrote them.
pub fn code_span_value(content: &str) -> String {
    let bytes = content.as_bytes();
    let strip = |byte: u8| matches!(byte, b' ' | b'\n' | b'\r');
    let all_strip = bytes.iter().all(|byte| strip(*byte));
    if bytes.len() >= 2 && !all_strip && strip(bytes[0]) && strip(bytes[bytes.len() - 1]) {
        content[1..bytes.len() - 1].to_string()
    } else {
        content.to_string()
    }
}

/// Normalizes code span content for rendering: line endings become
/// spaces, and one leading and trailing space come off when the content
/// is not all spaces. Inline nodes carry the raw source content, so every
/// renderer that emits code span text applies this.
pub fn normalize_code(content: &str) -> String {
    normalized_code(content).into_owned()
}

/// [`normalize_code`], borrowing `content` when it holds no line
/// ending: the renderer's path, which then copies nothing.
pub(crate) fn normalized_code(content: &str) -> std::borrow::Cow<'_, str> {
    if !content.bytes().any(|byte| matches!(byte, b'\r' | b'\n')) {
        let stripped = content.len() >= 2
            && content.starts_with(' ')
            && content.ends_with(' ')
            && content.bytes().any(|byte| byte != b' ');
        return std::borrow::Cow::Borrowed(if stripped {
            &content[1..content.len() - 1]
        } else {
            content
        });
    }
    let mut out = String::with_capacity(content.len());
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' | '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    // Line endings are spaces by now, so content of spaces and line
    // endings counts as all spaces and keeps every one.
    let contains_nonspace = out.bytes().any(|byte| byte != b' ');
    if contains_nonspace && out.starts_with(' ') && out.ends_with(' ') && out.len() >= 2 {
        out.remove(0);
        out.pop();
    }
    std::borrow::Cow::Owned(out)
}

/// Scans whitespace, including newlines. Returns the number of bytes.
fn scan_spacechars(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\r' | b'\n') {
        i += 1;
    }
    i - start
}

/// Scans a link destination. Returns the total bytes consumed (including
/// pointy brackets when present), the content's start and its length.
fn scan_link_url(bytes: &[u8], start: usize) -> Option<(usize, usize, usize)> {
    let len = bytes.len();
    let mut i = start;
    if bytes.get(i) == Some(&b'<') {
        i += 1;
        while i < len {
            match bytes[i] {
                b'>' => {
                    i += 1;
                    break;
                }
                // A backslash escapes ASCII punctuation only. Before any
                // other byte it is a backslash, and the byte is read on
                // its own: a line ending there ends the scan like any
                // other, where the reference as released steps over it.
                b'\\'
                    if bytes
                        .get(i + 1)
                        .is_some_and(|&next| is_ascii_punct_byte(next)) =>
                {
                    i += 2;
                }
                b'\n' | b'<' => return None,
                _ => i += 1,
            }
        }
        if i >= len {
            return None;
        }
        Some((i - start, start + 1, i - 2 - start))
    } else {
        // A bare destination: balanced parentheses, no unescaped spaces,
        // backslash escapes.
        let mut nb_parens = 0usize;
        loop {
            // Ordinary bytes go by a word at a time.
            i = crate::scan::find_destination_stop(bytes, i);
            if i >= len {
                break;
            }
            if bytes[i] == b'\\' && i + 1 < len && is_ascii_punct_byte(bytes[i + 1]) {
                i += 2;
            } else if bytes[i] == b'(' {
                nb_parens += 1;
                i += 1;
                if nb_parens > 32 {
                    return None;
                }
            } else if bytes[i] == b')' {
                if nb_parens == 0 {
                    break;
                }
                nb_parens -= 1;
                i += 1;
            } else if matches!(bytes[i], b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\r' | b'\n') {
                if i == start {
                    return None;
                }
                break;
            } else {
                i += 1;
            }
        }
        if i >= len || nb_parens != 0 {
            return None;
        }
        Some((i - start, start, i - start))
    }
}

/// Scans a link title in single quotes, double quotes or parentheses.
/// Returns the number of bytes consumed, including the quotes.
fn scan_link_title(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let open = *bytes.get(start)?;
    let close = match open {
        b'"' => b'"',
        b'\'' => b'\'',
        b'(' => b')',
        _ => return None,
    };
    let mut i = start + 1;
    while i < len {
        if bytes[i] == b'\\' && i + 1 < len && is_ascii_punct_byte(bytes[i + 1]) {
            i += 2;
        } else if bytes[i] == close {
            return Some(i + 1 - start);
        } else if open == b'(' && bytes[i] == b'(' {
            return None;
        } else {
            i += 1;
        }
    }
    None
}

/// Scans a link label. Returns the raw label text and the number of bytes
/// consumed, including the brackets. Unescaped brackets are not allowed.
fn scan_link_label(input: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut i = start + 1;
    let mut length = 0usize;
    while i < len {
        let c = bytes[i];
        if c == b'[' || c == b']' {
            break;
        }
        if c == b'\\' {
            i += 1;
            length += 1;
            if i < len && is_ascii_punct_byte(bytes[i]) {
                i += 1;
                length += 1;
            }
        } else {
            i += 1;
            length += 1;
        }
        if length > MAX_LINK_LABEL_LENGTH {
            return None;
        }
    }
    if bytes.get(i) == Some(&b']') {
        // `[` and `]` are ASCII, so both ends sit on boundaries.
        let label = input[start + 1..i].trim_matches(|c: char| c.is_ascii_whitespace());
        return Some((label, i + 1 - start));
    }
    None
}

/// Decodes every HTML entity in `text` using the full entity table.
pub(crate) fn unescape_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        if let Some((decoded, len)) = entities::scan_entity(rest) {
            out.push_str(&decoded);
            rest = &rest[len..];
        } else {
            out.push('&');
        }
    }
    out.push_str(rest);
    out
}

/// Resolves a link label's escapes the way the reference reads labels: one
/// pass where a backslash before ASCII punctuation yields the character
/// and a character reference decodes, with the backslash winning where
/// both could apply. `a\&b` is `a&b`, `a&amp;b` is `a&b`, and a backslash
/// before a non-punctuation character stays literal.
pub(crate) fn decode_label(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if bytes.get(i + 1).is_some_and(|b| b.is_ascii_punctuation()) => {
                out.push(bytes[i + 1] as char);
                i += 2;
            }
            b'&' => match entities::scan_entity(&raw[i + 1..]) {
                Some((decoded, len)) => {
                    out.push_str(&decoded);
                    i += 1 + len;
                }
                None => {
                    out.push('&');
                    i += 1;
                }
            },
            _ => {
                let ch = raw[i..].chars().next().expect("a byte inside a char");
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

/// Cleans a link destination: trims whitespace, decodes entities, then
/// removes backslash escapes.
pub(crate) fn clean_url(url: &str) -> Cow<'_, str> {
    // The trim follows the reference's `cmark_isspace`, whose class is
    // the spec's whitespace definition: vertical tab and form feed are
    // whitespace and trim away.
    let trimmed =
        url.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\x0B' | '\x0C' | '\r' | '\n'));
    unescape_all(trimmed)
}

/// Cleans a link title: removes the surrounding quotes when present, then
/// decodes entities and removes backslash escapes.
pub(crate) fn clean_title(title: &str) -> Option<Cow<'_, str>> {
    let bytes = title.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let inner = match (bytes.first(), bytes.last()) {
        (Some(&b'\''), Some(&b'\'')) | (Some(&b'('), Some(&b')')) | (Some(&b'"'), Some(&b'"'))
            if bytes.len() >= 2 =>
        {
            &title[1..title.len() - 1]
        }
        _ => title,
    };
    Some(unescape_all(inner))
}

/// Cleans an autolink destination: trims, prepends `mailto:` for email
/// autolinks, then decodes entities.
fn clean_autolink(url: &str, is_email: bool) -> Cow<'_, str> {
    // The trim follows the reference's `cmark_isspace`, whose class is
    // the spec's whitespace definition: vertical tab and form feed are
    // whitespace and trim away.
    let trimmed =
        url.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\x0B' | '\x0C' | '\r' | '\n'));
    let decoded = entities::unescape_html_f(trimmed);
    if is_email {
        Cow::Owned(format!("mailto:{decoded}"))
    } else {
        decoded
    }
}

/// Removes backslashes that escape ASCII punctuation, copying the text
/// between them a run at a time; text without one comes back borrowed.
fn unescape_backslashes(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut run = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && is_ascii_punct_byte(bytes[i + 1]) {
            // Both bytes are ASCII, so the run ends on a boundary.
            out.push_str(&text[run..i]);
            out.push(char::from(bytes[i + 1]));
            i += 2;
            run = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&text[run..]);
    Cow::Owned(out)
}

/// Decodes entities, then removes backslash escapes; text holding
/// neither comes back borrowed.
fn unescape_all(text: &str) -> Cow<'_, str> {
    let decoded = entities::unescape_html_f(text);
    match unescape_backslashes(&decoded) {
        Cow::Borrowed(_) => decoded,
        Cow::Owned(unescaped) => Cow::Owned(unescaped),
    }
}

/// Scans a URI autolink body (after `<`). Returns the length including
/// the closing `>`.
fn scan_autolink_uri(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    // scheme: one letter, then one to thirty-one letters, digits, dots,
    // pluses or minuses.
    if !bytes.get(i).is_some_and(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    i += 1;
    let mut scheme_len = 1usize;
    while i < len
        && scheme_len < 32
        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'+' | b'-'))
    {
        i += 1;
        scheme_len += 1;
    }
    if scheme_len < 2 || bytes.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    while i < len && !matches!(bytes[i], b'<' | b'>') && bytes[i] > 0x20 {
        i += 1;
    }
    if bytes.get(i) == Some(&b'>') {
        Some(i + 1 - start)
    } else {
        None
    }
}

/// Scans an email autolink body (after `<`). Returns the length including
/// the closing `>`.
fn scan_autolink_email(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let is_email_char = |b: u8| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'.' | b'!'
                    | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'/'
                    | b'='
                    | b'?'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'{'
                    | b'|'
                    | b'}'
                    | b'~'
                    | b'-'
            )
    };
    let mut i = start;
    while i < len && is_email_char(bytes[i]) {
        i += 1;
    }
    if i == start || bytes.get(i) != Some(&b'@') {
        return None;
    }
    i += 1;
    // One or more domain labels, each `label = [a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?`,
    // separated by dots.
    loop {
        i = scan_email_domain_label(bytes, i)?;
        if bytes.get(i) == Some(&b'.') {
            i += 1;
        } else {
            break;
        }
    }
    if bytes.get(i) != Some(&b'>') {
        return None;
    }
    Some(i + 1 - start)
}

/// Scans one domain label of an email autolink.
fn scan_email_domain_label(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    if !bytes.get(i).is_some_and(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    i += 1;
    let mut run = 0usize;
    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') && run < 62 {
        i += 1;
        run += 1;
    }
    if run >= 2 && bytes[i - 1] == b'-' {
        // The label must end in an alphanumeric, not a hyphen: back up one.
        i -= 1;
    }
    Some(i)
}

/// Scans an HTML comment body (after `<!--`). Returns the length of the
/// body, excluding the `<!--` prefix and `-->` suffix.
fn scan_html_comment(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    while i < len {
        // Runs of non-dash non-NUL characters, a dash followed by a
        // non-dash, or two dashes followed by anything but `>`. A NUL
        // byte is not comment content in the reference scanner.
        if bytes[i] == 0 {
            return None;
        }
        if bytes[i] != b'-' {
            while i < len && bytes[i] != b'-' && bytes[i] != 0 {
                i += 1;
            }
        } else if bytes[i] == b'-' && bytes.get(i + 1) == Some(&b'-') {
            match bytes.get(i + 2) {
                Some(&b'>') => return Some(i - start),
                // `--` followed by any other byte (a dash included) is
                // comment content, as in the reference scanner.
                Some(&b) if b != 0 => i += 3,
                _ => return None,
            }
        } else if bytes.get(i + 1).is_some_and(|&b| b != b'-' && b != 0) {
            i += 2;
        } else {
            // A dash at end of input.
            return None;
        }
    }
    None
}

/// Scans a processing instruction body (after `<?`). Returns the body's
/// length, excluding the `?>` suffix.
fn scan_html_pi(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    while i < len {
        // A NUL byte cannot appear in the instruction body.
        if bytes[i] == 0 {
            return None;
        }
        if bytes[i] == b'?' {
            if bytes.get(i + 1) == Some(&b'>') {
                return Some(i - start);
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    // An unterminated instruction matches only at end of input; the
    // caller's fit check then rejects it.
    Some(i - start)
}

/// Scans an HTML declaration body (after `<!`). Returns the body's length,
/// excluding the `>` suffix.
fn scan_html_declaration(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    while i < len && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    if i == start {
        return None;
    }
    // The declaration body stops at `>` and cannot contain a NUL byte.
    while i < len && bytes[i] != b'>' {
        if bytes[i] == 0 {
            return None;
        }
        i += 1;
    }
    Some(i - start)
}

/// Scans a CDATA body (after `<![`). Returns the length of the body the
/// reference's scanner takes, `None` when the text does not go on with
/// `CDATA[`. The body stops at the closing `]]>`, which the scan does
/// not check for: it stops as well where the text ends first, so the
/// caller's fit check is what tells a closed section from an unclosed
/// one, and an unclosed one says that every later opener is unclosed
/// too.
fn scan_html_cdata(bytes: &[u8], start: usize) -> Option<usize> {
    const PREFIX: &[u8] = b"CDATA[";
    if bytes.len() < start + PREFIX.len() || &bytes[start..start + PREFIX.len()] != PREFIX {
        return None;
    }
    let mut i = start + PREFIX.len();
    let len = bytes.len();
    // Runs of bytes that are no `]`, a `]` before a byte that is no
    // `]`, and `]]` before a byte that is no `>`. A NUL byte is not
    // section content in the reference scanner; it ends the body like
    // the end of the text does, so the body is measured as if the text
    // ended there.
    while i < len {
        if bytes[i] == 0 {
            return Some(len - start);
        }
        if bytes[i] != b']' {
            while i < len && bytes[i] != b']' && bytes[i] != 0 {
                i += 1;
            }
        } else if bytes.get(i + 1) == Some(&b']') {
            match bytes.get(i + 2) {
                Some(&b'>') => return Some(i - start),
                Some(&b) if b != 0 => i += 3,
                _ => return Some(len - start),
            }
        } else if bytes.get(i + 1).is_some_and(|&b| b != b']' && b != 0) {
            i += 2;
        } else {
            return Some(len - start);
        }
    }
    Some(len - start)
}

/// Scans an HTML open or close tag, inline or at the start of an HTML
/// block of type 7. Returns the length from the byte after `<` through
/// the closing `>`.
pub(crate) fn scan_html_tag(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    if bytes.get(i) == Some(&b'/') {
        // Close tag: `/` tagname spacechar* `>`.
        i += 1;
        i += scan_tagname(bytes, i)?;
        i += count_html_space(bytes, i);
        if bytes.get(i) == Some(&b'>') {
            return Some(i + 1 - start);
        }
        return None;
    }
    // Open tag: tagname attribute* spacechar* `/`? `>`.
    i += scan_tagname(bytes, i)?;
    loop {
        let save = i;
        let spaces = count_html_space(bytes, i);
        if spaces == 0 {
            break;
        }
        i += spaces;
        match scan_attribute_name(bytes, i) {
            Some(name_len) => {
                i += name_len;
                // An optional value specification.
                let before_value = i;
                i += count_html_space(bytes, i);
                if bytes.get(i) == Some(&b'=') {
                    i += 1;
                    i += count_html_space(bytes, i);
                    match scan_attribute_value(bytes, i) {
                        Some(value_len) => i += value_len,
                        None => i = before_value,
                    }
                } else {
                    i = before_value;
                }
            }
            None => {
                // The spaces belong to the tag's trailing whitespace.
                i = save;
                break;
            }
        }
    }
    i += count_html_space(bytes, i);
    if bytes.get(i) == Some(&b'/') {
        i += 1;
    }
    if bytes.get(i) == Some(&b'>') {
        Some(i + 1 - start)
    } else {
        None
    }
}

/// Scans a tag name: a letter, then letters, digits or hyphens.
fn scan_tagname(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    if !bytes.get(i).is_some_and(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    i += 1;
    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    Some(i - start)
}

/// Counts HTML whitespace (` \t\v\f\r\n`) from `start`.
fn count_html_space(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\r' | b'\n') {
        i += 1;
    }
    i - start
}

/// Scans an attribute name: a letter, `:` or `_`, then name characters.
fn scan_attribute_name(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    if !bytes
        .get(i)
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b':' || *b == b'_')
    {
        return None;
    }
    i += 1;
    while i < len
        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b':' | b'.' | b'_' | b'-'))
    {
        i += 1;
    }
    Some(i - start)
}

/// Scans an attribute value: unquoted, single-quoted or double-quoted.
fn scan_attribute_value(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    match bytes.get(start) {
        Some(&q @ (b'"' | b'\'')) => {
            let mut i = start + 1;
            while i < len && bytes[i] != q && bytes[i] != 0 {
                i += 1;
            }
            if i < len && bytes[i] == q {
                Some(i + 1 - start)
            } else {
                None
            }
        }
        Some(_) => {
            let mut i = start;
            while i < len
                && !matches!(
                    bytes[i],
                    b' ' | b'\t'
                        | b'\x0B'
                        | b'\x0C'
                        | b'\r'
                        | b'\n'
                        | b'\0'
                        | b'"'
                        | b'\''
                        | b'='
                        | b'<'
                        | b'>'
                        | b'`'
                )
            {
                i += 1;
            }
            if i == start { None } else { Some(i - start) }
        }
        None => None,
    }
}

/// The UTF-8 continuation bytes, `0x80` through `0xBF`: the flanking
/// walk steps over them to reach a character's first byte. Built at
/// compile time, so a parse copies the table instead of computing it.
const CONTINUATION_BYTES: [bool; 256] = {
    let mut table = [false; 256];
    let mut byte = 0x80;
    while byte < 0xC0 {
        table[byte] = true;
        byte += 1;
    }
    table
};

/// Which ASCII bytes can start a special inline construct.
const SPECIAL_CHARS: [bool; 256] = {
    let mut table = [false; 256];
    table[b'\n' as usize] = true;
    table[b'\r' as usize] = true;
    table[b'!' as usize] = true;
    table[b'&' as usize] = true;
    table[b'*' as usize] = true;
    table[b'<' as usize] = true;
    table[b'[' as usize] = true;
    table[b'\\' as usize] = true;
    table[b']' as usize] = true;
    table[b'_' as usize] = true;
    table[b'`' as usize] = true;
    table
};

#[cfg(test)]
mod find_stop_tests {
    use super::{SPECIAL_CHARS, find_stop};

    /// Every placement of up to two stops in texts around the word
    /// size, from every start, against a byte-at-a-time search.
    #[test]
    fn agrees_with_a_byte_at_a_time_search() {
        let mut edges = [false; 256];
        edges[0] = true;
        edges[0xFF] = true;
        edges[usize::from(b'*')] = true;
        for stops in [SPECIAL_CHARS, edges] {
            let first = (0..=255u8).find(|&byte| stops[usize::from(byte)]).unwrap();
            let last = (0..=255u8)
                .rev()
                .find(|&byte| stops[usize::from(byte)])
                .unwrap();
            for fill in [b'a', 0x01, 0xFE, b' '] {
                for len in 0..20 {
                    for one in 0..=len {
                        for two in one..=len {
                            let mut bytes = vec![fill; len];
                            if one < len {
                                bytes[one] = first;
                            }
                            if two < len {
                                bytes[two] = last;
                            }
                            for from in 0..=len {
                                let naive = (from..len)
                                    .find(|&at| stops[usize::from(bytes[at])])
                                    .unwrap_or(len);
                                assert_eq!(
                                    find_stop(&bytes, from, &stops),
                                    naive,
                                    "{bytes:?} from {from}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod memo_generation_tests {
    use super::{InlineSession, Kind, PLAIN_DISPATCH, Parser};
    use std::collections::HashMap;

    /// A session keeps one backtick memo for every leaf block it parses,
    /// told apart by a generation counter. A long-lived session passes
    /// any count of leaves, so a code span must still close after the
    /// counter outgrows the bits a memo entry keeps for it, and after
    /// those bits wrap around.
    #[test]
    fn code_spans_close_whatever_the_session_has_parsed_before() {
        let defs = HashMap::new();
        let dispatch = PLAIN_DISPATCH;
        let mut session = InlineSession::default();
        for start in [0, (1 << 24) - 3, (1 << 32) - 3, u64::MAX - 3] {
            session.memo_gen = start;
            for _ in 0..6 {
                // The unclosed run scans to the end and fills the memo;
                // the single backticks after it must still pair.
                let mut parser = Parser::begin(
                    &mut session,
                    "``` x `y`",
                    &defs,
                    None,
                    &dispatch,
                    crate::span::Span::default(),
                );
                parser.run();
                let code = parser
                    .pool
                    .iter()
                    .any(|cell| matches!(cell.kind, Kind::Code(text) if text.get("") == "y"));
                parser.give_back(&mut session);
                assert!(code, "no code span after generation {}", session.memo_gen);
            }
        }
    }
}

#[cfg(test)]
mod attach_tests {
    use super::{Cell, Kind, Txt, attach_pool};
    use crate::arena::Arena;
    use crate::node::Node;
    use crate::parser::SpanMap;
    use crate::span::Span;

    /// A cell over `start..end` of the inline text, linked by hand.
    fn cell(kind: Kind<'_>, start: u32, end: u32) -> Cell<'_> {
        Cell {
            alive: true,
            kind,
            prev: None,
            next: None,
            first_child: None,
            last_child: None,
            parent: None,
            start,
            end,
        }
    }

    /// Attaches `pool`, whose list starts at cell 0, under a paragraph
    /// of `input` and returns the arena and the paragraph.
    fn attach<'a>(pool: &mut [Cell<'a>], input: &'a str) -> (Arena<'a>, crate::arena::NodeId) {
        let mut arena = Arena::new();
        let paragraph = arena.alloc(Node::Paragraph, Span::new(0, input.len()));
        attach_pool(
            pool,
            &mut [],
            "",
            &mut [],
            Some(0),
            true,
            input,
            input,
            &mut arena,
            paragraph,
            None,
            SpanMap::Linear(0),
            &mut Vec::new(),
            &mut Vec::new(),
        );
        (arena, paragraph)
    }

    #[test]
    fn a_container_span_widens_over_a_child_past_its_own_range() {
        // A container whose own range ends before its child's: the walk
        // widens it as its list ends, and the widening reaches the
        // container's own parent too.
        let input = "*a*bc";
        let mut pool = vec![
            cell(Kind::Strong, 0, 2),
            cell(Kind::Emph, 0, 3),
            cell(Kind::Text(Txt::Slice("abc")), 1, 5),
        ];
        pool[0].first_child = Some(1);
        pool[0].last_child = Some(1);
        pool[1].parent = Some(0);
        pool[1].first_child = Some(2);
        pool[1].last_child = Some(2);
        pool[2].parent = Some(1);
        let (arena, paragraph) = attach(&mut pool, input);
        let [strong] = arena.children(paragraph) else {
            panic!("one node under the paragraph");
        };
        let [emph] = arena.children(*strong) else {
            panic!("one node under the strong emphasis");
        };
        assert_eq!(arena.span(*emph), Span::new(0, 5));
        assert_eq!(arena.span(*strong), Span::new(0, 5));
        assert_eq!(arena.parent(*emph), Some(*strong));
    }

    #[test]
    fn an_escape_dissolves_into_its_list_and_widens_it() {
        // An escaped character's wrapper leaves its character among
        // its siblings, and its range, backslash included, counts
        // toward the container's.
        let input = "\\*b*";
        let mut pool = vec![
            cell(Kind::Emph, 2, 4),
            cell(Kind::Escaped, 0, 2),
            cell(Kind::Text(Txt::Slice("*")), 1, 2),
            cell(Kind::Text(Txt::Slice("b")), 2, 3),
        ];
        pool[0].first_child = Some(1);
        pool[0].last_child = Some(3);
        pool[1].parent = Some(0);
        pool[1].next = Some(3);
        pool[1].first_child = Some(2);
        pool[1].last_child = Some(2);
        pool[2].parent = Some(1);
        pool[3].parent = Some(0);
        pool[3].prev = Some(1);
        let (arena, paragraph) = attach(&mut pool, input);
        let [emph] = arena.children(paragraph) else {
            panic!("one node under the paragraph");
        };
        assert_eq!(arena.span(*emph), Span::new(0, 4));
        let kids = arena.children(*emph);
        assert_eq!(
            kids.len(),
            2,
            "the wrapper's character and the text after it"
        );
        assert!(matches!(arena.kind(kids[0]), Node::Text(text) if text == "*"));
        assert!(matches!(arena.kind(kids[1]), Node::Text(text) if text == "b"));
        assert!(kids.iter().all(|&kid| arena.parent(kid) == Some(*emph)));
    }
}

#[cfg(test)]
mod txt_tests {
    use super::{Txt, keep_owned};

    #[test]
    fn an_owned_text_is_a_range_that_shortens_and_splits_in_place() {
        let mut owned = String::from("before");
        let text = keep_owned(&mut owned, "é and ü");
        assert!(matches!(text, Txt::Owned(6, 15)));
        assert_eq!(text.get(&owned), "é and ü");
        assert_eq!(text.len(), 9);
        assert_eq!(text.slice(), None);
        assert_eq!(text.truncated(2).get(&owned), "é");
        assert_eq!(text.without_front(2).get(&owned), " and ü");
        assert_eq!(text.without_front(2).truncated(4).get(&owned), " and");
        // Taking from one end leaves the other where it was.
        assert!(matches!(text.truncated(0), Txt::Owned(6, 6)));
        assert!(matches!(text.without_front(9), Txt::Owned(15, 15)));
    }

    #[test]
    fn a_slice_stays_a_slice_of_what_it_borrowed() {
        let input = "a *b* c";
        let text = Txt::Slice(&input[2..5]);
        assert_eq!(text.get(""), "*b*");
        assert_eq!(text.slice(), Some("*b*"));
        let inner = text.without_front(1).truncated(1);
        assert_eq!(inner.get(""), "b");
        assert!(std::ptr::eq(inner.get("").as_ptr(), input[3..].as_ptr()));
    }
}
