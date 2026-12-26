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
use std::collections::{BTreeMap, HashMap};

use crate::node::{LinkDef, Node};
use crate::parser::gathered::within;
pub(crate) use entities::{unescape, unescape_html_f};
use unicode::{is_ascii_punct_byte, is_punct_or_symbol, is_space};

/// CommonMark left- and right-flanking predicates for a delimiter run bounded
/// by `before_char` and `after_char`.
fn flanking(before_char: Option<char>, after_char: Option<char>) -> (bool, bool) {
    let before_space = before_char.is_some_and(is_space);
    let after_space = after_char.is_some_and(is_space);
    let before_punct = before_char.is_some_and(is_punct_or_symbol);
    let after_punct = after_char.is_some_and(is_punct_or_symbol);
    let left = !after_space && (!after_punct || before_space || before_punct);
    let right = !before_space && (!before_punct || after_space || after_punct);
    (left, right)
}

/// The longest link label the inline phase will scan.
const MAX_LINK_LABEL_LENGTH: usize = 1000;

/// Compact 4-byte optional index (`u32::MAX` = `None`) for inline pool
/// and delimiter links, avoiding `Option<u32>` tag padding.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OptId(u32);

impl OptId {
    const NONE: Self = Self(u32::MAX);

    #[inline(always)]
    const fn some(id: u32) -> Self {
        debug_assert!(id < u32::MAX);
        Self(id)
    }

    #[inline(always)]
    const fn from_option(opt: Option<u32>) -> Self {
        match opt {
            Some(id) => Self::some(id),
            None => Self::NONE,
        }
    }

    #[inline(always)]
    const fn get(self) -> Option<u32> {
        if self.0 == u32::MAX {
            None
        } else {
            Some(self.0)
        }
    }

    #[inline(always)]
    const fn is_some(self) -> bool {
        self.0 != u32::MAX
    }

    #[inline(always)]
    const fn is_none(self) -> bool {
        self.0 == u32::MAX
    }

    #[inline(always)]
    const fn eq_id(self, id: u32) -> bool {
        self.0 == id
    }
}

/// An inline node in the parser's working pool.
#[derive(Clone, Copy)]
struct Cell<'a> {
    kind: Kind<'a>,
    prev: OptId,
    next: OptId,
    first_child: OptId,
    last_child: OptId,
    /// The container holding this cell, if any; lets `unlink` repair the
    /// container's child endpoints in constant time.
    parent: OptId,
    /// The cell's byte range in the block's inline text (not the source
    /// document: the offset mapping to source coordinates happens when
    /// the pool is attached to the tree). Containers' ranges cover their
    /// delimiters; break cells cover the trimmed whitespace and the
    /// line ending they stand for.
    start: u32,
    end: u32,
    alive: bool,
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
    /// Native GFM strikethrough (`~foo~` / `~~foo~~`) on the one-call
    /// fast path (decision 0099); zero heap allocation.
    #[cfg(feature = "native-gfm")]
    Strike,
    /// Native GFM `www.` autolink borrowing the matched domain/path slice
    /// directly from the leaf text (zero `format!("http://...")` heap
    /// allocation on the one-call fast path).
    #[cfg(feature = "native-gfm")]
    WwwLink(Txt<'a>),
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
const _: () = {
    assert!(!std::mem::needs_drop::<Cell<'static>>());
    assert!(std::mem::size_of::<Cell<'static>>() <= 56);
};

/// Appends `text` to `owned` and returns its range there.
fn keep_owned(owned: &mut String, text: &str) -> Txt<'static> {
    let start = owned.len();
    owned.push_str(text);
    let range = |at: usize| u32::try_from(at).expect("inline text is at most 4 GiB");
    Txt::Owned(range(start), range(owned.len()))
}

const DELIM_EXT_NONE: u16 = u16::MAX;
#[cfg(feature = "native-gfm")]
const DELIM_EXT_NATIVE_STRIKE: u16 = u16::MAX - 1;
const DELIM_EXT_OVERFLOW: u16 = u16::MAX - 2;
const DELIM_EXT_MAX_INTERNED: usize = (u16::MAX - 3) as usize;
const DELIM_QUOTE_NONE: u16 = u16::MAX;
const DELIM_QUOTE_OVERFLOW: u16 = u16::MAX - 1;
const DELIM_QUOTE_MAX_INTERNED: usize = (u16::MAX - 2) as usize;
/// Distinct-entry count above which delimiter interning switches from an
/// inline linear scan (`< 8` entries, zero heap allocation) to `BTreeMap`.
const DELIM_INTERN_INDEX_THRESHOLD: usize = 8;

/// Unified key type so all cold delimiter lookup maps share a single
/// `BTreeMap` monomorphization (`O(log N)` worst-case, collision-safe).
/// Kept to three variants (`Int`, `Named`, `Quote`) with insert/get/clear
/// only so WebAssembly avoids extra `BTreeMap` delete/rebalance code.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum DelimMapKey {
    /// Interned bottom (`tag = 0`) or interned opener head (`tag = 1`).
    Int(u8, u32),
    /// Interned ext (`tag = 0`), overflow bottom (`tag = 1`), or overflow
    /// opener head (`tag = 2`).
    Named(u8, u8, u8, crate::extension::Name),
    Quote(&'static str, &'static str),
}

const DELIM_KEY_INT_BOTTOM: u8 = 0;
const DELIM_KEY_INT_OPENER: u8 = 1;
const DELIM_KEY_NAMED_EXT: u8 = 0;
const DELIM_KEY_NAMED_BOTTOM: u8 = 1;
const DELIM_KEY_NAMED_OPENER: u8 = 2;

#[inline(always)]
const fn ext_bottom_key(ch: u8, ext_idx: u16, slot: u8) -> u32 {
    ((ch as u32) << 24) | ((slot as u32) << 16) | (ext_idx as u32)
}

const DELIM_FLAG_CAN_OPEN: u8 = 1 << 0;
const DELIM_FLAG_CAN_CLOSE: u8 = 1 << 1;
const DELIM_FLAG_REMOVED: u8 = 1 << 2;

/// One emphasis delimiter run (28-byte POD, `!needs_drop`).
///
/// Extension delimiter kinds and quote replacement pairs are deduplicated
/// by distinct value in [`InlineSession::delim_exts`] and
/// [`InlineSession::delim_quotes`] so delimiter runs never clone or drop
/// `Name` (`Arc<str>`).
#[derive(Clone, Copy)]
pub(crate) struct DelimCell {
    /// The position in the input the run starts at.
    position: u32,
    length: u32,
    /// The text node holding the delimiter characters.
    node: u32,
    prev: OptId,
    next: OptId,
    /// Index into `InlineSession::delim_exts`, [`DELIM_EXT_NATIVE_STRIKE`],
    /// [`DELIM_EXT_OVERFLOW`], or [`DELIM_EXT_NONE`].
    ext_idx: u16,
    /// Index into `InlineSession::delim_quotes`, [`DELIM_QUOTE_OVERFLOW`],
    /// or [`DELIM_QUOTE_NONE`].
    quote_idx: u16,
    ch: u8,
    flags: u8,
}

const _: () = {
    assert!(std::mem::size_of::<DelimCell>() <= 32);
    assert!(!std::mem::needs_drop::<DelimCell>());
};

impl DelimCell {
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    const fn new(
        ch: u8,
        can_open: bool,
        can_close: bool,
        length: usize,
        position: usize,
        node: u32,
        ext_idx: u16,
        quote_idx: u16,
    ) -> Self {
        let mut flags = 0u8;
        if can_open {
            flags |= DELIM_FLAG_CAN_OPEN;
        }
        if can_close {
            flags |= DELIM_FLAG_CAN_CLOSE;
        }
        Self {
            position: position as u32,
            length: length as u32,
            node,
            prev: OptId::NONE,
            next: OptId::NONE,
            ext_idx,
            quote_idx,
            ch,
            flags,
        }
    }

    #[inline(always)]
    const fn can_open(self) -> bool {
        (self.flags & DELIM_FLAG_CAN_OPEN) != 0
    }

    #[inline(always)]
    const fn can_close(self) -> bool {
        (self.flags & DELIM_FLAG_CAN_CLOSE) != 0
    }

    #[inline(always)]
    const fn is_ext(self) -> bool {
        self.ext_idx != DELIM_EXT_NONE
    }

    #[inline(always)]
    const fn has_quote(self) -> bool {
        self.quote_idx != DELIM_QUOTE_NONE
    }

    #[inline(always)]
    const fn is_active(self) -> bool {
        (self.flags & DELIM_FLAG_REMOVED) == 0
    }
}

/// The delimiter stack, a doubly-linked list walked from the tail.
struct DelimList {
    cells: Vec<DelimCell>,
    last: OptId,
}

impl Default for DelimList {
    fn default() -> Self {
        Self {
            cells: Vec::new(),
            last: OptId::NONE,
        }
    }
}

impl DelimList {
    /// The text node of the last run on the stack.
    fn last_node(&self) -> Option<u32> {
        self.last.get().map(|id| self.cells[id as usize].node)
    }

    fn push(&mut self, mut cell: DelimCell) -> Option<u32> {
        let len = self.cells.len();
        if len >= u32::MAX as usize {
            return None;
        }
        let id = len as u32;
        cell.prev = self.last;
        cell.next = OptId::NONE;
        self.cells.push(cell);
        if let Some(prev) = self.last.get() {
            self.cells[prev as usize].next = OptId::some(id);
        }
        self.last = OptId::some(id);
        Some(id)
    }

    fn remove(&mut self, id: u32) {
        let (prev, next) = {
            let cell = &mut self.cells[id as usize];
            cell.flags |= DELIM_FLAG_REMOVED;
            (cell.prev, cell.next)
        };
        if let Some(p) = prev.get() {
            self.cells[p as usize].next = next;
        }
        if let Some(n) = next.get() {
            self.cells[n as usize].prev = prev;
        }
        if self.last.eq_id(id) {
            self.last = prev;
        }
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

/// Flat zero-allocation-per-label buffer for recording candidate reference
/// labels during incremental Phase-2 inline parsing. Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[derive(Default)]
pub struct RefLabelBuf {
    bytes: String,
    spans: Vec<(u32, u32)>,
}

#[cfg(feature = "_incremental-seam")]
impl RefLabelBuf {
    /// Clears recorded labels while keeping buffer capacities.
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.spans.clear();
    }

    /// Appends one normalized candidate label without allocating a `String`.
    pub fn push(&mut self, label: &str) {
        let start = self.bytes.len() as u32;
        self.bytes.push_str(label);
        let end = self.bytes.len() as u32;
        self.spans.push((start, end));
    }

    /// Whether any labels were recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// Sorts and deduplicates recorded labels in place.
    pub fn sort_and_dedup(&mut self) {
        let bytes = &self.bytes;
        self.spans.sort_unstable_by(|&(a0, a1), &(b0, b1)| {
            bytes[a0 as usize..a1 as usize].cmp(&bytes[b0 as usize..b1 as usize])
        });
        self.spans.dedup_by(|&mut (a0, a1), &mut (b0, b1)| {
            bytes[a0 as usize..a1 as usize] == bytes[b0 as usize..b1 as usize]
        });
    }

    /// Iterates recorded label slices.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &str> {
        let bytes = &self.bytes;
        self.spans
            .iter()
            .map(move |&(s, e)| &bytes[s as usize..e as usize])
    }

    /// Releases oversized capacities after cold open or bulk rebuilds.
    pub fn trim_to_normal(&mut self) {
        if self.bytes.capacity() > 4096 {
            self.bytes = String::new();
        }
        if self.spans.capacity() > 256 {
            self.spans = Vec::new();
        }
    }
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
    /// The session whose buffers this parse works in, in place: the
    /// owned text and extension nodes of the pool's cells, the
    /// delimiter and bracket stacks, the backtick memo and the label
    /// buffer, which borrow nothing from the text, so they stay where
    /// they are rather than move out for each leaf block and back.
    session: &'defs mut InlineSession,
    /// Whether any cell was made outside the output list: a container
    /// or a child of one. Until then the pool is one flat list, and
    /// no container's range needs widening over its children.
    nested: bool,
    /// Latched when `pool.len()` reaches the `u32` cell index cap; causes
    /// `Parser::run` to abort cleanly into a literal fallback without panicking.
    cell_cap_hit: bool,
    /// The first and last nodes of the output list.
    head: Option<u32>,
    tail: Option<u32>,
    /// How many brackets, from the bottom of the stack, stand before a
    /// link that has closed. None of them opens a link again, because
    /// no link holds another at any depth; an image bracket among them
    /// still opens its image. The reference implementation keeps one
    /// flag, which the next `[` clears for the brackets below it too
    /// (decision 0096).
    dead_link_openers: usize,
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
    /// This leaf block's generation in the session's backtick memo.
    memo_gen: u64,
    /// Whether a code-span scan has run to the end of this subject
    /// without finding a closer; only then do memo entries prove
    /// absence, exactly as the reference parser gates them.
    scanned_for_backticks: bool,
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    link_defs: LinkDefsSource<'defs, 'a>,
    #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
    link_defs: &'defs HashMap<String, LinkDef<'a>>,
    #[cfg(feature = "stage1")]
    external_budget: Option<&'ext dyn ReferenceBudget>,
    #[cfg(feature = "_incremental-seam")]
    ref_observer: Option<&'defs mut RefLabelBuf>,
    /// How many bytes of bracket groups this text may still offer the
    /// extensions' hooks (see [`BRACKET_OFFERS`]).
    bracket_budget: usize,
    /// The span of the leaf block whose inline text this is; the span
    /// recorded for problems found at inline level, since inline nodes
    /// keep no spans of their own.
    block_span: crate::span::Span,
    /// Problems noticed while parsing this block's inline content,
    /// drained by the caller after `run`.
    problems: Vec<crate::problems::Problem>,
    /// Whether unresolved references format and push diagnostic entries
    /// into `problems`. Disabled on one-call HTML paths where problems
    /// are discarded, while keeping bracket recovery and reference
    /// budgets identical.
    #[cfg(any(
        not(target_family = "wasm"),
        feature = "native-gfm",
        feature = "stage1"
    ))]
    collect_problems: bool,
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
    /// Cached line end for the native GFM autolink scanner (avoids
    /// allocating `line_breaks` while staying O(N) on multi-URL lines).
    #[cfg(feature = "native-gfm")]
    native_line_end: usize,
    /// Whether the current native-GFM leaf may contain a `ww` or `:/`
    /// autolink bigram, where its dispatch ends a text run; when
    /// `false`, no autolink is tried.
    #[cfg(feature = "native-gfm")]
    native_has_bigram: bool,
    /// Active native GFM inline bits (`STRIKETHROUGH` and/or `AUTOLINK`) for
    /// this leaf parse; `GfmMask::NONE` on the standard extension/CM paths.
    #[cfg(feature = "native-gfm")]
    gfm_mask: crate::prepared::GfmMask,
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
    /// Deduplicated extension delimiter kind names indexed by `DelimCell::ext_idx`.
    delim_exts: Vec<crate::extension::Name>,
    /// Overflow extension delimiter kind names keyed by `DelimList` cell id.
    delim_ext_overflow: Vec<(u32, crate::extension::Name)>,
    /// Deduplicated extension quote pairs indexed by `DelimCell::quote_idx`.
    delim_quotes: Vec<(&'static str, &'static str)>,
    /// Overflow extension quote pairs keyed by `DelimList` cell id.
    delim_quote_overflow: Vec<(u32, (&'static str, &'static str))>,
    /// Cold deterministic `O(log N)` lookup index shared by `delim_exts` and
    /// `delim_quotes` once either reaches `DELIM_INTERN_INDEX_THRESHOLD`.
    delim_index: BTreeMap<DelimMapKey, usize>,
    /// Whether `delim_exts` has been backfilled into `delim_index`.
    delim_ext_indexed: bool,
    /// Whether `delim_quotes` has been backfilled into `delim_index`.
    delim_quote_indexed: bool,
    #[cfg(test)]
    delim_ext_cap: Option<usize>,
    #[cfg(test)]
    delim_quote_cap: Option<usize>,
    #[cfg(test)]
    cell_cap: Option<usize>,
    brackets: Vec<Bracket>,
    /// The furthest position of each length of backtick run seen while
    /// scanning for code-span closers, as in the reference parser's memo
    /// table (which keeps the latest instead; see the scanner), with the
    /// recording call's generation in the high bits. Entries persist
    /// across scans, including successful ones that exited early, which
    /// is what the reference implementation does; the generation makes
    /// entries from earlier subjects read as "never seen" without
    /// re-zeroing the table.
    backticks_memo: Vec<u64>,
    /// The generation of the leaf block parsed last.
    memo_gen: u64,
    /// Scratch buffer reused for normalized link-label lookups.
    label_scratch: String,
    /// Literal-span scans of the leaf block being parsed that found no
    /// closer: for each trigger byte, run length and rule set, the
    /// position after which no closer exists. The closer test does not
    /// depend on the opener, so any later opener of the same key fails
    /// at once, which keeps a paragraph of unclosed openers linear (see
    /// `literal_span`).
    literal_failed: Vec<(u32, usize)>,
    /// The attach walk's stack, reused across leaf blocks.
    attach: Vec<AttachFrame>,
    /// The attach walk's nodes made for lists not yet ended, reused
    /// likewise.
    made: Vec<crate::arena::NodeId>,
    /// The one-call HTML path's walk stack, reused likewise.
    walk: Vec<Walk>,
    /// A run of adjacent text the one-call walk hands its sink to
    /// link, joined (decision 0092).
    #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
    run: String,
    /// The links' fields, kept out of their cells; empty between leaf
    /// blocks like the pool.
    links: Vec<crate::node::LinkData<'static>>,
    /// The text of the pool's owned text cells, each a range of it (see
    /// [`Txt::Owned`]).
    owned: String,
    /// The nodes of the pool's extension cells, by the number each cell
    /// holds; a node leaves when its cell is attached.
    #[cfg(feature = "_incremental-seam")]
    exts: Vec<Option<crate::extension::ExtNode>>,
    /// The nodes of the pool's extension cells, by the number each cell
    /// holds; a node leaves when its cell is attached.
    #[cfg(not(feature = "_incremental-seam"))]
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
    /// Reusable buffer for merging adjacent decoded text cells during
    /// the native GFM streaming email pass (0 warm allocs).
    #[cfg(feature = "native-gfm")]
    email_buf: String,
}

/// Thread-independent reference-expansion budget hook used by external
/// callers (such as `zmark-parallel`) to perform pre-expansion atomic
/// reservations without adding threading primitives to `zmark-core`.
#[cfg(feature = "stage1")]
pub trait ReferenceBudget {
    /// Attempts to reserve `cost` bytes from the shared document budget
    /// BEFORE expanding a reference link. Returns `true` if reserved, or
    /// `false` if the remaining budget cannot cover `cost`.
    fn try_reserve(&self, cost: usize) -> bool;

    /// Returns the currently remaining budget, in bytes.
    fn remaining(&self) -> usize;
}

/// Resolution outcome returned by [`FragmentLinkDefs::resolve`]: either
/// zero-alloc byte spans inside the active `source` slice or owned fallback
/// strings for cross-page / decoded definitions. Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub enum ResolvedLinkDef {
    /// Byte spans `(start, end)` into the `source` currently being parsed.
    SrcSpans {
        /// Destination slice range in `source`.
        dest: (u32, u32),
        /// Optional title slice range in `source`.
        title: Option<(u32, u32)>,
    },
    /// Owned destination/title fallback.
    Owned(String, Option<String>),
}

/// External link-definition lookup used by `zmark-incremental`'s two-phase
/// fragment seam to avoid cloning global definition maps and to check
/// expansion byte costs BEFORE allocating destination/title strings.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub trait FragmentLinkDefs {
    /// Whether no definitions are present.
    fn is_empty(&self) -> bool;

    /// Returns `dest.len() + title.len()` for `normalized_label` without
    /// allocating or cloning payload strings.
    fn get_cost(&self, normalized_label: &str) -> Option<usize>;

    /// Resolves owned `(destination, title)` ONLY after budget reservation
    /// succeeds.
    fn get_owned(&self, normalized_label: &str) -> Option<(String, Option<String>)>;

    /// Resolves `(destination, title)` as zero-alloc `source` byte spans when
    /// available, falling back to `get_owned`.
    fn resolve(&self, normalized_label: &str) -> Option<ResolvedLinkDef> {
        self.get_owned(normalized_label)
            .map(|(d, t)| ResolvedLinkDef::Owned(d, t))
    }
}

/// Source of link reference definitions for [`Parser`] on the `stage1` or
/// `_incremental-seam` builds (zero overhead on default and HTML-only `wasm32`
/// builds).
#[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
enum LinkDefsSource<'defs, 'a> {
    Map(&'defs HashMap<String, LinkDef<'a>>),
    #[cfg(feature = "stage1")]
    Tape {
        defs: &'defs crate::stage1::parallel_seam::TapeLinkDefs,
        src: &'a str,
    },
    #[cfg(feature = "_incremental-seam")]
    External {
        ext: &'defs dyn FragmentLinkDefs,
        src: &'a str,
    },
}

#[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
impl<'defs, 'a> LinkDefsSource<'defs, 'a> {
    #[cfg(any(
        not(target_family = "wasm"),
        feature = "native-gfm",
        feature = "stage1"
    ))]
    #[inline]
    fn is_empty(&self) -> bool {
        match self {
            LinkDefsSource::Map(map) => map.is_empty(),
            #[cfg(feature = "stage1")]
            LinkDefsSource::Tape { defs, .. } => defs.is_empty(),
            #[cfg(feature = "_incremental-seam")]
            LinkDefsSource::External { ext, .. } => ext.is_empty(),
        }
    }

    /// Returns the reference-expansion byte cost (`dest.len() + title.len()`)
    /// without cloning any `String` or `Cow` payload.
    #[inline]
    fn get_cost(&self, key: &str) -> Option<usize> {
        match self {
            LinkDefsSource::Map(map) => map.get(key).map(|def| {
                def.destination.len() + def.title.as_ref().map_or(0, |title| title.len())
            }),
            #[cfg(feature = "stage1")]
            LinkDefsSource::Tape { defs, .. } => defs.get_cost(key),
            #[cfg(feature = "_incremental-seam")]
            LinkDefsSource::External { ext, .. } => ext.get_cost(key),
        }
    }

    /// Resolves `(destination, title)` ONLY after budget reservation succeeds.
    #[inline]
    fn get_parts(&self, key: &str) -> Option<(Cow<'a, str>, Option<Cow<'a, str>>)> {
        match self {
            LinkDefsSource::Map(map) => map
                .get(key)
                .map(|def| (def.destination.clone(), def.title.clone())),
            #[cfg(feature = "stage1")]
            LinkDefsSource::Tape { defs, src } => defs.get_cow(key, src),
            #[cfg(feature = "_incremental-seam")]
            LinkDefsSource::External { ext, src } => ext.resolve(key).map(|r| match r {
                ResolvedLinkDef::SrcSpans { dest, title } => (
                    Cow::Borrowed(&src[dest.0 as usize..dest.1 as usize]),
                    title.map(|(s, e)| Cow::Borrowed(&src[s as usize..e as usize])),
                ),
                ResolvedLinkDef::Owned(dest, title) => (Cow::Owned(dest), title.map(Cow::Owned)),
            }),
        }
    }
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
        self.clear_delim_tables();
    }

    /// Empties all delimiter interning, index, and overflow tables when non-empty
    /// (zero allocations on normal documents).
    #[inline]
    fn clear_delim_tables(&mut self) {
        if !self.delim_exts.is_empty() {
            self.delim_exts.clear();
        }
        if !self.delim_ext_overflow.is_empty() {
            self.delim_ext_overflow.clear();
        }
        if !self.delim_quotes.is_empty() {
            self.delim_quotes.clear();
        }
        if !self.delim_quote_overflow.is_empty() {
            self.delim_quote_overflow.clear();
        }
        if !self.delim_index.is_empty() {
            self.delim_index.clear();
        }
        self.delim_ext_indexed = false;
        self.delim_quote_indexed = false;
    }

    /// Deduplicates an extension delimiter kind name by value into
    /// `self.delim_exts`, returning `Ok(idx)` or `Err(kind)` to store in
    /// `self.delim_ext_overflow` once distinct names reach the inline cap.
    /// Switches to `BTreeMap` lookup once distinct names reach
    /// `DELIM_INTERN_INDEX_THRESHOLD` to guarantee `O(log N)` worst-case cost.
    #[inline]
    fn intern_delim_ext(
        &mut self,
        kind: crate::extension::Name,
    ) -> Result<u16, crate::extension::Name> {
        #[cfg(test)]
        let cap = self.delim_ext_cap.unwrap_or(DELIM_EXT_MAX_INTERNED);
        #[cfg(not(test))]
        let cap = DELIM_EXT_MAX_INTERNED;
        if self.delim_ext_indexed || self.delim_exts.len() >= DELIM_INTERN_INDEX_THRESHOLD {
            return self.intern_delim_ext_indexed(kind, cap);
        }
        if let Some(pos) = self.delim_exts.iter().position(|n| *n == kind) {
            return Ok(pos as u16);
        }
        if self.delim_exts.len() >= cap {
            return Err(kind);
        }
        let idx = self.delim_exts.len() as u16;
        self.delim_exts.push(kind);
        Ok(idx)
    }

    #[cold]
    fn intern_delim_ext_indexed(
        &mut self,
        kind: crate::extension::Name,
        cap: usize,
    ) -> Result<u16, crate::extension::Name> {
        if !self.delim_ext_indexed {
            for (i, existing) in self.delim_exts.iter().enumerate() {
                self.delim_index.insert(
                    DelimMapKey::Named(DELIM_KEY_NAMED_EXT, 0, 0, existing.clone()),
                    i,
                );
            }
            self.delim_ext_indexed = true;
        }
        let key = DelimMapKey::Named(DELIM_KEY_NAMED_EXT, 0, 0, kind);
        if let Some(&idx) = self.delim_index.get(&key) {
            return Ok(idx as u16);
        }
        let DelimMapKey::Named(_, _, _, kind) = key else {
            unreachable!();
        };
        if self.delim_exts.len() >= cap {
            return Err(kind);
        }
        let idx = self.delim_exts.len();
        self.delim_exts.push(kind.clone());
        self.delim_index
            .insert(DelimMapKey::Named(DELIM_KEY_NAMED_EXT, 0, 0, kind), idx);
        Ok(idx as u16)
    }

    /// Deduplicates an extension quote replacement pair into
    /// `self.delim_quotes`, returning `Some(idx)` or `None` to store in
    /// `self.delim_quote_overflow` once distinct pairs reach the inline cap.
    /// Switches to `BTreeMap` lookup once distinct pairs reach
    /// `DELIM_INTERN_INDEX_THRESHOLD` to guarantee `O(log N)` worst-case cost.
    #[inline]
    fn intern_delim_quote(&mut self, quote: (&'static str, &'static str)) -> Option<u16> {
        #[cfg(test)]
        let cap = self.delim_quote_cap.unwrap_or(DELIM_QUOTE_MAX_INTERNED);
        #[cfg(not(test))]
        let cap = DELIM_QUOTE_MAX_INTERNED;
        if self.delim_quote_indexed || self.delim_quotes.len() >= DELIM_INTERN_INDEX_THRESHOLD {
            return self.intern_delim_quote_indexed(quote, cap);
        }
        if let Some(pos) = self.delim_quotes.iter().position(|q| *q == quote) {
            return Some(pos as u16);
        }
        if self.delim_quotes.len() >= cap {
            return None;
        }
        let idx = self.delim_quotes.len() as u16;
        self.delim_quotes.push(quote);
        Some(idx)
    }

    #[cold]
    fn intern_delim_quote_indexed(
        &mut self,
        quote: (&'static str, &'static str),
        cap: usize,
    ) -> Option<u16> {
        if !self.delim_quote_indexed {
            for (i, &(o, c)) in self.delim_quotes.iter().enumerate() {
                self.delim_index.insert(DelimMapKey::Quote(o, c), i);
            }
            self.delim_quote_indexed = true;
        }
        let key = DelimMapKey::Quote(quote.0, quote.1);
        if let Some(&idx) = self.delim_index.get(&key) {
            return Some(idx as u16);
        }
        if self.delim_quotes.len() >= cap {
            return None;
        }
        let idx = self.delim_quotes.len();
        self.delim_quotes.push(quote);
        self.delim_index.insert(key, idx);
        Some(idx as u16)
    }

    /// Resolves an overflowing extension delimiter kind name by `DelimList` cell id.
    #[cold]
    fn delim_ext_overflow_name(&self, delim_id: u32) -> Option<&crate::extension::Name> {
        self.delim_ext_overflow
            .binary_search_by_key(&delim_id, |&(id, _)| id)
            .ok()
            .map(|i| &self.delim_ext_overflow[i].1)
    }

    /// Resolves an overflowing extension quote pair by `DelimList` cell id.
    #[cold]
    fn delim_quote_overflow_pair(&self, delim_id: u32) -> Option<(&'static str, &'static str)> {
        self.delim_quote_overflow
            .binary_search_by_key(&delim_id, |&(id, _)| id)
            .ok()
            .map(|i| self.delim_quote_overflow[i].1)
    }

    /// Readies the session with an exact remaining budget (WITHOUT
    /// applying [`REFERENCE_EXPANSION_FLOOR`]), used when replaying a
    /// suffix after a committed prefix already spent part of the
    /// document's budget.
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    pub(crate) fn begin_parse_with_exact_budget(&mut self, exact_budget: usize) {
        self.reference_limit = exact_budget;
        self.reference_budget = exact_budget;
        self.reference_capped = false;
        self.clear_delim_tables();
    }

    /// How many bytes the parse's reference links took from the budget,
    /// or `None` when one was passed over at the limit.
    pub(crate) fn reference_expansion(&self) -> Option<usize> {
        (!self.reference_capped).then(|| self.reference_limit - self.reference_budget)
    }

    /// Exact bytes spent by this session since the last `begin_parse*`
    /// call, regardless of whether a later reference was capped.
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    pub(crate) fn reference_spent(&self) -> usize {
        self.reference_limit.saturating_sub(self.reference_budget)
    }

    /// Whether any reference link was denied by the budget since the
    /// last `begin_parse*` call.
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    pub(crate) fn reference_was_capped(&self) -> bool {
        self.reference_capped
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
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    let defs_src = LinkDefsSource::Map(link_defs);
    #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
    let defs_src = link_defs;
    let mut parser = Parser::begin(session, text, defs_src, extensions, dispatch, block_span);
    parser.run();
    problems.append(&mut parser.problems);
    // Move the surviving cells straight into the arena: no intermediate
    // node tree, no second copy of the text. Cells' byte ranges map back
    // to source offsets through the text's span map.
    attach_pool(
        &parser.pool,
        &mut parser.links,
        &parser.session.owned,
        &mut parser.session.exts,
        parser.head,
        parser.nested,
        text,
        source,
        arena,
        parent,
        spare,
        span_map,
        &mut parser.session.attach,
        &mut parser.session.made,
    );
    let marked = parser.marked;
    parser.give_back();
    #[cfg(debug_assertions)]
    if dispatch.marking && !marked {
        dispatch.assert_unmarked(arena, parent);
    }
    marked
}

/// Parses one leaf block's inline content against external global link
/// definitions with an optional candidate reference-label observer.
#[cfg(feature = "_incremental-seam")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_inlines_external<'a>(
    session: &mut InlineSession,
    text: &str,
    source: &'a str,
    link_defs: &dyn FragmentLinkDefs,
    ref_observer: Option<&mut RefLabelBuf>,
    arena: &mut crate::arena::Arena<'a>,
    parent: crate::arena::NodeId,
    block_span: crate::span::Span,
    problems: &mut Vec<crate::problems::Problem>,
    extensions: Option<&[std::sync::Arc<dyn crate::extension::Extension>]>,
    dispatch: &Dispatch,
    span_map: crate::parser::SpanMap<'_>,
    spare: Option<crate::arena::NodeId>,
) -> bool {
    let text = &text[..rtrimmed_len(text)];
    let defs_src = LinkDefsSource::External {
        ext: link_defs,
        src: source,
    };
    let mut parser = Parser::begin(session, text, defs_src, extensions, dispatch, block_span);
    parser.ref_observer = ref_observer;
    parser.run();
    problems.append(&mut parser.problems);
    attach_pool(
        &parser.pool,
        &mut parser.links,
        &parser.session.owned,
        &mut parser.session.exts,
        parser.head,
        parser.nested,
        text,
        source,
        arena,
        parent,
        spare,
        span_map,
        &mut parser.session.attach,
        &mut parser.session.made,
    );
    let marked = parser.marked;
    parser.give_back();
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
    /// Literal text provably free of HTML-special bytes (`&`, `<`, `>`,
    /// `"`), written verbatim without rescanning for escapes.
    #[cfg(any(feature = "native-gfm", feature = "stage1"))]
    #[inline]
    fn plain_text(&mut self, text: &str) {
        self.text(text);
    }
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
    #[cfg(feature = "native-gfm")]
    fn strike_open(&mut self);
    #[cfg(feature = "native-gfm")]
    fn strike_close(&mut self);
    #[cfg(feature = "native-gfm")]
    fn email_link(&mut self, addr: &str, auto_mailto: bool);
    /// Streams a native GFM `www.` autolink (`http://<addr>`) with full
    /// href and HTML escaping and zero intermediate `String` allocation.
    #[cfg(feature = "native-gfm")]
    fn www_link(&mut self, addr: &str);
    fn link_open(&mut self, link: &crate::node::LinkData<'_>);
    fn link_close(&mut self);
    fn image_open(&mut self, link: &crate::node::LinkData<'_>);
    /// A code span's raw content in an image's description.
    fn alt_code(&mut self, text: &str);
    /// A break in an image's description.
    fn alt_space(&mut self);
    fn image_close(&mut self, link: &crate::node::LinkData<'_>);
    /// The opening of an extension's node, before its content.
    fn ext_open(&mut self, node: &crate::extension::ExtNode);
    /// The closing of an extension's node, after its content.
    fn ext_close(&mut self, node: &crate::extension::ExtNode);
    /// A run of adjacent text outside any link, joined, in a leaf whose
    /// text holds a mark of an extension that links from the scan: the
    /// sink writes it with the links those extensions find in it.
    fn linked_text(&mut self, text: &str);
}

/// One step the pool walk has put off: where a container's list goes on
/// once its content is done, and what closes the container.
pub(crate) enum Walk {
    Resume(Option<u32>),
    EmphClose,
    StrongClose,
    #[cfg(feature = "native-gfm")]
    StrikeClose,
    LinkClose,
    ImageClose(u32),
    ExtClose(u32),
}

/// Full inline parser fallback for [`render_inlines`], kept out of line
/// so whole-leaf shortcuts do not reserve `Parser`'s stack frame.
#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn render_inlines_parse(
    session: &mut InlineSession,
    text: &str,
    link_defs: &HashMap<String, LinkDef<'_>>,
    extensions: Option<&[std::sync::Arc<dyn crate::extension::Extension>]>,
    dispatch: &Dispatch,
    links_text: bool,
    sink: &mut impl InlineSink,
) {
    let text = &text[..rtrimmed_len(text)];
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    let defs_src = LinkDefsSource::Map(link_defs);
    #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
    let defs_src = link_defs;
    let mut parser = Parser::begin(
        session,
        text,
        defs_src,
        extensions,
        dispatch,
        crate::span::Span::default(),
    );
    parser.collect_problems = false;
    parser.run();
    let pool = Pool {
        cells: &parser.pool,
        links: &parser.links,
        owned: &parser.session.owned,
        exts: &parser.session.exts,
    };
    let run = (links_text && parser.marked).then_some(&mut parser.session.run);
    walk_pool(&pool, parser.head, &mut parser.session.walk, run, sink);
    parser.give_back();
}

/// Parses one leaf block's inline content and writes it into `sink`,
/// without building tree nodes: the one-call HTML path (decision 0088).
/// The sink gets what the attached tree gives the renderer, in the same
/// order; text the tree would join into one node comes in its pieces,
/// which escape to the same HTML. The extensions' hooks run as in a
/// parse; their nodes come as they stream (decision 0092), and a leaf
/// they could make nodes the scan cannot render in never comes here
/// (decision 0089). With `links_text`, the runs of text of a leaf that
/// holds a mark byte go to the sink to link.
#[cfg(not(target_family = "wasm"))]
#[inline]
pub(crate) fn render_inlines(
    session: &mut InlineSession,
    text: &str,
    link_defs: &HashMap<String, LinkDef<'_>>,
    extensions: Option<&[std::sync::Arc<dyn crate::extension::Extension>]>,
    dispatch: &Dispatch,
    links_text: bool,
    sink: &mut impl InlineSink,
) {
    render_inlines_parse(
        session, text, link_defs, extensions, dispatch, links_text, sink,
    );
}

/// Parses one leaf block's inline content and writes it into `sink`,
/// without building tree nodes (compact WebAssembly build).
#[cfg(all(
    target_family = "wasm",
    not(all(feature = "_no-fused", feature = "stage1"))
))]
pub(crate) fn render_inlines(
    session: &mut InlineSession,
    text: &str,
    link_defs: &HashMap<String, LinkDef<'_>>,
    extensions: Option<&[std::sync::Arc<dyn crate::extension::Extension>]>,
    dispatch: &Dispatch,
    links_text: bool,
    sink: &mut impl InlineSink,
) {
    let text = &text[..rtrimmed_len(text)];
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    let defs_src = LinkDefsSource::Map(link_defs);
    #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
    let defs_src = link_defs;
    let mut parser = Parser::begin(
        session,
        text,
        defs_src,
        extensions,
        dispatch,
        crate::span::Span::default(),
    );
    #[cfg(any(feature = "native-gfm", feature = "stage1"))]
    {
        parser.collect_problems = false;
    }
    parser.run();
    let pool = Pool {
        cells: &parser.pool,
        links: &parser.links,
        owned: &parser.session.owned,
        exts: &parser.session.exts,
    };
    let run = (links_text && parser.marked).then_some(&mut parser.session.run);
    walk_pool(&pool, parser.head, &mut parser.session.walk, run, sink);
    parser.give_back();
}

/// What a leaf's parse leaves for the one-call walk to read.
struct Pool<'p, 'a> {
    cells: &'p [Cell<'a>],
    links: &'p [crate::node::LinkData<'a>],
    owned: &'p str,
    #[cfg(feature = "_incremental-seam")]
    exts: &'p [Option<crate::extension::ExtNode>],
    #[cfg(not(feature = "_incremental-seam"))]
    exts: &'p [Option<Box<crate::extension::ExtNode>>],
}

impl Pool<'_, '_> {
    /// Joins the run of adjacent text from the cell `first` on into
    /// `run`, as the tree holds it in adjacent text nodes: text cells
    /// and escaped characters' wrappers, with dead cells holding
    /// nothing. Returns the cell after the run.
    fn join_run(&self, first: u32, run: &mut String) -> Option<u32> {
        run.clear();
        let mut at = Some(first);
        while let Some(id) = at {
            let cell = &self.cells[id as usize];
            if cell.alive {
                // An escaped character's only child is the character as
                // text.
                let text = match (cell.kind, cell.first_child.get()) {
                    (Kind::Escaped, Some(child)) => self.cells[child as usize].kind,
                    (kind, _) => kind,
                };
                let Kind::Text(text) = text else {
                    break;
                };
                run.push_str(text.get(self.owned));
            }
            at = cell.next.get();
        }
        at
    }
}

/// Variant of [`render_inlines`] resolving reference definitions against
/// a `'static` [`TapeLinkDefs`] table and optional thread-independent
/// [`ReferenceBudget`].
#[cfg(feature = "stage1")]
#[inline]
pub(crate) fn render_inlines_with_tape_defs<'a>(
    session: &mut InlineSession,
    text: &'a str,
    defs: &crate::stage1::parallel_seam::TapeLinkDefs,
    src: &'a str,
    dispatch: &Dispatch,
    budget: Option<&dyn ReferenceBudget>,
    sink: &mut impl InlineSink,
) {
    let len = rtrimmed_len_fast(text);
    if len == 0 {
        return;
    }
    let trimmed = &text[..len];
    let b0 = trimmed.as_bytes()[0];
    if (LEAF_SHORT_CLASS[usize::from(b0)] & LEAF_BIT_CM_STOP) != 0
        && try_render_simple_construct(trimmed, crate::prepared::GfmMask::NONE, sink)
    {
        return;
    }
    render_inlines_parse_tape(session, trimmed, defs, src, dispatch, budget, sink);
}

#[cfg(feature = "stage1")]
#[inline(never)]
fn render_inlines_parse_tape<'a>(
    session: &mut InlineSession,
    text: &'a str,
    defs: &crate::stage1::parallel_seam::TapeLinkDefs,
    src: &'a str,
    dispatch: &Dispatch,
    budget: Option<&dyn ReferenceBudget>,
    sink: &mut impl InlineSink,
) {
    let mut parser = Parser::begin(
        session,
        text,
        LinkDefsSource::Tape { defs, src },
        None,
        dispatch,
        crate::span::Span::default(),
    );
    parser.external_budget = budget;
    parser.collect_problems = false;
    parser.run();
    let pool = Pool {
        cells: &parser.pool,
        links: &parser.links,
        owned: &parser.session.owned,
        exts: &parser.session.exts,
    };
    walk_pool(&pool, parser.head, &mut parser.session.walk, None, sink);
    parser.give_back();
}

/// Single-byte classification flags for the shared CommonMark / GFM
/// fast clean-leaf and simple-construct classifiers.
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_BIT_CM_STOP: u8 = 1 << 0;
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_BIT_USCORE: u8 = 1 << 1;
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_BIT_HTML: u8 = 1 << 2;
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_BIT_TILDE: u8 = 1 << 3;
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_BIT_AT: u8 = 1 << 4;
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_BIT_BIGRAM: u8 = 1 << 5;
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_BIT_AMP: u8 = 1 << 6;

/// Branchless 256-byte lookup table for single-pass CommonMark / GFM
/// classification on short leaves, table cells, and non-SIMD targets.
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
const LEAF_SHORT_CLASS: [u8; 256] = {
    let mut table = [0u8; 256];
    table[b'\n' as usize] = LEAF_BIT_CM_STOP;
    table[b'\r' as usize] = LEAF_BIT_CM_STOP;
    table[b'!' as usize] = LEAF_BIT_CM_STOP;
    table[b'&' as usize] = LEAF_BIT_CM_STOP | LEAF_BIT_AMP;
    table[b'*' as usize] = LEAF_BIT_CM_STOP;
    table[b'<' as usize] = LEAF_BIT_CM_STOP;
    table[b'[' as usize] = LEAF_BIT_CM_STOP;
    table[b'\\' as usize] = LEAF_BIT_CM_STOP;
    table[b']' as usize] = LEAF_BIT_CM_STOP;
    table[b'`' as usize] = LEAF_BIT_CM_STOP;
    table[b'_' as usize] = LEAF_BIT_USCORE;
    table[b'>' as usize] = LEAF_BIT_HTML;
    table[b'"' as usize] = LEAF_BIT_HTML;
    table[b'~' as usize] = LEAF_BIT_TILDE;
    table[b'@' as usize] = LEAF_BIT_AT;
    table[b'w' as usize] = LEAF_BIT_BIGRAM;
    table[b':' as usize] = LEAF_BIT_BIGRAM;
    table
};

/// Combined byte set for vector clean-leaf detection on CommonMark:
/// `SPECIAL_CHARS ∪ {'>', '"'}` (6 high-nibble groups <= 8).
#[cfg(all(
    any(feature = "native-gfm", feature = "stage1"),
    feature = "simd",
    not(target_family = "wasm")
))]
static CM_CLEAN_SET: zmark_simd::ByteSet = {
    let mut table = SPECIAL_CHARS;
    table[b'>' as usize] = true;
    table[b'"' as usize] = true;
    zmark_simd::ByteSet::new(&table)
};

/// Combined byte set for vector clean-leaf detection on native GFM:
/// `SPECIAL_CHARS ∪ {'~', '@', '>', '"'}` (7 high-nibble groups <= 8,
/// so it fits in one SIMD `ByteSet`).
#[cfg(all(feature = "native-gfm", feature = "simd"))]
static NATIVE_GFM_CLEAN_SET: zmark_simd::ByteSet = {
    let mut table = SPECIAL_CHARS;
    table[b'~' as usize] = true;
    table[b'@' as usize] = true;
    table[b'>' as usize] = true;
    table[b'"' as usize] = true;
    zmark_simd::ByteSet::new(&table)
};

/// Fast trailing-whitespace trim matching [`rtrimmed_len`]: every
/// trimmable byte (` `, `\t`, `\x0B`, `\x0C`, `\r`, `\n`) is `<= b' '`.
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
#[inline(always)]
fn rtrimmed_len_fast(text: &str) -> usize {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if len == 0 || bytes[len - 1] > b' ' {
        return len;
    }
    rtrimmed_len(text)
}

/// Whether every `_` run in `bytes` (starting at `from`) sits strictly
/// between two ASCII alphanumeric bytes (`[0-9A-Za-z]`).
///
/// By CommonMark §6.2, an underscore delimiter run immediately preceded
/// and followed by ASCII alphanumeric characters is both left-flanking
/// and right-flanking with neither adjacent character being punctuation,
/// so `can_open == false` and `can_close == false`: it can never open
/// or close emphasis.
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
#[inline]
fn all_underscores_intraword(bytes: &[u8], from: usize) -> bool {
    let len = bytes.len();
    let mut i = from;
    while i < len {
        if bytes[i] == b'_' {
            if i == 0 || !bytes[i - 1].is_ascii_alphanumeric() {
                return false;
            }
            let mut end = i + 1;
            while end < len && bytes[end] == b'_' {
                end += 1;
            }
            if end >= len || !bytes[end].is_ascii_alphanumeric() {
                return false;
            }
            i = end + 1;
        } else {
            i += 1;
        }
    }
    true
}

/// Fast path for a whole trimmed leaf consisting of a single CommonMark
/// or GFM inline construct with a provably clean interior:
/// - single backtick code span: `` `...` ``
/// - single emphasis/strong: `*...*`, `**...**`
/// - single strikethrough (when `GFM` is `true` and `native-gfm` is on): `~~...~~`
/// - single simple inline link: `[label](url)` (via `sink.link_open`)
#[cfg(any(feature = "native-gfm", feature = "stage1"))]
#[inline(never)]
fn try_render_simple_construct<S: InlineSink>(
    text: &str,
    gfm_mask: crate::prepared::GfmMask,
    sink: &mut S,
) -> bool {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if len < 3 {
        return false;
    }
    let has_strike = gfm_mask.contains(crate::prepared::GfmMask::STRIKETHROUGH);
    let has_autolink = gfm_mask.contains(crate::prepared::GfmMask::AUTOLINK);
    let mut stop_mask = LEAF_BIT_CM_STOP;
    if has_strike {
        stop_mask |= LEAF_BIT_TILDE;
    }
    if has_autolink {
        stop_mask |= LEAF_BIT_AT;
    }
    match bytes[0] {
        // Single backtick code span: `` `interior` `` with no interior backtick.
        b'`' if bytes[len - 1] == b'`' && bytes[1] != b'`' && bytes[len - 2] != b'`' => {
            let inner = &bytes[1..len - 1];
            if !inner.contains(&b'`') {
                sink.code(&text[1..len - 1]);
                return true;
            }
            false
        }
        // Single `*em*` or `**strong**` with ASCII alphanumeric endpoints
        // and clean interior (guaranteed left-flanking open & right-flanking close).
        b'*' if bytes[len - 1] == b'*' => {
            let (is_strong, open_len) = if len >= 5 && bytes[1] == b'*' && bytes[len - 2] == b'*' {
                (true, 2)
            } else {
                (false, 1)
            };
            let inner_start = open_len;
            let inner_end = len - open_len;
            if inner_start >= inner_end
                || !bytes[inner_start].is_ascii_alphanumeric()
                || !bytes[inner_end - 1].is_ascii_alphanumeric()
            {
                return false;
            }
            let inner = &bytes[inner_start..inner_end];
            let mut flags = 0u8;
            for &b in inner {
                flags |= LEAF_SHORT_CLASS[usize::from(b)];
            }
            if (flags & stop_mask) != 0 {
                return false;
            }
            #[cfg(feature = "native-gfm")]
            if has_autolink
                && (flags & LEAF_BIT_BIGRAM) != 0
                && crate::native_gfm::find_gfm_autolink_bigram(inner, 0) < inner.len()
            {
                return false;
            }
            if (flags & LEAF_BIT_USCORE) != 0 && !all_underscores_intraword(inner, 0) {
                return false;
            }
            let inner_str = &text[inner_start..inner_end];
            if is_strong {
                sink.strong_open();
            } else {
                sink.emph_open();
            }
            if (flags & LEAF_BIT_HTML) != 0 {
                sink.text(inner_str);
            } else {
                sink.plain_text(inner_str);
            }
            if is_strong {
                sink.strong_close();
            } else {
                sink.emph_close();
            }
            true
        }
        // Single `~~strike~~` with ASCII alphanumeric endpoints and clean interior.
        #[cfg(feature = "native-gfm")]
        b'~' if has_strike
            && len >= 5
            && bytes[1] == b'~'
            && bytes[len - 2] == b'~'
            && bytes[len - 1] == b'~' =>
        {
            if !bytes[2].is_ascii_alphanumeric() || !bytes[len - 3].is_ascii_alphanumeric() {
                return false;
            }
            let inner = &bytes[2..len - 2];
            let mut flags = 0u8;
            for &b in inner {
                flags |= LEAF_SHORT_CLASS[usize::from(b)];
            }
            if (flags & stop_mask) != 0 {
                return false;
            }
            if has_autolink
                && (flags & LEAF_BIT_BIGRAM) != 0
                && crate::native_gfm::find_gfm_autolink_bigram(inner, 0) < inner.len()
            {
                return false;
            }
            if (flags & LEAF_BIT_USCORE) != 0 && !all_underscores_intraword(inner, 0) {
                return false;
            }
            let inner_str = &text[2..len - 2];
            sink.strike_open();
            if (flags & LEAF_BIT_HTML) != 0 {
                sink.text(inner_str);
            } else {
                sink.plain_text(inner_str);
            }
            sink.strike_close();
            true
        }
        // Single simple inline link `[label](url)` with clean label (GFM
        // autolinks are disabled inside links) and simple ASCII URL destination.
        b'[' if len >= 4 && bytes[len - 1] == b')' => {
            let label_stop = if has_strike {
                LEAF_BIT_CM_STOP | LEAF_BIT_TILDE
            } else {
                LEAF_BIT_CM_STOP
            };
            let mut label_flags = 0u8;
            let mut mid = 1usize;
            while mid < len - 1 {
                let b = bytes[mid];
                if b == b']' {
                    break;
                }
                let f = LEAF_SHORT_CLASS[usize::from(b)];
                if (f & label_stop) != 0 {
                    return false;
                }
                label_flags |= f;
                mid += 1;
            }
            if mid + 1 >= len - 1 || bytes[mid] != b']' || bytes[mid + 1] != b'(' {
                return false;
            }
            if (label_flags & LEAF_BIT_USCORE) != 0 && !all_underscores_intraword(&bytes[1..mid], 0)
            {
                return false;
            }
            let url = &bytes[mid + 2..len - 1];
            for &b in url {
                if b <= 0x20
                    || b >= 0x7F
                    || matches!(b, b'<' | b'>' | b'(' | b')' | b'\\' | b'&' | b'"')
                {
                    return false;
                }
            }
            let link = crate::node::LinkData {
                url: Cow::Borrowed(&text[mid + 2..len - 1]),
                title: None,
                image: false,
                reference: None,
            };
            sink.link_open(&link);
            let label = &text[1..mid];
            if !label.is_empty() {
                if (label_flags & LEAF_BIT_HTML) != 0 {
                    sink.text(label);
                } else {
                    sink.plain_text(label);
                }
            }
            sink.link_close();
            true
        }
        _ => false,
    }
}

/// Shared whole-leaf shortcut for CommonMark (`GfmMask::NONE`) and native
/// GFM inline subsets. Right-trims `text` and returns `true` when the
/// entire leaf was rendered into `sink` (empty, clean text including
/// CommonMark §6.2 intraword ASCII `_`, single backtick code span,
/// `*em*`/`**strong**`, GFM `~~strike~~`, or simple `[label](url)`), or
/// `false` when the caller must run the full inline parser.
#[cfg(all(
    any(feature = "native-gfm", feature = "stage1"),
    not(target_family = "wasm")
))]
#[inline]
pub(crate) fn try_render_simple_leaf<S: InlineSink>(
    text: &str,
    gfm_mask: crate::prepared::GfmMask,
    sink: &mut S,
) -> bool {
    let len = rtrimmed_len_fast(text);
    if len == 0 {
        return true;
    }
    let text = &text[..len];
    let bytes = text.as_bytes();
    let inline_gfm = gfm_mask.intersection(crate::prepared::GfmMask::INLINE_ANY);
    let has_strike = inline_gfm.contains(crate::prepared::GfmMask::STRIKETHROUGH);
    let has_autolink = inline_gfm.contains(crate::prepared::GfmMask::AUTOLINK);
    let stop_mask = if has_strike {
        LEAF_BIT_CM_STOP | LEAF_BIT_TILDE
    } else {
        LEAF_BIT_CM_STOP
    };
    if (LEAF_SHORT_CLASS[usize::from(bytes[0])] & stop_mask) != 0
        && try_render_simple_construct(text, inline_gfm, sink)
    {
        return true;
    }
    if inline_gfm.is_empty() {
        #[cfg(feature = "simd")]
        if zmark_simd::VECTORS && len >= 16 {
            let mut at = CM_CLEAN_SET.find(bytes, 0);
            let mut has_html = false;
            while at < len {
                match bytes[at] {
                    b'>' | b'"' => {
                        has_html = true;
                        at = CM_CLEAN_SET.find(bytes, at + 1);
                    }
                    b'_' => {
                        if at == 0 || !bytes[at - 1].is_ascii_alphanumeric() {
                            return false;
                        }
                        let mut end = at + 1;
                        while end < len && bytes[end] == b'_' {
                            end += 1;
                        }
                        if end >= len || !bytes[end].is_ascii_alphanumeric() {
                            return false;
                        }
                        at = CM_CLEAN_SET.find(bytes, end + 1);
                    }
                    _ => return false,
                }
            }
            if has_html {
                sink.text(text);
            } else {
                sink.plain_text(text);
            }
            return true;
        }
        // A stop byte sends the leaf to the parser, so the scan ends at
        // the first.
        let mut flags = 0u8;
        let mut chunks = bytes.chunks_exact(8);
        for chunk in chunks.by_ref() {
            let chunk_flags = LEAF_SHORT_CLASS[usize::from(chunk[0])]
                | LEAF_SHORT_CLASS[usize::from(chunk[1])]
                | LEAF_SHORT_CLASS[usize::from(chunk[2])]
                | LEAF_SHORT_CLASS[usize::from(chunk[3])]
                | LEAF_SHORT_CLASS[usize::from(chunk[4])]
                | LEAF_SHORT_CLASS[usize::from(chunk[5])]
                | LEAF_SHORT_CLASS[usize::from(chunk[6])]
                | LEAF_SHORT_CLASS[usize::from(chunk[7])];
            if (chunk_flags & LEAF_BIT_CM_STOP) != 0 {
                return false;
            }
            flags |= chunk_flags;
        }
        for &b in chunks.remainder() {
            flags |= LEAF_SHORT_CLASS[usize::from(b)];
        }
        if (flags & LEAF_BIT_CM_STOP) != 0 {
            return false;
        }
        if (flags & LEAF_BIT_USCORE) != 0 && !all_underscores_intraword(bytes, 0) {
            return false;
        }
        if (flags & LEAF_BIT_HTML) != 0 {
            sink.text(text);
        } else {
            sink.plain_text(text);
        }
        return true;
    }

    #[cfg(feature = "native-gfm")]
    {
        #[cfg(feature = "simd")]
        if zmark_simd::VECTORS && len >= 16 {
            let (at, has_html, has_at) = scan_clean_gfm_simd(bytes, 0);
            if at == len
                && (!has_autolink || crate::native_gfm::find_gfm_autolink_bigram(bytes, 0) == len)
            {
                emit_clean_gfm_run(text, has_html, has_autolink && has_at, sink);
                return true;
            }
            return false;
        }
        let mut flags = 0u8;
        for &b in bytes {
            flags |= LEAF_SHORT_CLASS[usize::from(b)];
        }
        if flags == 0 {
            sink.plain_text(text);
            return true;
        }
        if (flags & stop_mask) == 0 {
            let no_bigram = !has_autolink
                || (flags & LEAF_BIT_BIGRAM) == 0
                || crate::native_gfm::find_gfm_autolink_bigram(bytes, 0) == len;
            let uscore_ok = (flags & LEAF_BIT_USCORE) == 0 || all_underscores_intraword(bytes, 0);
            if no_bigram && uscore_ok {
                emit_clean_gfm_run(
                    text,
                    (flags & LEAF_BIT_HTML) != 0,
                    has_autolink && (flags & LEAF_BIT_AT) != 0,
                    sink,
                );
                return true;
            }
        }
        false
    }
    #[cfg(not(feature = "native-gfm"))]
    {
        let _ = has_autolink;
        false
    }
}

/// Emits a clean GFM text run (no inline stops, no `ww`/`:/`, all `_`
/// intraword) into `sink`, avoiding `escape_html_into` when `!has_html`.
#[cfg(feature = "native-gfm")]
#[inline]
fn emit_clean_gfm_run(text: &str, has_html: bool, has_at: bool, sink: &mut impl InlineSink) {
    if text.is_empty() {
        return;
    }
    if has_at {
        if has_html {
            crate::native_gfm::emit_text_with_emails_opt::<false>(text, sink);
        } else {
            crate::native_gfm::emit_text_with_emails_opt::<true>(text, sink);
        }
    } else if has_html {
        sink.text(text);
    } else {
        sink.plain_text(text);
    }
}

/// Scans `bytes[from..]` with `NATIVE_GFM_CLEAN_SET`, stepping over
/// HTML-only specials (`>`, `"`), `@`, and CommonMark §6.2 intraword
/// ASCII `_` runs. Returns `(stop_index, has_html, has_at)`.
#[cfg(all(feature = "native-gfm", feature = "simd"))]
#[inline]
fn scan_clean_gfm_simd(bytes: &[u8], from: usize) -> (usize, bool, bool) {
    let len = bytes.len();
    let mut at = NATIVE_GFM_CLEAN_SET.find(bytes, from);
    let mut has_html = false;
    let mut has_at = false;
    while at < len {
        match bytes[at] {
            b'>' | b'"' => {
                has_html = true;
                at = NATIVE_GFM_CLEAN_SET.find(bytes, at + 1);
            }
            b'@' => {
                has_at = true;
                at = NATIVE_GFM_CLEAN_SET.find(bytes, at + 1);
            }
            b'_' => {
                if at == 0 || !bytes[at - 1].is_ascii_alphanumeric() {
                    break;
                }
                let mut end = at + 1;
                while end < len && bytes[end] == b'_' {
                    end += 1;
                }
                if end >= len || !bytes[end].is_ascii_alphanumeric() {
                    break;
                }
                at = NATIVE_GFM_CLEAN_SET.find(bytes, end + 1);
            }
            _ => break,
        }
    }
    (at, has_html, has_at)
}

/// Scalar counterpart of [`scan_clean_gfm_simd`] for short slices and
/// non-SIMD targets.
#[cfg(feature = "native-gfm")]
#[inline]
fn scan_clean_gfm_segment(bytes: &[u8], from: usize) -> (usize, bool, bool) {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && bytes.len() >= 16 {
        return scan_clean_gfm_simd(bytes, from);
    }
    let len = bytes.len();
    let mut i = from;
    let mut has_html = false;
    let mut has_at = false;
    while i < len {
        let f = LEAF_SHORT_CLASS[usize::from(bytes[i])];
        if f != 0 {
            if (f & (LEAF_BIT_CM_STOP | LEAF_BIT_TILDE)) != 0 {
                return (i, has_html, has_at);
            }
            if (f & LEAF_BIT_HTML) != 0 {
                has_html = true;
            } else if (f & LEAF_BIT_AT) != 0 {
                has_at = true;
            } else if (f & LEAF_BIT_USCORE) != 0 {
                if i == 0 || !bytes[i - 1].is_ascii_alphanumeric() {
                    return (i, has_html, has_at);
                }
                let mut end = i + 1;
                while end < len && bytes[end] == b'_' {
                    end += 1;
                }
                if end >= len || !bytes[end].is_ascii_alphanumeric() {
                    return (i, has_html, has_at);
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    (len, has_html, has_at)
}

/// Conservative direct path for a GFM leaf containing clean text
/// (optionally with email autolinks and/or HTML-only specials) around a
/// single unambiguous `~~strike~~` pair and no `ww`/`:/` bigrams.
#[cfg(feature = "native-gfm")]
#[inline(never)]
fn try_render_single_strike_gfm_leaf(
    text: &str,
    open: usize,
    prefix_has_html: bool,
    prefix_has_at: bool,
    has_autolink: bool,
    sink: &mut impl InlineSink,
) -> bool {
    let bytes = text.as_bytes();
    let len = bytes.len();
    // Require unambiguous `~~` opener: preceded by start-of-leaf or space,
    // followed immediately by an ASCII alphanumeric (strictly left-flanking).
    if open + 4 >= len
        || bytes[open] != b'~'
        || bytes[open + 1] != b'~'
        || !bytes[open + 2].is_ascii_alphanumeric()
        || (open > 0 && bytes[open - 1] != b' ')
    {
        return false;
    }
    let (close, inner_has_html, inner_has_at) = scan_clean_gfm_segment(bytes, open + 2);
    // Require unambiguous `~~` closer: preceded by ASCII alphanumeric,
    // followed by end-of-leaf or space (strictly right-flanking, not `~~~`).
    if close <= open + 2
        || close + 1 >= len
        || bytes[close] != b'~'
        || bytes[close + 1] != b'~'
        || !bytes[close - 1].is_ascii_alphanumeric()
        || (close + 2 < len && bytes[close + 2] != b' ')
    {
        return false;
    }
    let (end, suffix_has_html, suffix_has_at) = scan_clean_gfm_segment(bytes, close + 2);
    if end != len {
        return false;
    }
    if has_autolink && crate::native_gfm::find_gfm_autolink_bigram(bytes, 0) < len {
        return false;
    }
    emit_clean_gfm_run(
        &text[..open],
        prefix_has_html,
        has_autolink && prefix_has_at,
        sink,
    );
    sink.strike_open();
    emit_clean_gfm_run(
        &text[open + 2..close],
        inner_has_html,
        has_autolink && inner_has_at,
        sink,
    );
    sink.strike_close();
    emit_clean_gfm_run(
        &text[close + 2..],
        suffix_has_html,
        has_autolink && suffix_has_at,
        sink,
    );
    true
}

/// Attempts fast-path emission for a trimmed native-GFM inline leaf under
/// `inline_gfm` (a subset of `STRIKETHROUGH | AUTOLINK`). Returns `None` if
/// already emitted into `sink`, or `Some(may_have_bigram)` when the full
/// inline parser must run: whether the leaf may hold an autolink bigram
/// (`ww`, `:/`), where the parser's dispatch ends a text run to try one.
/// The parse finds the emails' `@`s itself, as marks.
#[cfg(feature = "native-gfm")]
#[inline]
fn classify_or_emit_gfm_fast(
    text: &str,
    inline_gfm: crate::prepared::GfmMask,
    sink: &mut impl InlineSink,
) -> Option<bool> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let has_strike = inline_gfm.contains(crate::prepared::GfmMask::STRIKETHROUGH);
    let has_autolink = inline_gfm.contains(crate::prepared::GfmMask::AUTOLINK);
    let stop_bits = if has_strike {
        LEAF_BIT_CM_STOP | LEAF_BIT_TILDE
    } else {
        LEAF_BIT_CM_STOP
    };

    if (LEAF_SHORT_CLASS[usize::from(bytes[0])] & stop_bits) != 0
        && try_render_simple_construct(text, inline_gfm, sink)
    {
        return None;
    }

    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && len >= 16 {
        let (at, has_html, has_at) = scan_clean_gfm_simd(bytes, 0);
        if at == len
            && (!has_autolink || crate::native_gfm::find_gfm_autolink_bigram(bytes, 0) == len)
        {
            emit_clean_gfm_run(text, has_html, has_autolink && has_at, sink);
            return None;
        }
        if has_strike
            && at < len
            && bytes[at] == b'~'
            && try_render_single_strike_gfm_leaf(text, at, has_html, has_at, has_autolink, sink)
        {
            return None;
        }
        return Some(has_autolink);
    }

    // A leaf with a CommonMark stop byte goes to the full parser
    // whatever else it holds, so the scan ends at the first one: the
    // parser's dispatch finds the autolink bigrams and the emails' `@`s.
    let mut flags = 0u8;
    let mut chunks = bytes.chunks_exact(8);
    for chunk in chunks.by_ref() {
        let chunk_flags = LEAF_SHORT_CLASS[usize::from(chunk[0])]
            | LEAF_SHORT_CLASS[usize::from(chunk[1])]
            | LEAF_SHORT_CLASS[usize::from(chunk[2])]
            | LEAF_SHORT_CLASS[usize::from(chunk[3])]
            | LEAF_SHORT_CLASS[usize::from(chunk[4])]
            | LEAF_SHORT_CLASS[usize::from(chunk[5])]
            | LEAF_SHORT_CLASS[usize::from(chunk[6])]
            | LEAF_SHORT_CLASS[usize::from(chunk[7])];
        if (chunk_flags & LEAF_BIT_CM_STOP) != 0 {
            return Some(has_autolink);
        }
        flags |= chunk_flags;
    }
    for &b in chunks.remainder() {
        flags |= LEAF_SHORT_CLASS[usize::from(b)];
    }
    if flags == 0 {
        sink.plain_text(text);
        return None;
    }
    if (flags & stop_bits) == 0 {
        let no_bigram = !has_autolink
            || (flags & LEAF_BIT_BIGRAM) == 0
            || crate::native_gfm::find_gfm_autolink_bigram(bytes, 0) == len;
        let uscore_ok = (flags & LEAF_BIT_USCORE) == 0 || all_underscores_intraword(bytes, 0);
        if no_bigram && uscore_ok {
            emit_clean_gfm_run(
                text,
                (flags & LEAF_BIT_HTML) != 0,
                has_autolink && (flags & LEAF_BIT_AT) != 0,
                sink,
            );
            return None;
        }
    } else if has_strike && (flags & LEAF_BIT_CM_STOP) == 0 && (flags & LEAF_BIT_TILDE) != 0 {
        let (at, has_html, has_at) = scan_clean_gfm_segment(bytes, 0);
        if at < len
            && bytes[at] == b'~'
            && try_render_single_strike_gfm_leaf(text, at, has_html, has_at, has_autolink, sink)
        {
            return None;
        }
    }
    Some(has_autolink && (flags & LEAF_BIT_BIGRAM) != 0)
}

/// Full inline parser fallback for [`render_inlines_native_gfm`], kept
/// out of line so the clean-leaf and clean-cell fast paths do not
/// reserve `Parser`'s stack frame or bloat `render_native_table`.
#[cfg(all(
    feature = "native-gfm",
    not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
))]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn render_inlines_native_gfm_parse(
    session: &mut InlineSession,
    text: &str,
    link_defs: &HashMap<String, LinkDef<'_>>,
    inline_gfm: crate::prepared::GfmMask,
    may_have_bigram: bool,
    sink: &mut impl InlineSink,
) {
    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
    let defs_src = LinkDefsSource::Map(link_defs);
    #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
    let defs_src = link_defs;
    let dispatch = native_dispatch(inline_gfm);
    let mut parser = Parser::begin(
        session,
        text,
        defs_src,
        None,
        dispatch,
        crate::span::Span::default(),
    );
    parser.collect_problems = false;
    parser.gfm_mask = inline_gfm;
    parser.native_has_bigram = may_have_bigram;
    parser.run();
    #[cfg(debug_assertions)]
    parser.assert_unmarked_cells();
    if parser.marked {
        walk_pool_gfm(
            &parser.pool,
            &parser.links,
            &parser.session.owned,
            parser.head,
            &mut parser.session.walk,
            &mut parser.session.email_buf,
            sink,
        );
    } else {
        let pool = Pool {
            cells: &parser.pool,
            links: &parser.links,
            owned: &parser.session.owned,
            exts: &parser.session.exts,
        };
        walk_pool(&pool, parser.head, &mut parser.session.walk, None, sink);
    }
    parser.give_back();
}

/// Parses one leaf block's inline content with native GFM semantics
/// gated per-bit by `gfm_mask` (`STRIKETHROUGH` and/or `AUTOLINK`) and
/// streams directly into `sink` without building tree nodes (decision 0099).
#[cfg(all(
    feature = "native-gfm",
    not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
))]
#[inline]
pub(crate) fn render_inlines_native_gfm(
    session: &mut InlineSession,
    text: &str,
    link_defs: &HashMap<String, LinkDef<'_>>,
    gfm_mask: crate::prepared::GfmMask,
    sink: &mut impl InlineSink,
) {
    let len = rtrimmed_len_fast(text);
    if len == 0 {
        return;
    }
    let text = &text[..len];
    let inline_gfm = gfm_mask.intersection(crate::prepared::GfmMask::INLINE_ANY);
    let Some(may_have_bigram) = classify_or_emit_gfm_fast(text, inline_gfm, sink) else {
        return;
    };

    render_inlines_native_gfm_parse(session, text, link_defs, inline_gfm, may_have_bigram, sink);
}

/// Variant of [`render_inlines_native_gfm`] resolving reference
/// definitions against a `'static` [`TapeLinkDefs`] table and optional
/// thread-independent [`ReferenceBudget`].
#[cfg(all(feature = "stage1", feature = "native-gfm"))]
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_inlines_native_gfm_with_tape_defs<'a>(
    session: &mut InlineSession,
    text: &'a str,
    defs: &crate::stage1::parallel_seam::TapeLinkDefs,
    src: &'a str,
    gfm_mask: crate::prepared::GfmMask,
    budget: Option<&dyn ReferenceBudget>,
    sink: &mut impl InlineSink,
) {
    let len = rtrimmed_len_fast(text);
    if len == 0 {
        return;
    }
    let text = &text[..len];
    let inline_gfm = gfm_mask.intersection(crate::prepared::GfmMask::INLINE_ANY);
    let Some(may_have_bigram) = classify_or_emit_gfm_fast(text, inline_gfm, sink) else {
        return;
    };

    render_inlines_native_gfm_parse_tape(
        session,
        text,
        defs,
        src,
        inline_gfm,
        may_have_bigram,
        budget,
        sink,
    );
}

#[cfg(all(feature = "stage1", feature = "native-gfm"))]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn render_inlines_native_gfm_parse_tape<'a>(
    session: &mut InlineSession,
    text: &'a str,
    defs: &crate::stage1::parallel_seam::TapeLinkDefs,
    src: &'a str,
    inline_gfm: crate::prepared::GfmMask,
    may_have_bigram: bool,
    budget: Option<&dyn ReferenceBudget>,
    sink: &mut impl InlineSink,
) {
    let dispatch = native_dispatch(inline_gfm);
    let mut parser = Parser::begin(
        session,
        text,
        LinkDefsSource::Tape { defs, src },
        None,
        dispatch,
        crate::span::Span::default(),
    );
    parser.external_budget = budget;
    parser.collect_problems = false;
    parser.gfm_mask = inline_gfm;
    parser.native_has_bigram = may_have_bigram;
    parser.run();
    #[cfg(debug_assertions)]
    parser.assert_unmarked_cells();
    if parser.marked {
        walk_pool_gfm(
            &parser.pool,
            &parser.links,
            &parser.session.owned,
            parser.head,
            &mut parser.session.walk,
            &mut parser.session.email_buf,
            sink,
        );
    } else {
        let pool = Pool {
            cells: &parser.pool,
            links: &parser.links,
            owned: &parser.session.owned,
            exts: &parser.session.exts,
        };
        walk_pool(&pool, parser.head, &mut parser.session.walk, None, sink);
    }
    parser.give_back();
}

/// Like [`walk_pool`], but also handles [`Kind::Strike`] and runs GFM
/// email autolink scanning over merged runs of adjacent decoded text
/// cells (including unwrapped `Kind::Escaped` wrappers) outside links
/// and images, matching `Autolink::split_run` without allocating AST nodes.
#[cfg(feature = "native-gfm")]
fn walk_pool_gfm(
    pool: &[Cell<'_>],
    links: &[crate::node::LinkData<'_>],
    owned: &str,
    head: Option<u32>,
    stack: &mut Vec<Walk>,
    email_buf: &mut String,
    sink: &mut impl InlineSink,
) {
    stack.clear();
    email_buf.clear();
    let mut images = 0usize;
    let mut in_links = 0usize;
    // Fast-path single text cell without copying into `email_buf`.
    let mut pending: Option<&str> = None;

    macro_rules! flush_text {
        () => {
            if let Some(single) = pending.take() {
                crate::native_gfm::emit_text_with_emails(single, sink);
            } else if !email_buf.is_empty() {
                crate::native_gfm::emit_text_with_emails(email_buf, sink);
                email_buf.clear();
            }
        };
    }

    let mut next = head;
    loop {
        let Some(id) = next else {
            match stack.pop() {
                None => {
                    flush_text!();
                    return;
                }
                Some(Walk::Resume(at)) => next = at,
                Some(Walk::EmphClose) => {
                    flush_text!();
                    sink.emph_close();
                }
                Some(Walk::StrongClose) => {
                    flush_text!();
                    sink.strong_close();
                }
                Some(Walk::StrikeClose) => {
                    flush_text!();
                    sink.strike_close();
                }
                Some(Walk::LinkClose) => {
                    in_links -= 1;
                    sink.link_close();
                }
                Some(Walk::ImageClose(index)) => {
                    images -= 1;
                    sink.image_close(&links[index as usize]);
                }
                Some(Walk::ExtClose(_)) => {
                    debug_assert!(false, "extension close in native GFM walker");
                }
            }
            continue;
        };
        let cell = &pool[id as usize];
        next = cell.next.get();
        if !cell.alive {
            continue;
        }
        let close = match cell.kind {
            Kind::Text(text) => {
                let slice = text.get(owned);
                if images > 0 || in_links > 0 {
                    sink.text(slice);
                } else if !email_buf.is_empty() {
                    email_buf.push_str(slice);
                } else if let Some(prev) = pending.take() {
                    email_buf.push_str(prev);
                    email_buf.push_str(slice);
                } else {
                    pending = Some(slice);
                }
                continue;
            }
            Kind::Code(text) if images > 0 => {
                sink.alt_code(text.get(owned));
                continue;
            }
            Kind::Code(text) => {
                flush_text!();
                sink.code(text.get(owned));
                continue;
            }
            Kind::Html(text) if images > 0 => {
                sink.text(text.get(owned));
                continue;
            }
            Kind::Html(text) => {
                flush_text!();
                sink.html(text.get(owned));
                continue;
            }
            Kind::SoftBreak | Kind::HardBreak if images > 0 => {
                sink.alt_space();
                continue;
            }
            Kind::SoftBreak => {
                flush_text!();
                sink.soft_break();
                continue;
            }
            Kind::HardBreak => {
                flush_text!();
                sink.hard_break();
                continue;
            }
            Kind::WwwLink(text) if images > 0 => {
                sink.text(text.get(owned));
                continue;
            }
            Kind::WwwLink(text) => {
                flush_text!();
                sink.www_link(text.get(owned));
                continue;
            }
            _ if images > 0 => None,
            // Escaped wrappers dissolve into adjacent text siblings, so
            // they do NOT flush the pending text run.
            Kind::Escaped => None,
            Kind::Emph => {
                flush_text!();
                sink.emph_open();
                Some(Walk::EmphClose)
            }
            Kind::Strong => {
                flush_text!();
                sink.strong_open();
                Some(Walk::StrongClose)
            }
            Kind::Strike => {
                flush_text!();
                sink.strike_open();
                Some(Walk::StrikeClose)
            }
            Kind::Link(index) => {
                flush_text!();
                let link = &links[index as usize];
                if link.image {
                    images += 1;
                    sink.image_open(link);
                    Some(Walk::ImageClose(index))
                } else {
                    in_links += 1;
                    sink.link_open(link);
                    Some(Walk::LinkClose)
                }
            }
            Kind::Ext(_) => {
                debug_assert!(false, "an extension node in a native GFM scanned leaf");
                None
            }
        };
        stack.push(Walk::Resume(next));
        if let Some(close) = close {
            stack.push(close);
        }
        next = cell.first_child.get();
    }
}

/// Writes the alive cells from `head` on into `sink`, as
/// [`render_inlines`] describes. The walk keeps its own stack, so a
/// 10,000-deep emphasis tree cannot overflow the call stack. Dead cells
/// are skipped with their content, and an escaped character's wrapper
/// gives its content in its place, as the attach walk does.
///
/// With `run`, text outside links and images goes to the sink a run at
/// a time, joined there, for the sink to link (decision 0092); a link's
/// or an image's text is never linked, and alt text renders the same
/// either way.
fn walk_pool(
    pool: &Pool<'_, '_>,
    head: Option<u32>,
    stack: &mut Vec<Walk>,
    mut run: Option<&mut String>,
    sink: &mut impl InlineSink,
) {
    let (cells, links, owned) = (pool.cells, pool.links, pool.owned);
    stack.clear();
    // How many images the walk is inside: their content is alt text.
    let mut images = 0usize;
    // How many links: their text is never linked again.
    let mut in_links = 0usize;
    let mut next = head;
    loop {
        let Some(id) = next else {
            match stack.pop() {
                None => return,
                Some(Walk::Resume(at)) => next = at,
                Some(Walk::EmphClose) => sink.emph_close(),
                Some(Walk::StrongClose) => sink.strong_close(),
                #[cfg(feature = "native-gfm")]
                Some(Walk::StrikeClose) => sink.strike_close(),
                Some(Walk::LinkClose) => {
                    in_links -= 1;
                    sink.link_close();
                }
                Some(Walk::ImageClose(index)) => {
                    images -= 1;
                    sink.image_close(&links[index as usize]);
                }
                Some(Walk::ExtClose(index)) => {
                    if let Some(node) = &pool.exts[index as usize] {
                        sink.ext_close(node);
                    }
                }
            }
            continue;
        };
        let cell = &cells[id as usize];
        next = cell.next.get();
        if !cell.alive {
            continue;
        }
        let close = match cell.kind {
            Kind::Text(text) => {
                match run.as_deref_mut() {
                    Some(run) if images == 0 && in_links == 0 => {
                        next = pool.join_run(id, run);
                        sink.linked_text(run);
                    }
                    _ => sink.text(text.get(owned)),
                }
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
            #[cfg(feature = "native-gfm")]
            Kind::WwwLink(text) if images > 0 => {
                sink.text(text.get(owned));
                continue;
            }
            #[cfg(feature = "native-gfm")]
            Kind::WwwLink(text) => {
                sink.www_link(text.get(owned));
                continue;
            }
            // In alt text a container gives only its content; so does
            // an escaped character's wrapper anywhere.
            _ if images > 0 => None,
            Kind::Escaped => match run.as_deref_mut() {
                Some(run) if in_links == 0 => {
                    next = pool.join_run(id, run);
                    sink.linked_text(run);
                    continue;
                }
                _ => None,
            },
            Kind::Emph => {
                sink.emph_open();
                Some(Walk::EmphClose)
            }
            Kind::Strong => {
                sink.strong_open();
                Some(Walk::StrongClose)
            }
            #[cfg(feature = "native-gfm")]
            Kind::Strike => {
                sink.strike_open();
                Some(Walk::StrikeClose)
            }
            Kind::Link(index) => {
                let link = &links[index as usize];
                if link.image {
                    images += 1;
                    sink.image_open(link);
                    Some(Walk::ImageClose(index))
                } else {
                    in_links += 1;
                    sink.link_open(link);
                    Some(Walk::LinkClose)
                }
            }
            // Only an extension whose kinds stream makes nodes in a
            // scanned leaf (decision 0092).
            Kind::Ext(index) => match &pool.exts[index as usize] {
                Some(node) => {
                    sink.ext_open(node);
                    Some(Walk::ExtClose(index))
                }
                None => {
                    debug_assert!(false, "an extension cell without its node");
                    None
                }
            },
        };
        stack.push(Walk::Resume(next));
        if let Some(close) = close {
            stack.push(close);
        }
        next = cell.first_child.get();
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
    #[cfg(feature = "native-gfm")]
    native_bigrams: false,
};

/// Stop bytes for native GFM strikethrough: CommonMark specials plus `~` only
/// (no `w`, `:`, or `@`, so prose never stalls on single trigger bytes).
#[cfg(feature = "native-gfm")]
const NATIVE_GFM_STOPS: [bool; 256] = {
    let mut table = SPECIAL_CHARS;
    table[b'~' as usize] = true;
    table
};

/// Flanking skip bytes for native GFM strikethrough: UTF-8 continuations plus `~`.
#[cfg(feature = "native-gfm")]
const NATIVE_GFM_WALK_THROUGH: [bool; 256] = {
    let mut table = CONTINUATION_BYTES;
    table[b'~' as usize] = true;
    table
};

/// Compile-time dispatch table for native GFM leaves with `STRIKETHROUGH` enabled.
#[cfg(feature = "native-gfm")]
static NATIVE_GFM_DISPATCH: Dispatch = Dispatch {
    triggers: Vec::new(),
    follows: Vec::new(),
    stops: NATIVE_GFM_STOPS,
    #[cfg(feature = "simd")]
    stop_set: zmark_simd::ByteSet::new(&NATIVE_GFM_STOPS),
    guarded: [false; 256],
    walk_through: NATIVE_GFM_WALK_THROUGH,
    next_byte: [0; 256],
    marks: [false; 256],
    marking: false,
    native_bigrams: false,
};

/// The bytes that stop a text run on the native GFM autolink path:
/// [`SPECIAL_CHARS`], `~` with `strike`, the first byte of each
/// autolink bigram, `w` (of `www.`) and `:` (of `://`), and the
/// emails' `@`. All three are guarded: a run reads past a `w` or a `:`
/// that its bigram's second byte doesn't follow, and past an `@`,
/// noting it as a mark.
#[cfg(feature = "native-gfm")]
const fn native_autolink_stops(strike: bool) -> [bool; 256] {
    let mut table = if strike {
        NATIVE_GFM_STOPS
    } else {
        SPECIAL_CHARS
    };
    table[b'w' as usize] = true;
    table[b':' as usize] = true;
    table[b'@' as usize] = true;
    table
}

/// The guarded bytes of the native GFM autolink path.
#[cfg(feature = "native-gfm")]
const NATIVE_AUTOLINK_GUARDED: [bool; 256] = {
    let mut table = [false; 256];
    table[b'w' as usize] = true;
    table[b':' as usize] = true;
    table[b'@' as usize] = true;
    table
};

/// The native GFM autolink path's one mark: an email's `@`. A leaf
/// with none has no email for the walk to find.
#[cfg(feature = "native-gfm")]
const NATIVE_AUTOLINK_MARKS: [bool; 256] = {
    let mut table = [false; 256];
    table[b'@' as usize] = true;
    table
};

/// For each bigram's first byte, its second: `ww` and `:/`.
#[cfg(feature = "native-gfm")]
const NATIVE_BIGRAM_SECOND: [u8; 256] = {
    let mut table = [0; 256];
    table[b'w' as usize] = b'w';
    table[b':' as usize] = b'/';
    table
};

/// The dispatch tables of a native GFM leaf with autolinks, without
/// strikethrough. A text run stops at each autolink bigram, where the
/// parser tries the autolink, and notes each `@`.
#[cfg(feature = "native-gfm")]
static NATIVE_AUTOLINK_DISPATCH: Dispatch = Dispatch {
    triggers: Vec::new(),
    follows: Vec::new(),
    stops: native_autolink_stops(false),
    #[cfg(feature = "simd")]
    stop_set: zmark_simd::ByteSet::new(&native_autolink_stops(false)),
    guarded: NATIVE_AUTOLINK_GUARDED,
    walk_through: CONTINUATION_BYTES,
    next_byte: NATIVE_BIGRAM_SECOND,
    marks: NATIVE_AUTOLINK_MARKS,
    marking: true,
    native_bigrams: true,
};

/// [`NATIVE_AUTOLINK_DISPATCH`] with strikethrough.
#[cfg(feature = "native-gfm")]
static NATIVE_GFM_AUTOLINK_DISPATCH: Dispatch = Dispatch {
    triggers: Vec::new(),
    follows: Vec::new(),
    stops: native_autolink_stops(true),
    #[cfg(feature = "simd")]
    stop_set: zmark_simd::ByteSet::new(&native_autolink_stops(true)),
    guarded: NATIVE_AUTOLINK_GUARDED,
    walk_through: NATIVE_GFM_WALK_THROUGH,
    next_byte: NATIVE_BIGRAM_SECOND,
    marks: NATIVE_AUTOLINK_MARKS,
    marking: true,
    native_bigrams: true,
};

/// The dispatch of a native GFM leaf parse: strikethrough's `~`, and
/// the autolinks' bigrams and `@` mark, as `inline_gfm` holds them.
#[cfg(feature = "native-gfm")]
fn native_dispatch(inline_gfm: crate::prepared::GfmMask) -> &'static Dispatch {
    match (
        inline_gfm.contains(crate::prepared::GfmMask::STRIKETHROUGH),
        inline_gfm.contains(crate::prepared::GfmMask::AUTOLINK),
    ) {
        (true, true) => &NATIVE_GFM_AUTOLINK_DISPATCH,
        (true, false) => &NATIVE_GFM_DISPATCH,
        (false, true) => &NATIVE_AUTOLINK_DISPATCH,
        (false, false) => &NATIVE_PLAIN_DISPATCH,
    }
}

/// [`PLAIN_DISPATCH`] in a static, for [`native_dispatch`] to lend.
#[cfg(feature = "native-gfm")]
static NATIVE_PLAIN_DISPATCH: Dispatch = PLAIN_DISPATCH;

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
    /// Whether a guarded byte that is no mark stops a text run where
    /// its `next_byte` comes next, with no trigger to ask: the native
    /// GFM autolinks' bigrams, `ww` and `:/`, which the inline parser
    /// tries itself.
    #[cfg(feature = "native-gfm")]
    native_bigrams: bool,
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
            #[cfg(feature = "native-gfm")]
            native_bigrams: false,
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
        crate::scan::find_marked(bytes, from, &self.stops)
    }

    /// What the guarded byte at `at` is to a text run: a mark, a byte
    /// none of whose triggers may fire there, or a trigger that may.
    #[inline(never)]
    fn guarded_stop(&self, bytes: &[u8], at: usize) -> GuardedStop {
        let byte = bytes[at];
        if self.marks[usize::from(byte)] {
            GuardedStop::Mark
        } else if cfg!(feature = "native-gfm") && self.native_bigrams() {
            // An autolink bigram: the parser tries the autolink.
            GuardedStop::Stops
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

    /// Whether a guarded byte that is no mark stops a text run (see the
    /// field).
    #[inline(always)]
    fn native_bigrams(&self) -> bool {
        #[cfg(feature = "native-gfm")]
        {
            self.native_bigrams
        }
        #[cfg(not(feature = "native-gfm"))]
        {
            false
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
    #[cfg(feature = "_incremental-seam")] exts: &mut [Option<crate::extension::ExtNode>],
    #[cfg(not(feature = "_incremental-seam"))] exts: &mut [Option<
        Box<crate::extension::ExtNode>,
    >],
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
        frame.next = cell.next.get();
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
                ahead = next.next.get();
                frame.next = ahead;
            }
        }
        let first_child = cell.first_child.get();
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
                    child = kid.next.get();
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
        let mut span = span_map.map_span(start, end);
        // The leaf's text joins its lines with a `\n` whatever ended
        // them, and that byte maps to the ending's last: a break that is
        // the whole of a `\r\n` starts at the `\r`.
        if matches!(kind, Kind::SoftBreak) && source.as_bytes()[..span.start].ends_with(b"\r") {
            span.start -= 1;
        }
        let node = node_from_kind(
            kind,
            links,
            owned,
            exts,
            span,
            source,
            input,
            &span_map,
            #[cfg(feature = "_incremental-seam")]
            arena,
        );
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
    #[cfg(feature = "_incremental-seam")] exts: &mut [Option<crate::extension::ExtNode>],
    #[cfg(not(feature = "_incremental-seam"))] exts: &mut [Option<
        Box<crate::extension::ExtNode>,
    >],
    span: crate::span::Span,
    source: &'a str,
    input: &str,
    span_map: &crate::parser::SpanMap<'_>,
    #[cfg(feature = "_incremental-seam")] arena: &mut crate::arena::Arena<'a>,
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
        #[cfg(feature = "native-gfm")]
        Kind::Strike => unreachable!("native strike cell never attaches to tree"),
        #[cfg(feature = "native-gfm")]
        Kind::WwwLink(_) => unreachable!("native www link cell never attaches to tree"),
        // Dissolved in `attach_pool` before this match; a stray one
        // would be a wrapper the walk skipped.
        Kind::Escaped => unreachable!("escaped wrapper survived to the arena"),
        Kind::Ext(index) => {
            #[cfg(feature = "_incremental-seam")]
            {
                let ext = exts[index as usize]
                    .take()
                    .expect("an extension cell attaches once");
                arena.extension_node(ext.kind, ext.attrs)
            }
            #[cfg(not(feature = "_incremental-seam"))]
            {
                Node::Extension(
                    exts[index as usize]
                        .take()
                        .expect("an extension cell attaches once"),
                )
            }
        }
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
    #[cfg(feature = "_incremental-seam")]
    content: Option<Option<Cow<'a, str>>>,
    /// The group's text content, built on first use: `None` is not yet
    /// built, `Some(None)` is a group with a non-text node inside,
    /// `Some(Some)` is the built text.
    #[cfg(not(feature = "_incremental-seam"))]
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
        let next = self.parser.pool[self.opener_node as usize].next.get()?;
        match self.parser.pool[next as usize].kind {
            crate::inline::Kind::Text(t) | crate::inline::Kind::Html(t) => {
                Some(t.get(&self.parser.session.owned))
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
        #[cfg(feature = "_incremental-seam")]
        {
            let first = self.parser.pool[self.opener_node as usize].next.get();
            if let Some(only) = first {
                if self.parser.pool[only as usize].next.get().is_none() {
                    match self.parser.pool[only as usize].kind {
                        crate::inline::Kind::Text(Txt::Slice(s))
                        | crate::inline::Kind::Html(Txt::Slice(s)) => {
                            self.content = Some(Some(Cow::Borrowed(s)));
                            return;
                        }
                        _ => {}
                    }
                }
            }
            let mut text = String::new();
            let mut ok = true;
            let mut id = first;
            while let Some(cur) = id {
                match self.parser.pool[cur as usize].kind {
                    crate::inline::Kind::Text(t) | crate::inline::Kind::Html(t) => {
                        text.push_str(t.get(&self.parser.session.owned));
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
                id = self.parser.pool[cur as usize].next.get();
            }
            self.content = Some(ok.then_some(Cow::Owned(text)));
        }
        #[cfg(not(feature = "_incremental-seam"))]
        {
            let mut text = String::new();
            let mut ok = true;
            let mut id = self.parser.pool[self.opener_node as usize].next.get();
            while let Some(cur) = id {
                match self.parser.pool[cur as usize].kind {
                    crate::inline::Kind::Text(t) | crate::inline::Kind::Html(t) => {
                        text.push_str(t.get(&self.parser.session.owned));
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
                id = self.parser.pool[cur as usize].next.get();
            }
            self.content = Some(ok.then_some(text));
        }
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
    pending: Option<(OptId, usize)>,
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
        self.inner.pending = Some((OptId::from_option(node), self.inner.parser.pos));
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
        self.inner.pending = Some((OptId::from_option(node), end));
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
        self.inner.pending = Some((OptId::from_option(node), at));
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
        let Some(node) = node.get() else {
            return;
        };
        let dispatch = self.inner.parser.dispatch;
        self.inner.parser.marked |= [open, close, unmatched]
            .iter()
            .any(|text| dispatch.holds_mark(text.as_bytes()));
        self.inner.parser.pool[node as usize].kind = Kind::Text(Txt::Slice(unmatched));
        if run.can_open || run.can_close {
            let (quote_idx, overflow) =
                match self.inner.parser.session.intern_delim_quote((open, close)) {
                    Some(idx) => (idx, false),
                    None => (DELIM_QUOTE_OVERFLOW, true),
                };
            if let Some(delim_id) = self.inner.parser.session.delims.push(DelimCell::new(
                self.inner.byte,
                run.can_open,
                run.can_close,
                1,
                position,
                node,
                DELIM_EXT_NONE,
                quote_idx,
            )) {
                if overflow {
                    self.inner
                        .parser
                        .session
                        .delim_quote_overflow
                        .push((delim_id, (open, close)));
                }
            }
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
        let text = keep_owned(&mut self.inner.parser.session.owned, &text);
        let _ = self.inner.parser.push_spanned(Kind::Text(text), start, end);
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
        let _ = self.inner.parser.push_spanned(Kind::Ext(ext), start, end);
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
        let Some(node) = parser.push_spanned(
            Kind::Text(Txt::Slice(&parser.input[start..end])),
            start,
            end,
        ) else {
            return false;
        };
        parser.pos = end;
        if let Some(last) = parser.session.brackets.last_mut() {
            last.bracket_after = true;
        }
        parser.dead_link_openers = parser.dead_link_openers.min(parser.session.brackets.len());
        parser.session.brackets.push(Bracket {
            image: false,
            node,
            bang: None,
            position: end,
            bracket_after: false,
            rescued: false,
            linkish: parser.session.brackets.last().is_some_and(|b| b.linkish),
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
            .session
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
        match parser
            .session
            .literal_failed
            .iter_mut()
            .find(|(k, _)| *k == key)
        {
            Some(entry) => entry.1 = entry.1.min(start),
            None => parser.session.literal_failed.push((key, start)),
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
        let Some(node) = node.get() else {
            return;
        };
        let (ext_idx, overflow_kind) = match self.inner.parser.session.intern_delim_ext(kind.into())
        {
            Ok(idx) => (idx, None),
            Err(kind) => (DELIM_EXT_OVERFLOW, Some(kind)),
        };
        if let Some(delim_id) = self.inner.parser.session.delims.push(DelimCell::new(
            self.inner.byte,
            run.can_open,
            run.can_close,
            run.length,
            position,
            node,
            ext_idx,
            DELIM_QUOTE_NONE,
        )) {
            if let Some(kind) = overflow_kind {
                self.inner
                    .parser
                    .session
                    .delim_ext_overflow
                    .push((delim_id, kind));
            }
        }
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
            .session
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
        self.parser
            .session
            .brackets
            .last()
            .is_some_and(|b| b.linkish)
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
            if parser.session.delims.last_node() == Some(id)
                || parser.session.brackets.last().map(|bracket| bracket.node) == Some(id)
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
                cursor = cell.prev.get();
            } else {
                let chars = text.get(&parser.session.owned);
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
        let Some(link) = self.parser.alloc(kind) else {
            return;
        };
        let Some(child) = self.parser.alloc(Kind::Text(text)) else {
            return;
        };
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
        self.parser.pool[link as usize].first_child = OptId::some(child);
        self.parser.pool[link as usize].last_child = OptId::some(child);
        self.parser.pool[child as usize].parent = OptId::some(link);
        // Append the link to the open list after whatever precedes it.
        let id = link;
        self.parser.pool[id as usize].prev = OptId::from_option(self.parser.tail);
        if let Some(prev) = self.parser.tail {
            self.parser.pool[prev as usize].next = OptId::some(id);
        } else {
            self.parser.head = Some(id);
        }
        self.parser.tail = Some(id);
        self.parser.pos += take;
    }
}

impl<'defs, 'a, 'ext> Parser<'defs, 'a, 'ext> {
    /// A parser for one leaf block's inline text, `text`, working in the
    /// buffers `session` kept from the leaf blocks before it. The
    /// buffers are emptied here rather than when the parser is done, so
    /// a parse that never gave its pool back leaves nothing behind for
    /// the next one to read.
    fn begin(
        session: &'defs mut InlineSession,
        text: &'a str,
        #[cfg(any(feature = "stage1", feature = "_incremental-seam"))] link_defs: LinkDefsSource<
            'defs,
            'a,
        >,
        #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
        link_defs: &'defs HashMap<String, LinkDef<'a>>,
        extensions: Option<&'ext [std::sync::Arc<dyn crate::extension::Extension>]>,
        dispatch: &'defs Dispatch,
        block_span: crate::span::Span,
    ) -> Self {
        // An entry keeps the generation's low bits only; when they
        // wrap, the entries of the generation they wrap back to would
        // read as this one's, so the memo starts empty, as a fresh one
        // reads.
        let memo_gen = session.memo_gen.wrapping_add(1);
        if memo_gen & MEMO_GEN_MASK == 0 {
            session.backticks_memo.clear();
        }
        session.memo_gen = memo_gen;
        session.owned.clear();
        session.exts.clear();
        session.delims.cells.clear();
        session.delims.last = OptId::NONE;
        session.clear_delim_tables();
        session.brackets.clear();
        session.literal_failed.clear();
        let mut pool = crate::session::reuse(std::mem::take(&mut session.pool));
        // About one cell for every eight bytes of text, so a block's
        // cells fit in one allocation rather than a chain of doublings.
        pool.reserve(text.len() / 8 + 8);
        Parser {
            input: text,
            bytes: text.as_bytes(),
            pos: 0,
            pool,
            links: crate::session::reuse(std::mem::take(&mut session.links)),
            reference_memo: session.reference_memo,
            session,
            nested: false,
            cell_cap_hit: false,
            head: None,
            tail: None,
            dead_link_openers: 0,
            skip_comment: false,
            skip_cdata: false,
            skip_declaration: false,
            skip_pi: false,
            extensions,
            dispatch,
            memo_gen,
            scanned_for_backticks: false,
            link_defs,
            #[cfg(feature = "stage1")]
            external_budget: None,
            #[cfg(feature = "_incremental-seam")]
            ref_observer: None,
            bracket_budget: text
                .len()
                .saturating_mul(BRACKET_OFFERS)
                .saturating_add(BRACKET_OFFER_FLOOR),
            block_span,
            problems: Vec::new(),
            #[cfg(any(
                not(target_family = "wasm"),
                feature = "native-gfm",
                feature = "stage1"
            ))]
            collect_problems: true,
            rescue_position: None,
            line_breaks: std::cell::OnceCell::new(),
            marked: false,
            transparent: (0, 0),
            #[cfg(feature = "native-gfm")]
            native_line_end: 0,
            #[cfg(feature = "native-gfm")]
            #[cfg(feature = "native-gfm")]
            native_has_bigram: false,
            #[cfg(feature = "native-gfm")]
            gfm_mask: crate::prepared::GfmMask::NONE,
        }
    }

    /// Gives the pool's grown storage back to the session, so the next
    /// leaf block reuses its capacity instead of allocating from
    /// scratch; the other buffers never left it. It borrows the parser
    /// rather than take it, which would copy the whole parser to pass
    /// it.
    fn give_back(&mut self) {
        self.session.pool = crate::session::reuse(std::mem::take(&mut self.pool));
        self.session.links = crate::session::reuse(std::mem::take(&mut self.links));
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
        while self.pos < self.bytes.len() && !self.cell_cap_hit {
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
                        let Some(bang) =
                            self.push_spanned(Kind::Text(Txt::Slice("!")), self.pos, self.pos + 1)
                        else {
                            break;
                        };
                        self.pos += 1;
                        let Some(id) =
                            self.push_spanned(Kind::Text(Txt::Slice("[")), self.pos, self.pos + 1)
                        else {
                            break;
                        };
                        self.pos += 1;
                        self.push_bracket(true, id, Some(bang));
                    } else {
                        self.pos += 1;
                        let _ =
                            self.push_spanned(Kind::Text(Txt::Slice("!")), self.pos - 1, self.pos);
                    }
                }
                b']' => self.handle_close_bracket(),
                _ => self.handle_text_or_trigger(),
            }
        }
        if !self.cell_cap_hit {
            self.process_emphasis(0);
        }
        if self.cell_cap_hit {
            self.fallback_literal();
        }
    }

    /// Either hands the cursor to the extensions whose trigger byte is
    /// here, or takes the byte as literal text. The hooks on the byte
    /// are asked in registration order until one takes it; a hook that
    /// leaves the cursor where it is took nothing, and the next is
    /// asked. The byte is literal text when none took it.
    fn handle_text_or_trigger(&mut self) {
        let byte = self.bytes[self.pos];
        #[cfg(feature = "native-gfm")]
        if !self.gfm_mask.is_empty() {
            // The run reads on from the byte after this one, so a mark
            // here is noted now.
            self.marked |= self.dispatch.marks[usize::from(byte)];
            if byte == b'~'
                && self
                    .gfm_mask
                    .contains(crate::prepared::GfmMask::STRIKETHROUGH)
            {
                self.handle_native_strike();
                return;
            }
            if (byte == b'w' || byte == b':')
                && self.native_has_bigram
                && self.try_native_autolink(byte)
            {
                return;
            }
            self.handle_text();
            return;
        }
        // Most text starts with a byte that is neither a trigger nor a
        // mark, the only stops that reach here.
        if self.dispatch.stops[usize::from(byte)] && self.trigger_or_mark(byte) {
            return;
        }
        self.handle_text();
    }

    /// Scans a native GFM strikethrough `~` delimiter run without
    /// calling `dyn Extension` hooks.
    #[cfg(feature = "native-gfm")]
    fn handle_native_strike(&mut self) {
        let start = self.pos;
        let (length, can_open, can_close) = self.scan_delims(b'~');
        let Some(node) = self.push_spanned(
            Kind::Text(Txt::Slice(&self.input[start..self.pos])),
            start,
            self.pos,
        ) else {
            return;
        };
        if (can_open || can_close) && length <= 2 {
            let _ = self.session.delims.push(DelimCell::new(
                b'~',
                can_open,
                can_close,
                length,
                self.pos,
                node,
                DELIM_EXT_NATIVE_STRIKE,
                DELIM_QUOTE_NONE,
            ));
        }
    }

    /// Checks that no text outside a link in a native GFM leaf the parse
    /// did not mark holds an `@`: the email walk reads only the marked
    /// leaves, and never a link's text. (An autolink's text, which the
    /// parse jumps over, may hold one.)
    #[cfg(all(debug_assertions, feature = "native-gfm"))]
    fn assert_unmarked_cells(&self) {
        if self.marked || !self.dispatch.marking {
            return;
        }
        let mut lists = vec![self.head];
        while let Some(mut at) = lists.pop() {
            while let Some(id) = at {
                let cell = &self.pool[id as usize];
                at = cell.next.get();
                if !cell.alive {
                    continue;
                }
                match cell.kind {
                    Kind::Text(text) => assert!(
                        !text.get(&self.session.owned).contains('@'),
                        "an unmarked native GFM leaf holds an @ in its text"
                    ),
                    Kind::Link(_) => {}
                    _ => lists.push(cell.first_child.get()),
                }
            }
        }
    }

    /// Attempts a native GFM `www.` or scheme (`http://`/`https://`/`ftp://`)
    /// autolink at the cursor, declining inside link/image brackets.
    #[cfg(feature = "native-gfm")]
    #[inline(never)]
    fn try_native_autolink(&mut self, byte: u8) -> bool {
        if self.session.brackets.last().is_some_and(|b| b.linkish) {
            return false;
        }
        let pos = self.pos;
        if byte == b'w' {
            if !self.bytes[pos..].starts_with(b"www.") {
                return false;
            }
            let preceding = pos.checked_sub(1).map(|p| self.bytes[p]);
            let (data, line_break) = self.native_rest_of_line();
            let Some(link_end) = crate::native_gfm::match_www(preceding, data, line_break) else {
                return false;
            };
            let take = self.char_end(pos.saturating_add(link_end)) - pos;
            let addr = Txt::Slice(&self.input[pos..pos + take]);
            let _ = self.push_spanned(Kind::WwwLink(addr), pos, pos + take);
            self.pos += take;
            return true;
        }
        if !self.bytes[pos..].starts_with(b"://") {
            return false;
        }
        // Only up to 6 ASCII letters before `://` matter: schemes are
        // `ftp` (3), `http` (4), `https` (5); 6+ ASCII letters always fail.
        let mut rewind_start = pos;
        let floor = pos.saturating_sub(6);
        while rewind_start > floor && self.bytes[rewind_start - 1].is_ascii_alphabetic() {
            rewind_start -= 1;
        }
        let before = &self.bytes[rewind_start..pos];
        let (data, line_break) = self.native_rest_of_line();
        let Some((rewind, link_end)) = crate::native_gfm::match_url(before, data, line_break)
        else {
            return false;
        };
        let url = Cow::Borrowed(&self.input[pos - rewind..pos + link_end]);
        self.emit_native_link(rewind, link_end, url);
        true
    }

    /// The rest of the current line from `self.pos` and whether a line
    /// break follows, using a single cached endpoint (O(N), 0 allocs).
    #[cfg(feature = "native-gfm")]
    #[inline]
    fn native_rest_of_line(&mut self) -> (&'a [u8], bool) {
        if self.pos >= self.native_line_end {
            self.native_line_end = crate::scan::find_any(self.bytes, self.pos, *b"\n\r");
        }
        let end = self.native_line_end;
        (&self.bytes[self.pos..end], end < self.bytes.len())
    }

    /// Emits a native autolink cell, matching `TriggerInner::emit_link`
    /// with zero allocation for borrowed URLs.
    #[cfg(feature = "native-gfm")]
    fn emit_native_link(&mut self, rewind: usize, take: usize, url: Cow<'a, str>) {
        let mut actual_rewind = if rewind > 0 {
            let mut inner = TriggerInner {
                byte: b':',
                pending: None,
                parser: self,
            };
            inner.unput(rewind)
        } else {
            0
        };
        actual_rewind = actual_rewind.min(self.pos);
        while !self.input.is_char_boundary(self.pos - actual_rewind) {
            actual_rewind += 1;
        }
        let take = self.char_end(self.pos.saturating_add(take)) - self.pos;
        let text = Txt::Slice(&self.input[self.pos - actual_rewind..self.pos + take]);
        let kind = self.link_kind(crate::node::LinkData {
            url,
            title: None,
            image: false,
            reference: None,
        });
        let Some(link) = self.alloc(kind) else {
            return;
        };
        let Some(child) = self.alloc(Kind::Text(text)) else {
            return;
        };
        {
            let (start, end) = ((self.pos - actual_rewind) as u32, (self.pos + take) as u32);
            let lc = &mut self.pool[link as usize];
            lc.start = start;
            lc.end = end;
            let cc = &mut self.pool[child as usize];
            cc.start = start;
            cc.end = end;
        }
        self.pool[link as usize].first_child = OptId::some(child);
        self.pool[link as usize].last_child = OptId::some(child);
        self.pool[child as usize].parent = OptId::some(link);
        self.pool[link as usize].prev = OptId::from_option(self.tail);
        if let Some(prev) = self.tail {
            self.pool[prev as usize].next = OptId::some(link);
        } else {
            self.head = Some(link);
        }
        self.tail = Some(link);
        self.nested = true;
        self.pos += take;
    }

    /// Whether a hook on the trigger `byte` at the cursor took it. A
    /// mark is never a trigger: the text run starts at it, and the
    /// block is marked, since the run reads on from the byte after its
    /// first.
    #[cfg_attr(not(target_family = "wasm"), inline(never))]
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
            if self.cell_cap_hit {
                return true;
            }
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

    /// Maximum number of inline cells addressable by `OptId` (`u32::MAX`).
    #[inline(always)]
    fn cell_cap(&self) -> usize {
        #[cfg(test)]
        {
            self.session.cell_cap.unwrap_or(u32::MAX as usize)
        }
        #[cfg(not(test))]
        {
            u32::MAX as usize
        }
    }

    /// Replaces a partial parse that hit the `u32` cell index cap with a
    /// single literal text cell covering the subject, guaranteeing a
    /// defined, panic-free fallback for both AST attach and HTML walks.
    #[cold]
    fn fallback_literal(&mut self) {
        self.pool.clear();
        self.links.clear();
        self.session.exts.clear();
        self.session.delims.cells.clear();
        self.session.delims.last = OptId::NONE;
        self.session.brackets.clear();
        self.nested = false;
        self.head = None;
        self.tail = None;
        self.marked = self.dispatch.holds_mark(self.bytes);
        if self.input.is_empty() || self.cell_cap() == 0 {
            return;
        }
        let end = self.input.len().min(u32::MAX as usize) as u32;
        self.pool.push(Cell {
            kind: Kind::Text(Txt::Slice(self.input)),
            prev: OptId::NONE,
            next: OptId::NONE,
            first_child: OptId::NONE,
            last_child: OptId::NONE,
            parent: OptId::NONE,
            start: 0,
            end,
            alive: true,
        });
        self.head = Some(0);
        self.tail = Some(0);
    }

    /// Allocates a cell and appends it to the output list, or latches
    /// `cell_cap_hit` and returns `None` when the `u32` cell cap is reached.
    fn push(&mut self, kind: Kind<'a>) -> Option<u32> {
        let len = self.pool.len();
        if len >= self.cell_cap() {
            self.cell_cap_hit = true;
            return None;
        }
        let id = len as u32;
        self.pool.push(Cell {
            kind,
            prev: OptId::from_option(self.tail),
            next: OptId::NONE,
            first_child: OptId::NONE,
            last_child: OptId::NONE,
            parent: OptId::NONE,
            start: 0,
            end: 0,
            alive: true,
        });
        if let Some(prev) = self.tail {
            self.pool[prev as usize].next = OptId::some(id);
        } else {
            self.head = Some(id);
        }
        self.tail = Some(id);
        Some(id)
    }

    /// Allocates a cell with its byte range in the inline text and
    /// appends it to the output list, returning `None` on cell cap overflow.
    fn push_spanned(&mut self, kind: Kind<'a>, start: usize, end: usize) -> Option<u32> {
        let id = self.push(kind)?;
        let cell = &mut self.pool[id as usize];
        cell.start = start as u32;
        cell.end = end as u32;
        Some(id)
    }

    /// `text` as a cell's text: a borrowed string as it is, an owned
    /// one copied into `owned` (see [`Txt`]).
    fn keep(&mut self, text: Cow<'a, str>) -> Txt<'a> {
        match text {
            Cow::Borrowed(text) => Txt::Slice(text),
            Cow::Owned(text) => keep_owned(&mut self.session.owned, &text),
        }
    }

    /// Keeps an extension's node for a cell to name (see [`Kind::Ext`]).
    fn keep_ext(&mut self, node: crate::extension::ExtNode) -> u32 {
        let at = self.session.exts.len() as u32;
        #[cfg(feature = "_incremental-seam")]
        self.session.exts.push(Some(node));
        #[cfg(not(feature = "_incremental-seam"))]
        self.session.exts.push(Some(Box::new(node)));
        at
    }

    /// Allocates a detached container cell (not in any list yet), or latches
    /// `cell_cap_hit` and returns `None` when the `u32` cell cap is reached.
    fn alloc(&mut self, kind: Kind<'a>) -> Option<u32> {
        let len = self.pool.len();
        if len >= self.cell_cap() {
            self.cell_cap_hit = true;
            return None;
        }
        self.nested = true;
        let id = len as u32;
        self.pool.push(Cell {
            kind,
            prev: OptId::NONE,
            next: OptId::NONE,
            first_child: OptId::NONE,
            last_child: OptId::NONE,
            parent: OptId::NONE,
            start: 0,
            end: 0,
            alive: true,
        });
        Some(id)
    }

    /// Inserts an allocated container before `at` in its list.
    fn insert_before(&mut self, id: u32, at: u32) {
        let prev = self.pool[at as usize].prev;
        self.pool[id as usize].prev = prev;
        self.pool[id as usize].next = OptId::some(at);
        self.pool[at as usize].prev = OptId::some(id);
        match prev.get() {
            Some(p) => self.pool[p as usize].next = OptId::some(id),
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
        if let Some(p) = parent.get() {
            let container = &mut self.pool[p as usize];
            if container.first_child.eq_id(id) {
                container.first_child = next;
            }
            if container.last_child.eq_id(id) {
                container.last_child = prev;
            }
        }
        if let Some(p) = prev.get() {
            self.pool[p as usize].next = next;
        } else if self.head == Some(id) {
            self.head = next.get();
        }
        if let Some(n) = next.get() {
            self.pool[n as usize].prev = prev;
        } else if self.tail == Some(id) {
            self.tail = prev.get();
        }
        let cell = &mut self.pool[id as usize];
        cell.prev = OptId::NONE;
        cell.next = OptId::NONE;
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
        let mut id = self.session.delims.last.get();
        while let Some(cur) = id {
            let (prev, cell_position) = {
                let cell = &self.session.delims.cells[cur as usize];
                (cell.prev.get(), cell.position as usize)
            };
            if cell_position <= position {
                break;
            }
            self.session.delims.remove(cur);
            id = prev;
        }
    }

    /// Pushes a bracket onto the bracket stack.
    fn push_bracket(&mut self, image: bool, node: u32, bang: Option<u32>) {
        if let Some(last) = self.session.brackets.last_mut() {
            last.bracket_after = true;
        }
        // A bracket opening exactly where a failed attempt rewound is
        // that attempt's own retry, not a second mistake: flag it and
        // consume the marker. Anything opening elsewhere clears it.
        // `self.pos` sits just past the `[` here, so the `[` right
        // after the rewind matches `rescue + 1`.
        let rescued = self.rescue_position.take() == Some(self.pos - 1);
        // The brackets a link closed after are those still on the
        // stack below this one.
        self.dead_link_openers = self.dead_link_openers.min(self.session.brackets.len());
        self.session.brackets.push(Bracket {
            image,
            node,
            bang,
            position: self.pos,
            bracket_after: false,
            rescued,
            ext: None,
            linkish: true,
        });
    }

    /// Scans plain text up to the next special character. The run
    /// reads on from the byte after its first, which the caller looked
    /// at: a mark there is noted already.
    fn handle_text(&mut self) {
        let start = self.pos;
        let scan_from = start + 1;
        // On the native GFM autolink path, the run also ends at each
        // autolink bigram (`ww`, `:/`), where the next run tries it.
        #[allow(unused_mut)]
        let mut end = self
            .dispatch
            .next_stop(self.bytes, scan_from, &mut self.marked);
        // In a link's text no autolink starts, so the run reads on past
        // the bigrams.
        #[cfg(feature = "native-gfm")]
        if self.dispatch.native_bigrams && self.session.brackets.last().is_some_and(|b| b.linkish) {
            while end < self.bytes.len() && self.dispatch.guarded[usize::from(self.bytes[end])] {
                end = self
                    .dispatch
                    .next_stop(self.bytes, end + 1, &mut self.marked);
            }
        }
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
        let _ = self.push_spanned(Kind::Text(Txt::Slice(text)), start, start + text_len);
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
        let _ = self.push_spanned(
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
                let Some(esc) = self.alloc(Kind::Escaped) else {
                    return;
                };
                let Some(text) =
                    self.alloc(Kind::Text(Txt::Slice(&self.input[self.pos - 1..self.pos])))
                else {
                    return;
                };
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
                self.pool[text as usize].parent = OptId::some(esc);
                self.pool[esc as usize].first_child = OptId::some(text);
                self.pool[esc as usize].last_child = OptId::some(text);
                self.append(esc);
            }
            Some(b'\r') | Some(b'\n') => {
                let bs = (self.pos - 1) as u32;
                let nl_end = self.handle_newline_raw() as u32;
                let _ = self.push_spanned(Kind::HardBreak, bs as usize, nl_end as usize);
            }
            _ => {
                let _ = self.push_spanned(Kind::Text(Txt::Slice("\\")), self.pos - 1, self.pos);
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
            let entry = self
                .session
                .backticks_memo
                .get(numticks)
                .copied()
                .unwrap_or(0);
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
            let _ = self.push_spanned(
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
                let _ =
                    self.push_spanned(Kind::Code(Txt::Slice(content)), startpos - numticks, closer);
            }
            None => {
                self.scanned_for_backticks = true;
                self.pos = startpos;
                let _ = self.push_spanned(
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
                    if self.session.backticks_memo.len() <= numticks {
                        self.session.backticks_memo.resize(numticks + 1, 0);
                    }
                    // Keep the furthest run of each length. A scan that
                    // starts after an earlier full scan sees only runs
                    // before the ones that scan recorded; overwriting
                    // them would make the optimistic check reject a
                    // later run that does have a closer (`` ```a `c` `c` ``
                    // left the second span literal), which the reference
                    // parser does too, though the specification and
                    // commonmark.js do not.
                    let slot = &mut self.session.backticks_memo[numticks];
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
    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn handle_entity(&mut self) {
        self.pos += 1;
        let amp = self.pos - 1;
        match entities::scan_entity(&self.input[self.pos..]) {
            Some((entity, len)) => {
                self.pos += len;
                let text = match entity {
                    entities::Entity::Named(text) => {
                        self.marked |= self.dispatch.holds_mark(text.as_bytes());
                        Txt::Slice(text)
                    }
                    entities::Entity::Numeric(ch) => {
                        let mut buf = [0u8; 4];
                        let text = ch.encode_utf8(&mut buf);
                        self.marked |= self.dispatch.holds_mark(text.as_bytes());
                        keep_owned(&mut self.session.owned, text)
                    }
                };
                let _ = self.push_spanned(Kind::Text(text), amp, self.pos);
            }
            None => {
                let _ = self.push_spanned(Kind::Text(Txt::Slice("&")), amp, self.pos);
            }
        }
    }

    /// Scans an emphasis delimiter run and records it.
    fn handle_delim(&mut self, ch: u8) {
        let (numdelims, can_open, can_close) = self.scan_delims(ch);
        let text = Txt::Slice(&self.input[self.pos - numdelims..self.pos]);
        let Some(id) = self.push_spanned(Kind::Text(text), self.pos - numdelims, self.pos) else {
            return;
        };
        if can_open || can_close {
            let _ = self.session.delims.push(DelimCell::new(
                ch,
                can_open,
                can_close,
                numdelims,
                // The position after the run, as in the reference parser.
                self.pos,
                id,
                DELIM_EXT_NONE,
                DELIM_QUOTE_NONE,
            ));
        }
    }

    /// Measures a delimiter run at the cursor, applying the flanking rules.
    ///
    /// Extension trigger bytes are transparent when measuring the
    /// characters around a run, as in the reference implementations'
    /// skip-character walk: in `a\~~b` the run's preceding character is
    /// `a`, not the escaped tilde.
    #[inline(always)]
    fn flanking_range(
        &mut self,
        start: usize,
        end: usize,
    ) -> (Option<char>, Option<char>, bool, bool) {
        let before_char = self.char_before(start);
        let after_char = self.char_at(end);
        let (left, right) = flanking(before_char, after_char);
        (before_char, after_char, left, right)
    }

    fn scan_delims(&mut self, ch: u8) -> (usize, bool, bool) {
        let start = self.pos;
        let mut numdelims = 0usize;
        while self.bytes.get(self.pos) == Some(&ch) {
            self.pos += 1;
            numdelims += 1;
        }
        let (before_char, after_char, left, right) = self.flanking_range(start, self.pos);
        let left_flanking = numdelims > 0 && left;
        let right_flanking = numdelims > 0 && right;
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
        let start = self.pos;
        self.pos += 1;
        let (before_char, _, left_flanking, right_flanking) = self.flanking_range(start, self.pos);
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
        let Some(id) = self.push_spanned(Kind::Text(Txt::Slice("[")), self.pos, self.pos + 1)
        else {
            return;
        };
        self.pos += 1;
        self.push_bracket(false, id, None);
    }

    /// Closes a bracket an extension's trigger opened: everything after
    /// its marker becomes the children of the extension's node, which
    /// spans the marker through the `]`. No link is looked for, and the
    /// brackets before it stay as they were.
    fn close_ext_bracket(&mut self, opener_index: usize, end: usize) {
        let bracket = self
            .session
            .brackets
            .pop()
            .expect("the opener is on the stack");
        let ExtBracket {
            kind,
            attrs,
            marker,
        } = *bracket.ext.expect("an extension bracket");
        let opener_node = bracket.node;
        let opener_position = bracket.position;
        debug_assert_eq!(opener_index, self.session.brackets.len());
        let ext = self.keep_ext(crate::extension::ExtNode { kind, attrs });
        let Some(ext_id) = self.alloc(Kind::Ext(ext)) else {
            return;
        };
        {
            let cell = &mut self.pool[ext_id as usize];
            cell.start = opener_position.saturating_sub(marker) as u32;
            cell.end = end as u32;
        }
        let first = self.pool[opener_node as usize].next.get();
        let last = self.tail;
        if let Some(f) = first {
            self.pool[ext_id as usize].first_child = OptId::some(f);
            self.pool[ext_id as usize].last_child = OptId::from_option(last);
            self.pool[f as usize].prev = OptId::NONE;
            let mut id = Some(f);
            while let Some(current) = id {
                self.pool[current as usize].parent = OptId::some(ext_id);
                id = self.pool[current as usize].next.get();
            }
            if let Some(l) = last {
                self.pool[l as usize].next = OptId::NONE;
            }
        }
        self.pool[opener_node as usize].next = OptId::NONE;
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
        let Some(opener_index) = (self.session.brackets.len()).checked_sub(1) else {
            let _ = self.push_spanned(Kind::Text(Txt::Slice("]")), initial_pos - 1, initial_pos);
            return;
        };
        if self.session.brackets[opener_index].ext.is_some() {
            self.close_ext_bracket(opener_index, initial_pos);
            return;
        }
        let is_image = self.session.brackets[opener_index].image;
        if !is_image && opener_index < self.dead_link_openers {
            self.session.brackets.pop();
            let _ = self.push_spanned(Kind::Text(Txt::Slice("]")), initial_pos - 1, initial_pos);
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
                    matched = Some((
                        // Whitespace at either end stays; only angle
                        // brackets let a destination have it.
                        unescape(&self.input[url_start..url_start + url_len]),
                        (endtitle > starttitle)
                            .then(|| clean_title(&self.input[starttitle..endtitle])),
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
                if label.is_empty() && len > 2 {
                    // Whitespace-only brackets (`[ ]`, `[\t]`, `[\n]`) are
                    // neither a link label nor the literal `[]` of a
                    // collapsed reference link (CommonMark 0.31.2): leave
                    // the brackets unconsumed so the first group can
                    // resolve as a shortcut reference.
                    self.pos = initial_pos;
                } else {
                    self.pos += len;
                    scanned_label = Some(label);
                }
            } else {
                self.pos = initial_pos;
            }
            let shortcut = scanned_label.is_none_or(str::is_empty)
                && !self.session.brackets[opener_index].bracket_after;
            let mut raw_label = scanned_label;
            if shortcut {
                // The link text itself becomes the label.
                let text_start = self.session.brackets[opener_index].position;
                raw_label = Some(&self.input[text_start..initial_pos - 1]);
            }
            #[cfg(feature = "_incremental-seam")]
            if let (Some(label), Some(obs)) = (raw_label, self.ref_observer.as_deref_mut()) {
                self.session.label_scratch.clear();
                crate::parser::normalize_label_into(label, &mut self.session.label_scratch);
                if !self.session.label_scratch.is_empty() {
                    obs.push(&self.session.label_scratch);
                }
            }
            #[cfg(any(
                not(target_family = "wasm"),
                feature = "native-gfm",
                feature = "stage1"
            ))]
            let lookup_label = raw_label.filter(|_| !self.link_defs.is_empty());
            #[cfg(not(any(
                not(target_family = "wasm"),
                feature = "native-gfm",
                feature = "stage1"
            )))]
            let lookup_label = raw_label;
            if let Some(label) = lookup_label {
                self.session.label_scratch.clear();
                crate::parser::normalize_label_into(label, &mut self.session.label_scratch);
                // Compute reference cost WITHOUT cloning any destination/title;
                // only resolve/clone payloads AFTER budget reservation succeeds.
                #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
                let found_cost = self.link_defs.get_cost(self.session.label_scratch.as_str());
                #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
                let found_def = self.link_defs.get(self.session.label_scratch.as_str());
                #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
                let found_cost = found_def.map(|def| {
                    def.destination.len() + def.title.as_ref().map_or(0, |title| title.len())
                });

                let cost = found_cost.unwrap_or(0);
                #[cfg(feature = "stage1")]
                let reserved = if let Some(ext) = self.external_budget {
                    if cost == 0 {
                        true
                    } else if ext.try_reserve(cost) {
                        self.session.reference_budget =
                            self.session.reference_budget.saturating_sub(cost);
                        true
                    } else {
                        false
                    }
                } else if cost > self.session.reference_budget {
                    false
                } else {
                    self.session.reference_budget -= cost;
                    true
                };
                #[cfg(not(feature = "stage1"))]
                let reserved = if cost > self.session.reference_budget {
                    false
                } else {
                    self.session.reference_budget -= cost;
                    true
                };
                over_budget = !reserved;
                self.session.reference_capped |= over_budget;
                if found_cost.is_some() && !over_budget {
                    #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
                    let parts = self
                        .link_defs
                        .get_parts(self.session.label_scratch.as_str());
                    #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
                    let parts = found_def.map(|def| (def.destination.clone(), def.title.clone()));
                    if let Some((dest, title)) = parts {
                        matched = Some((dest, title));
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
            }
            broken_label = raw_label;
        }

        match matched {
            Some((url, title)) => {
                let opener_node = self.session.brackets[opener_index].node;
                let opener_position = self.session.brackets[opener_index].position;
                let kind = self.link_kind(crate::node::LinkData {
                    url,
                    title,
                    image: is_image,
                    reference,
                });
                let Some(link_id) = self.alloc(kind) else {
                    return;
                };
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
                let first = self.pool[opener_node as usize].next.get();
                let last = self.tail;
                if let Some(f) = first {
                    self.pool[link_id as usize].first_child = OptId::some(f);
                    self.pool[link_id as usize].last_child = OptId::from_option(last);
                    self.pool[f as usize].prev = OptId::NONE;
                    let mut id = Some(f);
                    while let Some(current) = id {
                        self.pool[current as usize].parent = OptId::some(link_id);
                        id = self.pool[current as usize].next.get();
                    }
                    if let Some(l) = last {
                        self.pool[l as usize].next = OptId::NONE;
                    }
                }
                self.pool[opener_node as usize].next = OptId::NONE;
                self.tail = Some(opener_node);
                self.insert_before(link_id, opener_node);
                self.kill(opener_node);
                // A matched image takes its marker with it.
                if let Some(bang) = self.session.brackets[opener_index].bang {
                    self.kill(bang);
                }
                self.process_emphasis(opener_position);
                self.session.brackets.pop();
                if !is_image {
                    self.dead_link_openers = self.session.brackets.len();
                }
            }
            None => {
                // An extension may claim the group as one inline node.
                // The hooks materialize the group's text lazily —
                // through content_starts_with first — so the plain
                // path and bracket-heavy input stay linear.
                let opener_node = self.session.brackets[opener_index].node;
                let opener_position = self.session.brackets[opener_index].position;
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
                    let Some(ext_id) = self.alloc(Kind::Ext(ext)) else {
                        return;
                    };
                    // The node covers the bracket group like a link
                    // does: from the `[` (or `![`) through the bytes
                    // the claim kept. The bracket stack records the
                    // position just past the `[`. A content claim's
                    // real end arrives from the walk below; this
                    // stays zero-width until then.
                    {
                        let group_start = if self.session.brackets[opener_index].image {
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
                            let mut id = self.pool[opener_node as usize].next.get();
                            while let Some(cur) = id {
                                let next = self.pool[cur as usize].next.get();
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
                            let mut id = self.pool[opener_node as usize].next.get();
                            while let Some(cur) = id {
                                id = self.pool[cur as usize].next.get();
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
                                    let chars = text.get(&self.session.owned);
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
                                    let Some(rest_id) = self.alloc(Kind::Text(rest)) else {
                                        return;
                                    };
                                    {
                                        let head_end = self.pool[cur as usize].end;
                                        let rc = &mut self.pool[rest_id as usize];
                                        rc.start = head_end;
                                        rc.end = cell_end;
                                    }
                                    let cur_next = self.pool[cur as usize].next;
                                    self.pool[cur as usize].next = OptId::some(rest_id);
                                    self.pool[rest_id as usize].prev = OptId::some(cur);
                                    self.pool[rest_id as usize].next = cur_next;
                                    match cur_next.get() {
                                        Some(n) => {
                                            self.pool[n as usize].prev = OptId::some(rest_id);
                                        }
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
                                self.pool[ext_id as usize].first_child = OptId::some(first_kept);
                                self.pool[ext_id as usize].last_child = OptId::some(last_kept);
                                self.pool[first_kept as usize].prev = OptId::NONE;
                                self.pool[last_kept as usize].next = OptId::NONE;
                                for &cell in &kept {
                                    self.pool[cell as usize].parent = OptId::some(ext_id);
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
                                        self.pool[ext_id as usize].next = OptId::some(l);
                                        self.pool[l as usize].prev = OptId::some(ext_id);
                                    }
                                    None => {
                                        self.pool[ext_id as usize].next = OptId::NONE;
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
                    self.session.brackets.pop();
                } else {
                    // A retried group — the parser's own re-scan after
                    // the rewind below — has already had its author
                    // mistake reported by the attempt it retries; its
                    // failure records nothing new.
                    let retried = self.session.brackets[opener_index].rescued;
                    self.session.brackets.pop();
                    self.pos = initial_pos;
                    let _ = self.push_spanned(
                        Kind::Text(Txt::Slice("]")),
                        initial_pos - 1,
                        initial_pos,
                    );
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
                        #[cfg(any(
                            not(target_family = "wasm"),
                            feature = "native-gfm",
                            feature = "stage1"
                        ))]
                        let emit_problem = self.collect_problems;
                        #[cfg(not(any(
                            not(target_family = "wasm"),
                            feature = "native-gfm",
                            feature = "stage1"
                        )))]
                        let emit_problem = true;
                        if emit_problem {
                            let message = match broken_label.filter(|label| !label.is_empty()) {
                                Some(label) if over_budget => format!(
                                    "the link reference '{label}' is left as text: the \
                                     document's references passed the expansion limit"
                                ),
                                Some(label) => {
                                    format!("no link reference definition for '{label}'")
                                }
                                None => String::from(
                                    "no link reference definition for the bracket group",
                                ),
                            };
                            self.problems
                                .push(crate::problems::Problem::new(message, self.block_span));
                        }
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
    #[inline(always)]
    fn process_emphasis(&mut self, stack_bottom: usize) {
        if self.session.delims.last.is_none() {
            return;
        }
        self.process_emphasis_nonempty(stack_bottom);
    }

    #[cfg_attr(not(target_family = "wasm"), inline(never))]
    fn process_emphasis_nonempty(&mut self, stack_bottom: usize) {
        let mut openers_bottom = [stack_bottom; 15];
        #[cfg(feature = "native-gfm")]
        let mut strike_bottom = [stack_bottom; 4];
        // Extensions and non-ASCII-quote custom quotes key their bottoms by
        // `(delimiter byte, deduplicated ext_idx, (len % 3) + 3 * can_open)`.
        // First 8 distinct keys stay inline on the stack (0 heap allocs),
        // overflowing cleanly into `ext_map` (`O(log N)` worst-case).
        // When many distinct extension kinds are present, `ext_map` also
        // indexes per-kind active opener chains (`ext_opener_nodes`) so
        // closers never scan linearly across unrelated kinds.
        let mut ext_bottom_inline = [(0u8, 0u16, 0u8, 0usize); 8];
        let mut ext_bottom_len = 0usize;
        let mut ext_map: BTreeMap<DelimMapKey, usize> = BTreeMap::new();
        // Move back to the first relevant delimiter: the last one whose
        // position is at or after the stack bottom.
        let mut closer: Option<u32> = None;
        let mut candidate = self.session.delims.last.get();
        while let Some(id) = candidate {
            let cell = self.session.delims.cells[id as usize];
            if (cell.position as usize) < stack_bottom {
                break;
            }
            closer = Some(id);
            candidate = cell.prev.get();
        }
        if closer.is_none() {
            return;
        }
        let use_ext_opener_index =
            self.session.delim_ext_indexed || !self.session.delim_ext_overflow.is_empty();
        // Compact push-indexed node storage `(delim_id, prev_node_idx)`:
        // stays empty (0 bytes) until an active extension opener is actually
        // pushed, so storage and initialization are strictly O(pushed_openers)
        // with zero dependency on historical `delims.cells.len()`.
        let mut ext_opener_nodes: Vec<(u32, OptId)> = Vec::new();
        // Now move forward, looking for closers and handling each.
        while let Some(closer_id) = closer {
            if self.cell_cap_hit {
                break;
            }
            let closer_cell = self.session.delims.cells[closer_id as usize];
            let closer_ch = closer_cell.ch;
            let closer_can_open = closer_cell.can_open();
            let closer_ext_idx = closer_cell.ext_idx;
            let is_ext = closer_cell.is_ext();
            let closer_has_quote = closer_cell.has_quote();
            #[cfg(feature = "native-gfm")]
            let is_native_strike = closer_ext_idx == DELIM_EXT_NATIVE_STRIKE;
            #[cfg(not(feature = "native-gfm"))]
            let is_native_strike = false;
            if !closer_cell.can_close() {
                if use_ext_opener_index && is_ext && !is_native_strike && closer_can_open {
                    self.push_ext_opener(
                        &mut ext_map,
                        &mut ext_opener_nodes,
                        closer_ch,
                        closer_ext_idx,
                        closer_has_quote,
                        closer_id,
                    );
                }
                closer = closer_cell.next.get();
                continue;
            }
            let closer_len = closer_cell.length as usize;
            let closer_position = closer_cell.position as usize;
            let closer_quote_idx = closer_cell.quote_idx;
            let closer_is_ext_overflow = closer_ext_idx == DELIM_EXT_OVERFLOW;
            let closer_mod3 = closer_len % 3;
            let openers_bottom_index = match closer_ch {
                b'"' => 0,
                b'\'' => 1,
                b'_' => 2 + (if closer_can_open { 3 } else { 0 }) + closer_mod3,
                b'*' => 8 + (if closer_can_open { 3 } else { 0 }) + closer_mod3,
                _ => 0,
            };
            let ext_bottom_slot = (closer_mod3 + if closer_can_open { 3 } else { 0 }) as u8;
            let uses_ext_bottom =
                is_ext || (closer_has_quote && !matches!(closer_ch, b'"' | b'\''));
            #[cfg(feature = "native-gfm")]
            let strike_slot = usize::from(closer_len >= 2) | (usize::from(closer_can_open) << 1);
            let bottom = if is_native_strike {
                #[cfg(feature = "native-gfm")]
                {
                    strike_bottom[strike_slot]
                }
                #[cfg(not(feature = "native-gfm"))]
                {
                    stack_bottom
                }
            } else if uses_ext_bottom {
                if closer_is_ext_overflow {
                    if ext_map.is_empty() {
                        stack_bottom
                    } else if let Some(closer_name) =
                        self.session.delim_ext_overflow_name(closer_id)
                    {
                        ext_map
                            .get(&DelimMapKey::Named(
                                DELIM_KEY_NAMED_BOTTOM,
                                closer_ch,
                                ext_bottom_slot,
                                closer_name.clone(),
                            ))
                            .copied()
                            .unwrap_or(stack_bottom)
                    } else {
                        stack_bottom
                    }
                } else {
                    Self::ext_bottom_pos(
                        &ext_bottom_inline[..ext_bottom_len],
                        &ext_map,
                        closer_ch,
                        closer_ext_idx,
                        ext_bottom_slot,
                        stack_bottom,
                    )
                }
            } else {
                openers_bottom[openers_bottom_index]
            };
            // Look backwards for the first matching opener.
            let mut opener_found = false;
            let mut opener_id = None;
            let closer_mod3_zero = closer_mod3 == 0;
            if use_ext_opener_index && is_ext && !is_native_strike {
                if let Some(o) = self.find_ext_opener_indexed(
                    &mut ext_map,
                    &mut ext_opener_nodes,
                    closer_ch,
                    closer_ext_idx,
                    closer_has_quote,
                    closer_id,
                    closer_can_open,
                    closer_len,
                    closer_mod3_zero,
                    bottom,
                ) {
                    opener_found = true;
                    opener_id = Some(o);
                }
            } else {
                let mut opener = closer_cell.prev.get();
                let cells = &self.session.delims.cells;
                let closer_overflow_name = if closer_is_ext_overflow {
                    self.session.delim_ext_overflow_name(closer_id)
                } else {
                    None
                };
                while let Some(o) = opener {
                    let cell = cells[o as usize];
                    if (cell.position as usize) < bottom {
                        break;
                    }
                    if cell.can_open()
                        && cell.ch == closer_ch
                        && cell.ext_idx == closer_ext_idx
                        && (!closer_is_ext_overflow
                            || self.session.delim_ext_overflow_name(o) == closer_overflow_name)
                        && cell.has_quote() == closer_has_quote
                        && (!(closer_can_open || cell.can_close())
                            || closer_mod3_zero
                            || (cell.length as usize + closer_len) % 3 != 0)
                    {
                        opener_found = true;
                        opener_id = Some(o);
                        break;
                    }
                    opener = cell.prev.get();
                }
            }
            let old_closer = closer_id;
            if closer_has_quote {
                let (open, close) = if closer_quote_idx == DELIM_QUOTE_OVERFLOW {
                    self.session
                        .delim_quote_overflow_pair(closer_id)
                        .expect("overflow quote delimiter recorded in delim_quote_overflow")
                } else {
                    self.session.delim_quotes[usize::from(closer_quote_idx)]
                };
                // A closing quote takes its closing text whether or not
                // it found an opener; a pair also turns the opener's.
                let closer_node = closer_cell.node;
                self.pool[closer_node as usize].kind = Kind::Text(Txt::Slice(close));
                closer = self.session.delims.cells[closer_id as usize].next.get();
                if let Some(opener_id) = opener_id {
                    let opener_node = self.session.delims.cells[opener_id as usize].node;
                    self.pool[opener_node as usize].kind = Kind::Text(Txt::Slice(open));
                    self.session.delims.remove(opener_id);
                    self.session.delims.remove(closer_id);
                }
            } else if is_ext {
                if opener_found {
                    let opener_id = opener_id.expect("checked above");
                    closer = self.insert_extension(opener_id, closer_id, closer_ext_idx);
                } else {
                    closer = self.session.delims.cells[closer_id as usize].next.get();
                }
            } else if closer_ch == b'*' || closer_ch == b'_' {
                if opener_found {
                    let opener_id = opener_id.unwrap();
                    closer = self.insert_emphasis(opener_id, closer_id);
                    if self.cell_cap_hit {
                        break;
                    }
                } else {
                    closer = self.session.delims.cells[closer_id as usize].next.get();
                }
            } else {
                closer = self.session.delims.cells[closer_id as usize].next.get();
            }
            if !opener_found {
                if is_native_strike {
                    #[cfg(feature = "native-gfm")]
                    {
                        strike_bottom[strike_slot] = closer_position;
                    }
                } else if uses_ext_bottom {
                    if closer_is_ext_overflow {
                        if let Some(closer_name) = self.session.delim_ext_overflow_name(closer_id) {
                            ext_map.insert(
                                DelimMapKey::Named(
                                    DELIM_KEY_NAMED_BOTTOM,
                                    closer_ch,
                                    ext_bottom_slot,
                                    closer_name.clone(),
                                ),
                                closer_position,
                            );
                        }
                    } else {
                        Self::set_ext_bottom(
                            &mut ext_bottom_inline,
                            &mut ext_bottom_len,
                            &mut ext_map,
                            closer_ch,
                            closer_ext_idx,
                            ext_bottom_slot,
                            closer_position,
                        );
                    }
                } else {
                    openers_bottom[openers_bottom_index] = closer_position;
                }
                if !closer_can_open {
                    self.session.delims.remove(old_closer);
                }
            }
            if use_ext_opener_index
                && closer != Some(old_closer)
                && is_ext
                && !is_native_strike
                && closer_can_open
                && self.session.delims.cells[old_closer as usize].is_active()
            {
                self.push_ext_opener(
                    &mut ext_map,
                    &mut ext_opener_nodes,
                    closer_ch,
                    closer_ext_idx,
                    closer_has_quote,
                    old_closer,
                );
            }
        }
        // Free all delimiters from stack_bottom on.
        while let Some(id) = self.session.delims.last.get() {
            if (self.session.delims.cells[id as usize].position as usize) < stack_bottom {
                break;
            }
            self.session.delims.remove(id);
        }
    }

    #[cold]
    #[inline(never)]
    fn ext_opener_key(
        &self,
        ch: u8,
        ext_idx: u16,
        has_quote: bool,
        delim_id: u32,
    ) -> Option<DelimMapKey> {
        if ext_idx == DELIM_EXT_OVERFLOW {
            let name = self.session.delim_ext_overflow_name(delim_id)?;
            Some(DelimMapKey::Named(
                DELIM_KEY_NAMED_OPENER,
                ch,
                u8::from(has_quote),
                name.clone(),
            ))
        } else {
            Some(DelimMapKey::Int(
                DELIM_KEY_INT_OPENER,
                ext_bottom_key(ch, ext_idx, u8::from(has_quote)),
            ))
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn push_ext_opener(
        &self,
        ext_map: &mut BTreeMap<DelimMapKey, usize>,
        ext_opener_nodes: &mut Vec<(u32, OptId)>,
        ch: u8,
        ext_idx: u16,
        has_quote: bool,
        delim_id: u32,
    ) {
        if ext_opener_nodes.len() >= u32::MAX as usize {
            return;
        }
        if let Some(key) = self.ext_opener_key(ch, ext_idx, has_quote, delim_id) {
            let node_idx = ext_opener_nodes.len() as u32;
            let prev = ext_map.insert(key, node_idx as usize);
            let prev_node = prev.map_or(OptId::NONE, |raw| OptId(raw as u32));
            ext_opener_nodes.push((delim_id, prev_node));
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn find_ext_opener_indexed(
        &self,
        ext_map: &mut BTreeMap<DelimMapKey, usize>,
        ext_opener_nodes: &mut [(u32, OptId)],
        closer_ch: u8,
        closer_ext_idx: u16,
        closer_has_quote: bool,
        closer_id: u32,
        closer_can_open: bool,
        closer_len: usize,
        closer_mod3_zero: bool,
        bottom: usize,
    ) -> Option<u32> {
        let opener_key =
            self.ext_opener_key(closer_ch, closer_ext_idx, closer_has_quote, closer_id)?;
        let head_node = ext_map
            .get(&opener_key)
            .and_then(|&raw| OptId(raw as u32).get())?;
        let cells = &self.session.delims.cells;
        let mut cur = Some(head_node);
        let mut new_head: Option<u32> = None;
        let mut last_live: Option<u32> = None;
        let mut matched: Option<u32> = None;
        while let Some(node_idx) = cur {
            let (o, next_node) = ext_opener_nodes[node_idx as usize];
            let next_node_opt = next_node.get();
            let cell = cells[o as usize];
            if !cell.is_active() {
                if let Some(prev_live) = last_live {
                    ext_opener_nodes[prev_live as usize].1 = next_node;
                }
                cur = next_node_opt;
                continue;
            }
            if new_head.is_none() {
                new_head = Some(node_idx);
            }
            if (cell.position as usize) < bottom {
                break;
            }
            if !(closer_can_open || cell.can_close())
                || closer_mod3_zero
                || (cell.length as usize + closer_len) % 3 != 0
            {
                matched = Some(o);
                break;
            }
            last_live = Some(node_idx);
            cur = next_node_opt;
        }
        if new_head != Some(head_node) {
            ext_map.insert(opener_key, OptId::from_option(new_head).0 as usize);
        }
        matched
    }

    #[inline]
    fn ext_bottom_pos(
        inline_entries: &[(u8, u16, u8, usize)],
        spill: &BTreeMap<DelimMapKey, usize>,
        ch: u8,
        ext_idx: u16,
        slot: u8,
        default: usize,
    ) -> usize {
        for &(c, idx, s, pos) in inline_entries {
            if c == ch && idx == ext_idx && s == slot {
                return pos;
            }
        }
        if !spill.is_empty() {
            let key = DelimMapKey::Int(DELIM_KEY_INT_BOTTOM, ext_bottom_key(ch, ext_idx, slot));
            if let Some(&pos) = spill.get(&key) {
                return pos;
            }
        }
        default
    }

    #[inline]
    fn set_ext_bottom(
        inline_entries: &mut [(u8, u16, u8, usize); 8],
        inline_len: &mut usize,
        spill: &mut BTreeMap<DelimMapKey, usize>,
        ch: u8,
        ext_idx: u16,
        slot: u8,
        pos: usize,
    ) {
        for entry in &mut inline_entries[..*inline_len] {
            if entry.0 == ch && entry.1 == ext_idx && entry.2 == slot {
                entry.3 = pos;
                return;
            }
        }
        if *inline_len < inline_entries.len() {
            inline_entries[*inline_len] = (ch, ext_idx, slot, pos);
            *inline_len += 1;
            return;
        }
        spill.insert(
            DelimMapKey::Int(DELIM_KEY_INT_BOTTOM, ext_bottom_key(ch, ext_idx, slot)),
            pos,
        );
    }

    /// Wraps the content between an extension's opener and closer runs
    /// in an extension node of `ext_idx`, the way the reference
    /// implementations pair extension delimiters: the opener's whole
    /// text node becomes the node, the closer's whole text node
    /// disappears, and every delimiter between the two is freed. A
    /// mismatched pair — different run lengths — wraps nothing but
    /// still clears the whole range, so a failed match cannot rescan.
    /// Returns the delimiter to continue from.
    fn insert_extension(&mut self, opener: u32, closer: u32, ext_idx: u16) -> Option<u32> {
        let opener_cell = self.session.delims.cells[opener as usize];
        let opener_node = opener_cell.node;
        let closer_node = self.session.delims.cells[closer as usize].node;
        let opener_len = self.text_len(opener_node);
        let closer_len = self.text_len(closer_node);
        // The container covers the whole matched range, delimiters
        // included, captured before the closer's node is freed.
        let ext_start = self.pool[opener_node as usize].start;
        let ext_end = self.pool[closer_node as usize].end;
        let next_after_closer = self.session.delims.cells[closer as usize].next.get();
        if opener_len == closer_len {
            // Remove the delimiters between opener and closer.
            let mut between = self.session.delims.cells[closer as usize].prev.get();
            while let Some(id) = between {
                if id == opener {
                    break;
                }
                between = self.session.delims.cells[id as usize].prev.get();
                self.session.delims.remove(id);
            }
            // The opener's text node becomes the extension container.
            self.nested = true;
            #[cfg(feature = "native-gfm")]
            let cell_kind = if ext_idx == DELIM_EXT_NATIVE_STRIKE {
                Kind::Strike
            } else {
                let kind = if ext_idx == DELIM_EXT_OVERFLOW {
                    self.session
                        .delim_ext_overflow_name(closer)
                        .expect("overflow ext delimiter recorded in delim_ext_overflow")
                        .clone()
                } else {
                    self.session.delim_exts[usize::from(ext_idx)].clone()
                };
                if self
                    .gfm_mask
                    .contains(crate::prepared::GfmMask::STRIKETHROUGH)
                    && kind == "strikethrough"
                {
                    Kind::Strike
                } else {
                    Kind::Ext(self.keep_ext(crate::extension::ExtNode {
                        kind,
                        attrs: Vec::new(),
                    }))
                }
            };
            #[cfg(not(feature = "native-gfm"))]
            let cell_kind = {
                let kind = if ext_idx == DELIM_EXT_OVERFLOW {
                    self.session
                        .delim_ext_overflow_name(closer)
                        .expect("overflow ext delimiter recorded in delim_ext_overflow")
                        .clone()
                } else {
                    self.session.delim_exts[usize::from(ext_idx)].clone()
                };
                Kind::Ext(self.keep_ext(crate::extension::ExtNode {
                    kind,
                    attrs: Vec::new(),
                }))
            };
            self.pool[opener_node as usize].kind = cell_kind;
            {
                let cell = &mut self.pool[opener_node as usize];
                cell.start = ext_start;
                cell.end = ext_end;
            }
            let first = self.pool[opener_node as usize].next;
            let last = self.pool[closer_node as usize].prev;
            if first.is_some() && !first.eq_id(closer_node) {
                self.pool[opener_node as usize].first_child = first;
                self.pool[opener_node as usize].last_child = last;
                let mut id = first.get();
                while let Some(current) = id {
                    if current == closer_node {
                        break;
                    }
                    let next = self.pool[current as usize].next;
                    self.pool[current as usize].prev = OptId::NONE;
                    self.pool[current as usize].parent = OptId::some(opener_node);
                    self.pool[current as usize].next = if next.eq_id(closer_node) {
                        OptId::NONE
                    } else {
                        next
                    };
                    id = next.get();
                }
            }
            // Splice through the closer's node and let `kill` unlink it:
            // its neighbors' pointers then come out right, exactly as in
            // `insert_emphasis`.
            self.pool[opener_node as usize].next = OptId::some(closer_node);
            self.pool[closer_node as usize].prev = OptId::some(opener_node);
            self.kill(closer_node);
            self.session.delims.remove(opener);
            self.session.delims.remove(closer);
        } else {
            // A failed match still clears the whole range, as in the
            // reference implementations.
            let mut delim = Some(closer);
            while let Some(id) = delim {
                if id == opener {
                    break;
                }
                delim = self.session.delims.cells[id as usize].prev.get();
                self.session.delims.remove(id);
            }
            self.session.delims.remove(opener);
        }
        next_after_closer
    }

    /// Splices one emphasis or strong node between an opener and a closer.
    /// Returns the delimiter to continue from.
    fn insert_emphasis(&mut self, opener: u32, closer: u32) -> Option<u32> {
        let opener_node = self.session.delims.cells[opener as usize].node;
        let closer_node = self.session.delims.cells[closer as usize].node;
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
        let mut between = self.session.delims.cells[closer as usize].prev.get();
        while let Some(id) = between {
            if id == opener {
                break;
            }
            between = self.session.delims.cells[id as usize].prev.get();
            self.session.delims.remove(id);
        }
        let emph = self.alloc(if use_delims == 1 {
            Kind::Emph
        } else {
            Kind::Strong
        })?;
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
        if first.is_some() && !first.eq_id(closer_node) {
            self.pool[emph as usize].first_child = first;
            self.pool[emph as usize].last_child = last;
            let mut id = first.get();
            while let Some(current) = id {
                if current == closer_node {
                    break;
                }
                let next = self.pool[current as usize].next;
                self.pool[current as usize].prev = OptId::NONE;
                self.pool[current as usize].parent = OptId::some(emph);
                self.pool[current as usize].next = if next.eq_id(closer_node) {
                    OptId::NONE
                } else {
                    next
                };
                id = next.get();
            }
            self.pool[opener_node as usize].next = OptId::some(emph);
            self.pool[emph as usize].prev = OptId::some(opener_node);
            self.pool[emph as usize].next = OptId::some(closer_node);
            self.pool[closer_node as usize].prev = OptId::some(emph);
        } else {
            self.pool[opener_node as usize].next = OptId::some(emph);
            self.pool[emph as usize].prev = OptId::some(opener_node);
            self.pool[emph as usize].next = OptId::some(closer_node);
            self.pool[closer_node as usize].prev = OptId::some(emph);
        }
        if new_opener_len == 0 {
            self.kill(opener_node);
            self.session.delims.remove(opener);
        }
        if new_closer_len == 0 {
            let next = self.session.delims.cells[closer as usize].next.get();
            self.kill(closer_node);
            self.session.delims.remove(closer);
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
        self.pool[id as usize].prev = OptId::from_option(self.tail);
        self.pool[id as usize].next = OptId::NONE;
        if let Some(prev) = self.tail {
            self.pool[prev as usize].next = OptId::some(id);
        } else {
            self.head = Some(id);
        }
        self.tail = Some(id);
    }

    /// Handles `<...>`: autolinks, raw HTML, or a literal `<`.
    #[cfg_attr(not(target_family = "wasm"), inline(never))]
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
            let _ = self.push_spanned(Kind::Html(raw), lt, self.pos);
        } else {
            let _ = self.push_spanned(Kind::Text(Txt::Slice("<")), lt, self.pos);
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
        let Some(link) = self.alloc(kind) else {
            return;
        };
        let text = self.keep(text);
        let Some(text_id) = self.alloc(Kind::Text(text)) else {
            return;
        };
        {
            let lc = &mut self.pool[link as usize];
            lc.start = lt as u32;
            lc.end = end as u32;
            let tc = &mut self.pool[text_id as usize];
            tc.start = (lt + 1) as u32;
            tc.end = (end - 1) as u32;
        }
        self.pool[text_id as usize].parent = OptId::some(link);
        self.pool[link as usize].first_child = OptId::some(text_id);
        self.pool[link as usize].last_child = OptId::some(text_id);
        self.append(link);
    }

    /// Scans raw inline HTML starting at the byte after a `<`.
    /// Returns the total length including that `<`.
    fn scan_inline_html(&mut self) -> Option<usize> {
        let &c = self.bytes.get(self.pos)?;
        let at = |i: usize| self.bytes.get(i).copied();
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
                    if let Some(body) = find_closer(self.bytes, self.pos + 3, b"-->") {
                        return Some(body + 7); // `<!--` + body + `-->`
                    }
                    // No `-->` from here on, so none for a later opener:
                    // not scanned for again.
                    self.skip_comment = true;
                }
                return None;
            }
            if at(self.pos + 1) == Some(b'[') {
                const PREFIX: &[u8] = b"CDATA[";
                let body_start = self.pos + 2 + PREFIX.len();
                if !self.skip_cdata && self.bytes[self.pos + 2..].starts_with(PREFIX) {
                    if let Some(body) = find_closer(self.bytes, body_start, b"]]>") {
                        return Some(body + 12); // `<![CDATA[` + body + `]]>`
                    }
                    self.skip_cdata = true;
                }
                return None;
            }
            if !self.skip_declaration && at(self.pos + 1).is_some_and(|b| b.is_ascii_alphabetic()) {
                if let Some(body) = find_closer(self.bytes, self.pos + 1, b">") {
                    return Some(body + 3); // `<!` + body + `>`
                }
                self.skip_declaration = true;
            }
            return None;
        }
        if c == b'?' {
            if !self.skip_pi {
                if let Some(body) = find_closer(self.bytes, self.pos + 1, b"?>") {
                    return Some(body + 4); // `<?` + body + `?>`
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
    if !crate::scan::holds_any(content.as_bytes(), b"\r\n", 0xFF) {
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

/// Scans a link destination, of an inline link or of a definition.
/// Returns the total bytes consumed (including pointy brackets when
/// present), the content's start and its length. A bare destination may
/// come back empty, where another part or the end of the link stands in
/// its place.
pub(crate) fn scan_link_url(bytes: &[u8], start: usize) -> Option<(usize, usize, usize)> {
    let len = bytes.len();
    let mut i = start;
    if bytes.get(i) == Some(&b'<') {
        i += 1;
        while i < len {
            match bytes[i] {
                b'>' => return Some((i + 1 - start, start + 1, i - start - 1)),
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
        None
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
        if nb_parens != 0 {
            return None;
        }
        Some((i - start, start, i - start))
    }
}

/// Scans a link title in single quotes, double quotes or parentheses.
/// Returns the number of bytes consumed, including the quotes.
pub(crate) fn scan_link_title(bytes: &[u8], start: usize) -> Option<usize> {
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
pub(crate) fn scan_link_label(input: &str, start: usize) -> Option<(&str, usize)> {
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

/// Cleans a link title as scanned, with its quotes: takes them off, then
/// resolves escapes and character references.
pub(crate) fn clean_title(title: &str) -> Cow<'_, str> {
    unescape(&title[1..title.len() - 1])
}

/// Cleans an autolink destination: decodes entities, and prepends
/// `mailto:` for email autolinks.
fn clean_autolink(url: &str, is_email: bool) -> Cow<'_, str> {
    let decoded = entities::unescape_html_f(url);
    if is_email {
        Cow::Owned(format!("mailto:{decoded}"))
    } else {
        decoded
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

/// Scans one domain label of an email autolink: at most 63 letters,
/// digits and hyphens, with a letter or digit at each end. Returns the
/// label's end.
fn scan_email_domain_label(bytes: &[u8], start: usize) -> Option<usize> {
    let label = &bytes[start..];
    let is_label_byte = |b: &u8| b.is_ascii_alphanumeric() || *b == b'-';
    let len = label.iter().take_while(|b| is_label_byte(b)).count();
    // No byte after the run can belong to a domain, so a run that is too
    // long or has a hyphen at an end is no label, whole or in part.
    if (1..=63).contains(&len) && label[0] != b'-' && label[len - 1] != b'-' {
        Some(start + len)
    } else {
        None
    }
}

/// The length of the text from `start` up to the first `closer`, `None`
/// when there is none. A comment, a processing instruction, a
/// declaration and a CDATA section each run to the first place their
/// closer stands, whatever comes before it: `--->` and `]]]>` close
/// like `-->` and `]]>` (decision 0096).
fn find_closer(bytes: &[u8], start: usize, closer: &[u8]) -> Option<usize> {
    bytes[start..]
        .windows(closer.len())
        .position(|window| window == closer)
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

#[cfg(not(target_arch = "wasm32"))]
impl InlineSession {
    /// Total heap backing capacity retained by this inline parser scratch, in
    /// bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        #[cfg(feature = "_incremental-seam")]
        let ext_slot_size = core::mem::size_of::<Option<crate::extension::ExtNode>>();
        #[cfg(not(feature = "_incremental-seam"))]
        let ext_slot_size = core::mem::size_of::<Option<Box<crate::extension::ExtNode>>>();

        let total = self
            .pool
            .capacity()
            .saturating_mul(core::mem::size_of::<Cell<'static>>())
            .saturating_add(
                self.delims
                    .cells
                    .capacity()
                    .saturating_mul(core::mem::size_of::<DelimCell>()),
            )
            .saturating_add(
                self.delim_exts
                    .capacity()
                    .saturating_mul(core::mem::size_of::<crate::extension::Name>()),
            )
            .saturating_add(
                self.delim_ext_overflow
                    .capacity()
                    .saturating_mul(core::mem::size_of::<(u32, crate::extension::Name)>()),
            )
            .saturating_add(
                self.delim_quotes
                    .capacity()
                    .saturating_mul(core::mem::size_of::<(&'static str, &'static str)>()),
            )
            .saturating_add(
                self.delim_quote_overflow
                    .capacity()
                    .saturating_mul(core::mem::size_of::<(u32, (&'static str, &'static str))>()),
            )
            .saturating_add(
                self.delim_index
                    .len()
                    .saturating_mul(core::mem::size_of::<(DelimMapKey, usize)>()),
            )
            .saturating_add(
                self.brackets
                    .capacity()
                    .saturating_mul(core::mem::size_of::<Bracket>()),
            )
            .saturating_add(
                self.backticks_memo
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u64>()),
            )
            .saturating_add(self.label_scratch.capacity())
            .saturating_add(
                self.literal_failed
                    .capacity()
                    .saturating_mul(core::mem::size_of::<(u32, usize)>()),
            )
            .saturating_add(
                self.attach
                    .capacity()
                    .saturating_mul(core::mem::size_of::<AttachFrame>()),
            )
            .saturating_add(
                self.made
                    .capacity()
                    .saturating_mul(core::mem::size_of::<crate::arena::NodeId>()),
            )
            .saturating_add(
                self.walk
                    .capacity()
                    .saturating_mul(core::mem::size_of::<Walk>()),
            )
            .saturating_add(self.run.capacity())
            .saturating_add(
                self.links
                    .capacity()
                    .saturating_mul(core::mem::size_of::<crate::node::LinkData<'static>>()),
            )
            .saturating_add(self.owned.capacity())
            .saturating_add(self.exts.capacity().saturating_mul(ext_slot_size));
        #[cfg(feature = "native-gfm")]
        let total = total.saturating_add(self.email_buf.capacity());
        total
    }
}

#[cfg(test)]
mod find_stop_tests {
    use super::SPECIAL_CHARS;
    use crate::scan::find_marked;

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
                                    find_marked(&bytes, from, &stops),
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
                #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
                let defs_src = super::LinkDefsSource::Map(&defs);
                #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
                let defs_src = &defs;
                let mut parser = Parser::begin(
                    &mut session,
                    "``` x `y`",
                    defs_src,
                    None,
                    &dispatch,
                    crate::span::Span::default(),
                );
                parser.run();
                let code = parser
                    .pool
                    .iter()
                    .any(|cell| matches!(cell.kind, Kind::Code(text) if text.get("") == "y"));
                parser.give_back();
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
            kind,
            prev: super::OptId::NONE,
            next: super::OptId::NONE,
            first_child: super::OptId::NONE,
            last_child: super::OptId::NONE,
            parent: super::OptId::NONE,
            start,
            end,
            alive: true,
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
        pool[0].first_child = super::OptId::some(1);
        pool[0].last_child = super::OptId::some(1);
        pool[1].parent = super::OptId::some(0);
        pool[1].first_child = super::OptId::some(2);
        pool[1].last_child = super::OptId::some(2);
        pool[2].parent = super::OptId::some(1);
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
        pool[0].first_child = super::OptId::some(1);
        pool[0].last_child = super::OptId::some(3);
        pool[1].parent = super::OptId::some(0);
        pool[1].next = super::OptId::some(3);
        pool[1].first_child = super::OptId::some(2);
        pool[1].last_child = super::OptId::some(2);
        pool[2].parent = super::OptId::some(1);
        pool[3].parent = super::OptId::some(0);
        pool[3].prev = super::OptId::some(1);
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

#[cfg(test)]
mod overflow_fallback_tests {
    use super::{
        Dispatch, InlineSession, InlineSink, PLAIN_DISPATCH, Parser, Pool, attach_pool, walk_pool,
    };
    use crate::arena::Arena;
    use crate::extension::{Extension, InlineTriggerCtx};
    use crate::node::Node;
    use crate::parser::SpanMap;
    use crate::span::Span;
    use std::collections::HashMap;
    use std::sync::Arc;

    struct MultiDelimExt;

    impl Extension for MultiDelimExt {
        fn name(&self) -> &str {
            "multi_delim"
        }

        fn inline_triggers(&self) -> &[u8] {
            b"~=^+%"
        }

        fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
            let byte = ctx.byte();
            let before = ctx.preceding();
            let run = ctx.scan_run();
            if run.length == 0 {
                return;
            }
            let after = ctx.rest_of_line().first().copied();
            let kind = match byte {
                b'~' => "ext_tilde",
                b'=' => "ext_equal",
                b'^' => "ext_caret",
                b'+' => "ext_plus",
                b'%' => {
                    if run.length == 2 {
                        "ext_pct_two"
                    } else if before == Some(b'a') || after == Some(b'a') {
                        "ext_pct_a"
                    } else {
                        "ext_pct_b"
                    }
                }
                _ => return,
            };
            ctx.push_delim(&run, kind);
        }
    }

    struct MultiQuoteExt;

    impl Extension for MultiQuoteExt {
        fn name(&self) -> &str {
            "multi_quote"
        }

        fn inline_triggers(&self) -> &[u8] {
            b"\"'@$"
        }

        fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
            let byte = ctx.byte();
            let run = ctx.scan_one();
            match byte {
                b'"' => ctx.push_quote(&run, "\u{201C}", "\u{201D}", "\""),
                b'\'' => ctx.push_quote(&run, "\u{2018}", "\u{2019}", "'"),
                b'@' => ctx.push_quote(&run, "<<", ">>", "@"),
                b'$' => ctx.push_quote(&run, "((", "))", "$"),
                _ => {}
            }
        }
    }

    #[derive(Default)]
    struct TestSink(String);

    impl InlineSink for TestSink {
        fn text(&mut self, text: &str) {
            self.0.push_str(text);
        }
        fn code(&mut self, text: &str) {
            self.0.push('`');
            self.0.push_str(text);
            self.0.push('`');
        }
        fn html(&mut self, raw: &str) {
            self.0.push_str(raw);
        }
        fn soft_break(&mut self) {
            self.0.push('\n');
        }
        fn hard_break(&mut self) {
            self.0.push_str("<br>");
        }
        fn emph_open(&mut self) {
            self.0.push_str("<em>");
        }
        fn emph_close(&mut self) {
            self.0.push_str("</em>");
        }
        fn strong_open(&mut self) {
            self.0.push_str("<strong>");
        }
        fn strong_close(&mut self) {
            self.0.push_str("</strong>");
        }
        #[cfg(feature = "native-gfm")]
        fn strike_open(&mut self) {
            self.0.push_str("<del>");
        }
        #[cfg(feature = "native-gfm")]
        fn strike_close(&mut self) {
            self.0.push_str("</del>");
        }
        #[cfg(feature = "native-gfm")]
        fn email_link(&mut self, addr: &str, _auto_mailto: bool) {
            self.0.push_str(addr);
        }
        #[cfg(feature = "native-gfm")]
        fn www_link(&mut self, addr: &str) {
            self.0.push_str(addr);
        }
        fn link_open(&mut self, link: &crate::node::LinkData<'_>) {
            self.0.push_str("<a href=\"");
            self.0.push_str(&link.url);
            self.0.push_str("\">");
        }
        fn link_close(&mut self) {
            self.0.push_str("</a>");
        }
        fn image_open(&mut self, _link: &crate::node::LinkData<'_>) {
            self.0.push_str("<img alt=\"");
        }
        fn alt_code(&mut self, text: &str) {
            self.0.push_str(text);
        }
        fn alt_space(&mut self) {
            self.0.push(' ');
        }
        fn image_close(&mut self, _link: &crate::node::LinkData<'_>) {
            self.0.push_str("\">");
        }
        fn ext_open(&mut self, node: &crate::extension::ExtNode) {
            self.0.push('<');
            self.0.push_str(&node.kind);
            self.0.push('>');
        }
        fn ext_close(&mut self, node: &crate::extension::ExtNode) {
            self.0.push_str("</");
            self.0.push_str(&node.kind);
            self.0.push('>');
        }
        fn linked_text(&mut self, text: &str) {
            self.0.push_str(text);
        }
    }

    fn dump_nodes(arena: &Arena<'_>, root: crate::arena::NodeId, out: &mut String) {
        use std::fmt::Write;
        enum Frame {
            Node(crate::arena::NodeId),
            Close(char),
        }
        let mut stack: Vec<Frame> = arena
            .children(root)
            .iter()
            .rev()
            .map(|&c| Frame::Node(c))
            .collect();
        while let Some(frame) = stack.pop() {
            match frame {
                Frame::Close(ch) => out.push(ch),
                Frame::Node(child) => match arena.kind(child) {
                    Node::Text(t) => {
                        let _ = write!(out, "T({t:?})");
                    }
                    Node::Emphasis => {
                        out.push_str("E[");
                        stack.push(Frame::Close(']'));
                        for &c in arena.children(child).iter().rev() {
                            stack.push(Frame::Node(c));
                        }
                    }
                    Node::Strong => {
                        out.push_str("S[");
                        stack.push(Frame::Close(']'));
                        for &c in arena.children(child).iter().rev() {
                            stack.push(Frame::Node(c));
                        }
                    }
                    Node::Extension(ext) => {
                        let _ = write!(out, "X({})[", ext.kind);
                        stack.push(Frame::Close(']'));
                        for &c in arena.children(child).iter().rev() {
                            stack.push(Frame::Node(c));
                        }
                    }
                    Node::Link(_) => {
                        out.push_str("L[");
                        stack.push(Frame::Close(']'));
                        for &c in arena.children(child).iter().rev() {
                            stack.push(Frame::Node(c));
                        }
                    }
                    other => {
                        let _ = write!(out, "O({other:?})");
                    }
                },
            }
        }
    }

    fn parse_with_session(
        session: &mut InlineSession,
        input: &str,
        exts: Option<&[Arc<dyn Extension>]>,
        dispatch: &Dispatch,
    ) -> (String, String, bool) {
        let defs = HashMap::new();
        #[cfg(any(feature = "stage1", feature = "_incremental-seam"))]
        let defs_src = super::LinkDefsSource::Map(&defs);
        #[cfg(not(any(feature = "stage1", feature = "_incremental-seam")))]
        let defs_src = &defs;
        let mut parser = Parser::begin(session, input, defs_src, exts, dispatch, Span::default());
        parser.run();
        let cap_hit = parser.cell_cap_hit;

        let mut sink = TestSink::default();
        let pool_view = Pool {
            cells: &parser.pool,
            links: &parser.links,
            owned: &parser.session.owned,
            exts: &parser.session.exts,
        };
        walk_pool(
            &pool_view,
            parser.head,
            &mut parser.session.walk,
            None,
            &mut sink,
        );

        let mut arena = Arena::new();
        let para = arena.alloc(Node::Paragraph, Span::new(0, input.len()));
        attach_pool(
            &parser.pool,
            &mut parser.links,
            &parser.session.owned,
            &mut parser.session.exts,
            parser.head,
            parser.nested,
            input,
            input,
            &mut arena,
            para,
            None,
            SpanMap::Linear(0),
            &mut parser.session.attach,
            &mut parser.session.made,
        );
        let mut ast = String::new();
        dump_nodes(&arena, para, &mut ast);
        parser.give_back();
        (ast, sink.0, cap_hit)
    }

    /// Exceeding the inline `u16` extension delimiter interner cap
    /// preserves exact pairing, non-cross-matching, and independent
    /// `ext_openers_bottom` tracking across overflowing kinds even when
    /// two overflowing kinds share the same trigger byte and run length.
    #[test]
    fn delim_ext_overflow_preserves_pairing_and_non_aliasing() {
        let exts: Vec<Arc<dyn Extension>> = vec![Arc::new(MultiDelimExt)];
        let dispatch = Dispatch::new(Some(&exts));
        // `ext_tilde` and `ext_equal` fill cap=2; `ext_caret`, `ext_plus`,
        // `ext_pct_a`, `ext_pct_b`, `ext_pct_two` all overflow.
        // In `%b a% b%`, `a%` is an unmatched `ext_pct_a` closer sharing
        // byte `%` and run length 1 with `ext_pct_b`; it must NOT poison
        // `ext_pct_b`'s openers bottom or cross-match `%b`.
        let input = "~a~ =b= ^c^ +d+ %b a% b% %%x %a% z%% ^e^ +f+";

        let mut uncapped = InlineSession::default();
        let (ref_ast, ref_walk, _) =
            parse_with_session(&mut uncapped, input, Some(&exts), &dispatch);

        let mut capped = InlineSession {
            delim_ext_cap: Some(2),
            ..Default::default()
        };
        let (got_ast, got_walk, cap_hit) =
            parse_with_session(&mut capped, input, Some(&exts), &dispatch);

        assert!(!cap_hit);
        assert!(!capped.delim_ext_overflow.is_empty());
        assert_eq!(got_ast, ref_ast);
        assert_eq!(got_walk, ref_walk);
        assert!(got_ast.contains("X(ext_caret)[T(\"c\")]"));
        assert!(got_ast.contains("X(ext_plus)[T(\"d\")]"));
        assert!(got_ast.contains("X(ext_pct_b)[T(\"b a% b\")]"));
        assert!(got_ast.contains("X(ext_pct_two)[T(\"x \")X(ext_pct_a)[T(\"a\")]T(\" z\")]"));
    }

    /// Exceeding the inline `u16` quote pair interner cap preserves
    /// matched open/close pairs and unmatched closing quote replacements.
    #[test]
    fn delim_quote_overflow_preserves_matched_and_unmatched_quotes() {
        let exts: Vec<Arc<dyn Extension>> = vec![Arc::new(MultiQuoteExt)];
        let dispatch = Dispatch::new(Some(&exts));
        // `"` and `'` fill cap=2; `@` and `$` overflow. Includes matched
        // pairs, an unmatched closing `$`, and an unmatched opening `@`.
        let input = "\"a\" 'b' @c@ $d$ word$ @open";

        let mut uncapped = InlineSession::default();
        let (ref_ast, ref_walk, _) =
            parse_with_session(&mut uncapped, input, Some(&exts), &dispatch);

        let mut capped = InlineSession {
            delim_quote_cap: Some(2),
            ..Default::default()
        };
        let (got_ast, got_walk, cap_hit) =
            parse_with_session(&mut capped, input, Some(&exts), &dispatch);

        assert!(!cap_hit);
        assert!(!capped.delim_quote_overflow.is_empty());
        assert_eq!(got_ast, ref_ast);
        assert_eq!(got_walk, ref_walk);
        assert!(got_walk.contains("<<c>>"));
        assert!(got_walk.contains("((d))"));
        assert!(got_walk.contains("word))"));
        assert!(got_walk.contains("@open"));
    }

    /// Hitting `cell_cap` in `Parser::push` or `Parser::alloc`
    /// (including `insert_emphasis`, `handle_backslash`,
    /// `append_autolink`, and `handle_close_bracket`) never panics and
    /// yields a clean literal fallback.
    #[test]
    fn cell_cap_exhaustion_in_push_and_alloc_falls_back_without_panic() {
        let mut session = InlineSession::default();
        let dispatch = PLAIN_DISPATCH;

        // Targeted `alloc` exhaustion cases:
        // 1. `*a*` pushes 3 cells (`*`, `a`, `*`), then `insert_emphasis` calls `alloc(Emph)`.
        // 2. `\*` calls `alloc(Escaped)` then `alloc(Text)`.
        // 3. `<https://example.com>` calls `alloc(Link)` then `alloc(Text)`.
        // 4. `[a](https://example.com)` pushes `[` and `a`, then `handle_close_bracket` calls `alloc(Link)`.
        for (input, cap) in [
            ("*a*", 3usize),
            ("\\*", 0),
            ("\\*", 1),
            ("<https://example.com>", 0),
            ("<https://example.com>", 1),
            ("[a](https://example.com)", 2),
        ] {
            session.cell_cap = Some(cap);
            let (ast, walk, cap_hit) = parse_with_session(&mut session, input, None, &dispatch);
            assert!(cap_hit, "expected cell_cap_hit for {input:?} at cap={cap}");
            if cap == 0 {
                assert_eq!(ast, "");
                assert_eq!(walk, "");
            } else {
                assert_eq!(ast, format!("T({input:?})"));
                assert_eq!(walk, input);
            }
        }

        // Sweep caps 0..=28 across a mixed inline input with extensions
        // to exercise both `push` and `alloc` boundaries and extension hooks.
        let exts: Vec<Arc<dyn Extension>> = vec![Arc::new(MultiDelimExt), Arc::new(MultiQuoteExt)];
        let ext_dispatch = Dispatch::new(Some(&exts));
        let rich = "a *b* **c** \\* <https://example.com> [d](https://example.com) ![e](https://example.com/i.png) `f` &amp; ~g~ @h@";
        for cap in 0..=28 {
            session.cell_cap = Some(cap);
            let (ast, walk, cap_hit) =
                parse_with_session(&mut session, rich, Some(&exts), &ext_dispatch);
            assert!(cap_hit, "expected cap_hit at cap={cap}");
            if cap == 0 {
                assert_eq!(ast, "");
                assert_eq!(walk, "");
            } else {
                assert_eq!(ast, format!("T({rich:?})"));
                assert_eq!(walk, rich);
            }
        }
    }

    /// Many distinct extension kinds and quote pairs (both indexed in
    /// `delim_index` and overflowing into `delim_ext_overflow` /
    /// `ext_bottom_map`) preserve exact semantics, avoid quadratic scaling,
    /// and leave a reused session clean for subsequent parses.
    #[test]
    fn distinct_delimiter_kinds_and_overflow_bottoms_scale_without_quadratic_blowup() {
        use std::time::{Duration, Instant};

        struct UniqueKindExt;
        impl Extension for UniqueKindExt {
            fn name(&self) -> &str {
                "unique_kind"
            }

            fn inline_triggers(&self) -> &[u8] {
                b"~="
            }

            fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
                let byte = ctx.byte();
                let pos = ctx.position();
                let run = ctx.scan_run();
                if run.length == 0 {
                    return;
                }
                if byte == b'=' {
                    ctx.push_delim(&run, "shared_eq");
                } else {
                    ctx.push_delim(&run, format!("dyn_{pos}"));
                }
            }
        }

        const QUOTE_PAIRS: [(&str, &str); 20] = [
            ("<0", "0>"),
            ("<1", "1>"),
            ("<2", "2>"),
            ("<3", "3>"),
            ("<4", "4>"),
            ("<5", "5>"),
            ("<6", "6>"),
            ("<7", "7>"),
            ("<8", "8>"),
            ("<9", "9>"),
            ("[0", "0]"),
            ("[1", "1]"),
            ("[2", "2]"),
            ("[3", "3]"),
            ("[4", "4]"),
            ("[5", "5]"),
            ("[6", "6]"),
            ("[7", "7]"),
            ("[8", "8]"),
            ("[9", "9]"),
        ];

        struct ManyQuoteExt;
        impl Extension for ManyQuoteExt {
            fn name(&self) -> &str {
                "many_quote"
            }

            fn inline_triggers(&self) -> &[u8] {
                b"@"
            }

            fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
                let idx = (ctx.position() / 4) % QUOTE_PAIRS.len();
                let (open, close) = QUOTE_PAIRS[idx];
                let run = ctx.scan_one();
                ctx.push_quote(&run, open, close, "@");
            }
        }

        let exts: Vec<Arc<dyn Extension>> = vec![Arc::new(UniqueKindExt)];
        let dispatch = Dispatch::new(Some(&exts));

        // 1. Opening-only distinct extension kinds: 1,000 vs 10,000.
        let open_1k = "~a ".repeat(1_000);
        let open_10k = "~a ".repeat(10_000);
        let mut session = InlineSession::default();
        let t_1k = {
            let start = Instant::now();
            let (_, _, cap_hit) =
                parse_with_session(&mut session, &open_1k, Some(&exts), &dispatch);
            assert!(!cap_hit);
            start.elapsed().max(Duration::from_micros(200))
        };
        let t_10k = {
            let start = Instant::now();
            let (_, _, cap_hit) =
                parse_with_session(&mut session, &open_10k, Some(&exts), &dispatch);
            assert!(!cap_hit);
            start.elapsed()
        };
        assert!(session.delim_ext_indexed);
        assert_eq!(session.delim_exts.len(), 10_000);
        let open_ratio = t_10k.as_secs_f64() / t_1k.as_secs_f64();
        assert!(
            open_ratio < 40.0,
            "distinct opening-only kinds scaled super-linearly: 1k={t_1k:?}, 10k={t_10k:?} (ratio={open_ratio:.1}x)"
        );

        // 2. Overflowing distinct closing-only kinds (exercises `ext_bottom_map`
        //    both `BottomInterned` and `BottomOverflow`) + matched `=x=` pair.
        let close_500 = format!("{} =ok=", "a~ ".repeat(500));
        let close_5k = format!("{} =ok=", "a~ ".repeat(5_000));
        let mut ref_session = InlineSession::default();
        let (ref_ast, _, _) =
            parse_with_session(&mut ref_session, &close_500, Some(&exts), &dispatch);

        let mut ovf_session = InlineSession {
            delim_ext_cap: Some(16),
            ..Default::default()
        };
        let t_500 = {
            let start = Instant::now();
            let (got_ast, _, cap_hit) =
                parse_with_session(&mut ovf_session, &close_500, Some(&exts), &dispatch);
            assert!(!cap_hit);
            assert_eq!(got_ast, ref_ast);
            assert!(got_ast.contains("X(shared_eq)[T(\"ok\")]"));
            start.elapsed().max(Duration::from_micros(200))
        };
        let t_5k = {
            let start = Instant::now();
            let (got_ast, _, cap_hit) =
                parse_with_session(&mut ovf_session, &close_5k, Some(&exts), &dispatch);
            assert!(!cap_hit);
            assert!(got_ast.contains("X(shared_eq)[T(\"ok\")]"));
            start.elapsed()
        };
        assert!(ovf_session.delim_ext_indexed);
        assert_eq!(ovf_session.delim_exts.len(), 16);
        assert!(ovf_session.delim_ext_overflow.len() > 4_900);
        let ovf_ratio = t_5k.as_secs_f64() / t_500.as_secs_f64();
        assert!(
            ovf_ratio < 40.0,
            "overflowing distinct kinds/bottoms scaled super-linearly: 500={t_500:?}, 5k={t_5k:?} (ratio={ovf_ratio:.1}x)"
        );

        // 3. Indexed + overflowing distinct quote pairs (> 8 threshold).
        let q_exts: Vec<Arc<dyn Extension>> = vec![Arc::new(ManyQuoteExt)];
        let q_dispatch = Dispatch::new(Some(&q_exts));
        let mut q_input = String::new();
        for _ in 0..24 {
            q_input.push_str("@a@ ");
        }
        let mut q_uncapped = InlineSession::default();
        let (q_ref_ast, q_ref_walk, _) =
            parse_with_session(&mut q_uncapped, &q_input, Some(&q_exts), &q_dispatch);
        assert!(q_uncapped.delim_quote_indexed);

        let mut q_capped = InlineSession {
            delim_quote_cap: Some(12),
            ..Default::default()
        };
        let (q_got_ast, q_got_walk, cap_hit) =
            parse_with_session(&mut q_capped, &q_input, Some(&q_exts), &q_dispatch);
        assert!(!cap_hit);
        assert!(q_capped.delim_quote_indexed);
        assert_eq!(q_capped.delim_quotes.len(), 12);
        assert!(!q_capped.delim_quote_overflow.is_empty());
        assert_eq!(q_got_ast, q_ref_ast);
        assert_eq!(q_got_walk, q_ref_walk);

        // 4. Reusing `session` after 10,000 distinct kinds clears all tables cleanly.
        let (reuse_ast, _, cap_hit) =
            parse_with_session(&mut session, "*hi* =ok=", Some(&exts), &dispatch);
        assert!(!cap_hit);
        assert!(!session.delim_ext_indexed);
        assert!(session.delim_index.is_empty());
        assert!(session.delim_ext_overflow.is_empty());
        assert_eq!(session.delim_exts.len(), 1);
        assert_eq!(reuse_ast, "E[T(\"hi\")]T(\" \")X(shared_eq)[T(\"ok\")]");

        // 5. Mixed distinct-kind openers followed by unseen distinct-kind closers
        //    (`format!("{}{}", "~a ".repeat(n), "a~ ".repeat(n))`) under BOTH
        //    ordinary interning cap and reduced `delim_ext_cap = Some(16)`:
        //    indexed per-kind opener chains avoid O(n^2) backward scans.
        for cap_opt in [None, Some(16usize)] {
            let mixed_500 = format!("{}{}", "~a ".repeat(500), "a~ ".repeat(500));
            let mixed_5k = format!("{}{}", "~a ".repeat(5_000), "a~ ".repeat(5_000));
            let mixed_10k = format!("{}{}", "~a ".repeat(10_000), "a~ ".repeat(10_000));
            let mut s = InlineSession {
                delim_ext_cap: cap_opt,
                ..Default::default()
            };
            let t_500 = {
                let start = Instant::now();
                let (ast, _, cap_hit) =
                    parse_with_session(&mut s, &mixed_500, Some(&exts), &dispatch);
                assert!(!cap_hit);
                assert!(s.delim_ext_indexed);
                assert!(!ast.contains("X("));
                start.elapsed().max(Duration::from_micros(200))
            };
            let t_5k = {
                let start = Instant::now();
                let (ast, _, cap_hit) =
                    parse_with_session(&mut s, &mixed_5k, Some(&exts), &dispatch);
                assert!(!cap_hit);
                assert!(!ast.contains("X("));
                start.elapsed()
            };
            let ratio_5k = t_5k.as_secs_f64() / t_500.as_secs_f64();
            assert!(
                ratio_5k < 40.0,
                "mixed distinct openers+closers (cap={cap_opt:?}) scaled super-linearly: 500={t_500:?}, 5k={t_5k:?} (ratio={ratio_5k:.1}x)"
            );
            let t_10k = {
                let start = Instant::now();
                let (ast, _, cap_hit) =
                    parse_with_session(&mut s, &mixed_10k, Some(&exts), &dispatch);
                assert!(!cap_hit);
                assert!(!ast.contains("X("));
                start.elapsed()
            };
            let ratio_10k = t_10k.as_secs_f64() / t_500.as_secs_f64();
            assert!(
                ratio_10k < 80.0,
                "mixed distinct openers+closers 10k (cap={cap_opt:?}) scaled super-linearly: 500={t_500:?}, 10k={t_10k:?} (ratio={ratio_10k:.1}x)"
            );
        }

        // 6. Nested images with distinct extension openers (`format!("{}{}", "![~a ".repeat(n), "](u)".repeat(n))`)
        //    under BOTH ordinary interning cap and reduced `delim_ext_cap = Some(16)`:
        //    each image closure must scale O(active_pushed_openers) rather than
        //    initializing by historical `delims.cells.len()`.
        for cap_opt in [None, Some(16usize)] {
            let img_500 = format!("{}{}", "![~a ".repeat(500), "](u)".repeat(500));
            let img_5k = format!("{}{}", "![~a ".repeat(5_000), "](u)".repeat(5_000));
            let img_10k = format!("{}{}", "![~a ".repeat(10_000), "](u)".repeat(10_000));
            let mut s = InlineSession {
                delim_ext_cap: cap_opt,
                ..Default::default()
            };
            let t_500 = {
                let start = Instant::now();
                let (_, walk, cap_hit) =
                    parse_with_session(&mut s, &img_500, Some(&exts), &dispatch);
                assert!(!cap_hit);
                assert!(s.delim_ext_indexed);
                assert!(walk.starts_with("<img alt=\"~a "));
                assert!(walk.ends_with("\">"));
                start.elapsed().max(Duration::from_micros(200))
            };
            let t_5k = {
                let start = Instant::now();
                let (_, walk, cap_hit) =
                    parse_with_session(&mut s, &img_5k, Some(&exts), &dispatch);
                assert!(!cap_hit);
                assert!(walk.starts_with("<img alt=\"~a "));
                assert!(walk.ends_with("\">"));
                start.elapsed()
            };
            let ratio_5k = t_5k.as_secs_f64() / t_500.as_secs_f64();
            assert!(
                ratio_5k < 40.0,
                "nested images 5k (cap={cap_opt:?}) scaled super-linearly: 500={t_500:?}, 5k={t_5k:?} (ratio={ratio_5k:.1}x)"
            );
            let t_10k = {
                let start = Instant::now();
                let (_, walk, cap_hit) =
                    parse_with_session(&mut s, &img_10k, Some(&exts), &dispatch);
                assert!(!cap_hit);
                assert!(walk.starts_with("<img alt=\"~a "));
                assert!(walk.ends_with("\">"));
                start.elapsed()
            };
            let ratio_10k = t_10k.as_secs_f64() / t_500.as_secs_f64();
            assert!(
                ratio_10k < 80.0,
                "nested images 10k (cap={cap_opt:?}) scaled super-linearly: 500={t_500:?}, 10k={t_10k:?} (ratio={ratio_10k:.1}x)"
            );
        }
    }

    /// Indexed active extension opener chains preserve exact semantics across
    /// interleaved matching pairs, enclosed removed openers (which must NOT
    /// match later closers), `can_open && can_close` `mod 3` skips, and
    /// link-scoped `process_emphasis(stack_bottom)` calls.
    #[test]
    fn indexed_ext_opener_chains_preserve_dead_opener_and_mod3_semantics() {
        struct LetterKindExt;
        impl Extension for LetterKindExt {
            fn name(&self) -> &str {
                "letter_kind"
            }

            fn inline_triggers(&self) -> &[u8] {
                b"~"
            }

            fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
                let before = ctx.preceding();
                let run = ctx.scan_run();
                if run.length == 0 {
                    return;
                }
                let after = ctx.rest_of_line().first().copied();
                // Name each run by its adjacent ASCII lowercase tag letter so
                // distinct pairs can nest, interleave, and overflow past cap.
                let tag = match (before, after) {
                    (Some(b), _) if b.is_ascii_lowercase() => b,
                    (_, Some(a)) if a.is_ascii_lowercase() => a,
                    _ => b'z',
                };
                ctx.push_delim(&run, format!("tag_{}", char::from(tag)));
            }
        }

        let exts: Vec<Arc<dyn Extension>> = vec![Arc::new(LetterKindExt)];
        let dispatch = Dispatch::new(Some(&exts));
        // Triggers > 8 distinct kinds (`a`..`l`) so `delim_ext_indexed` is active:
        // - `~a ~b a~ b~`: outer `a` matches first, removing enclosed `~b`, so
        //   trailing `b~` must NOT match the removed `~b`!
        // - `*x ~c* c~`: ordinary `*` emphasis encloses and removes `~c`, so
        //   trailing `c~` must NOT match!
        // - `~d~` .. `~k~`: 8 more distinct kinds so both interned and overflow
        //   chains are exercised.
        // - `~l~~l~`: `can_open && can_close` middle `~~` skips opener `~` via
        //   `(1 + 2) % 3 == 0`, stays active as an opener, and is then skipped
        //   by closing `~` via `(2 + 1) % 3 == 0` so outer `~` wraps `l~~l`.
        // - `[~m m~](https://example.com) ~n [x](https://example.com) n~`:
        //   link-scoped `stack_bottom` isolates openers inside/outside links.
        let doc = "~a ~b a~ b~ *x ~c* c~ ~d~ ~e~ ~f~ ~g~ ~h~ ~i~ ~j~ ~k~ ~l~~l~ [~m m~](https://example.com) ~n [x](https://example.com) n~ ~p [p~](https://example.com)";

        // Compare indexed + overflowing (`cap = Some(10)`) AND indexed uncapped
        // (`cap = None`) against exact expected ASTs.
        let mut uncapped = InlineSession::default();
        let (ast_uncapped, walk_uncapped, cap_hit_u) =
            parse_with_session(&mut uncapped, doc, Some(&exts), &dispatch);
        assert!(!cap_hit_u);
        assert!(uncapped.delim_ext_indexed);

        let mut capped = InlineSession {
            delim_ext_cap: Some(10),
            ..Default::default()
        };
        let (ast_capped, walk_capped, cap_hit_c) =
            parse_with_session(&mut capped, doc, Some(&exts), &dispatch);
        assert!(!cap_hit_c);
        assert!(capped.delim_ext_indexed);
        assert!(!capped.delim_ext_overflow.is_empty());

        assert_eq!(ast_capped, ast_uncapped);
        assert_eq!(walk_capped, walk_uncapped);
        // Enclosed `~b` and `~c` were removed by outer matches, so `b~` and `c~` stay literal!
        assert!(ast_capped.contains("X(tag_a)[T(\"a ~b a\")]"));
        assert!(!ast_capped.contains("X(tag_b)"));
        assert!(!ast_capped.contains("X(tag_c)"));
        // `~d~`..`~k~` and link-scoped `~m m~` and outer `~n ... n~` all pair!
        assert!(ast_capped.contains("X(tag_k)[T(\"k\")]"));
        assert!(ast_capped.contains("L[X(tag_m)[T(\"m m\")]]"));
        assert!(walk_capped.contains("<a href=\"https://example.com\"><tag_m>m m</tag_m></a>"));
        assert!(ast_capped.contains("X(tag_n)["));
        // `~p` before the link must NOT pair with `p~` inside the link (`stack_bottom` boundary).
        assert!(!ast_capped.contains("X(tag_p)"));
        // Mod-3 skip test: middle `~~` is skipped both ways, outer `~` wraps `l~~l`.
        assert!(ast_capped.contains("X(tag_l)[T(\"l~~l\")]"));
    }
}
