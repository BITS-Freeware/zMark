//! The block-structure parser: phase 1 of the two-phase CommonMark
//! algorithm.
//!
//! Lines are processed one at a time against a stack of open blocks, in the
//! shape the specification's appendix describes: match the open containers
//! against the line's prefix, close what no longer matches (except lazy
//! paragraph continuations, which stay open), open any new blocks the line
//! starts, then add the remaining text to the open leaf block. The mechanics
//! follow the reference implementation closely: per-container offsets are
//! relative to the parent's content column, list-item padding follows the
//! reference algorithm exactly, and per-node last-line-blank flags decide
//! tight versus loose lists when a list closes.

mod cursor;
pub(crate) mod gathered;
mod leaf;
#[doc(hidden)]
pub(crate) mod textmap;

use crate::arena::{Arena, NodeId};
use crate::node::{
    CodeBlockData, HeadingData, HtmlBlockData, ItemData, LinkDef, ListData, Node, SpannedDef,
};
use crate::span::Span;
pub(crate) use cursor::Cursor;
use gathered::Gathered;
use std::borrow::Cow;
use std::collections::HashMap;
pub(crate) use textmap::SpanMap;
use textmap::{LineAnchor, MapId, TextMap, TextMaps};

#[cfg(feature = "_raw-def-labels")]
type RawDefLabels<'a> = Vec<Cow<'a, str>>;
#[cfg(not(feature = "_raw-def-labels"))]
type RawDefLabels<'a> = ();

/// Return value of [`Parser::run`]: arena, root node, resolved link
/// reference definitions, parse problems, spanned definitions, and
/// untrimmed raw definition labels.
type BlockRunOutput<'a> = (
    Arena<'a>,
    NodeId,
    HashMap<String, LinkDef<'a>>,
    Vec<crate::problems::Problem>,
    Vec<SpannedDef<'a>>,
    RawDefLabels<'a>,
);

/// The mutable state of one open block while parsing.
enum OpenKind<'a> {
    /// The document root.
    Document,
    /// A `>` block quote.
    BlockQuote,
    /// A list holding the marker type of its items. `blank_line` is
    /// whether the last line that reached the list was blank from there:
    /// then every block below it matched that line, and an empty line
    /// after it changes nothing below it either (see `walk`).
    List { data: ListData, blank_line: bool },
    /// A list item; `content_offset` is how many columns the item's content
    /// starts past its parent container's content column. `held` is
    /// whether the item ever held a block: a paragraph of link reference
    /// definitions leaves no child behind, yet the item did not begin
    /// blank, so a blank line does not end it.
    Item { content_offset: usize, held: bool },
    /// A paragraph accumulating text.
    Paragraph {
        text: Gathered<'a>,
        /// The text's line anchors, once a line did not follow on from
        /// the one before in the source; until then the text is a
        /// stretch of the source and maps by its start.
        map: Option<MapId>,
        /// Whether this paragraph already declined an extension block
        /// start; hooks are not offered it again.
        visited: bool,
    },
    /// A paragraph that became a setext heading; the node is finished and
    /// the frame only carries its span.
    Heading,
    /// A fenced or indented code block accumulating lines. For a fenced
    /// block the opening line's remainder (the info string) stays at the
    /// front of the literal until the block closes.
    CodeBlock {
        fenced: bool,
        fence_char: u8,
        fence_len: usize,
        fence_offset: usize,
        literal: Gathered<'a>,
    },
    /// A raw HTML block of one of the seven kinds.
    HtmlBlock { kind: u8, literal: Gathered<'a> },
    /// An extension block: which registered extension owns it and its
    /// opaque state, taken out for hook calls and put back after.
    Extension {
        index: usize,
        state: Option<Box<dyn std::any::Any + Send>>,
    },
    /// A native GFM pipe table on the one-call HTML
    /// path (decision 0099).
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    NativeTable {
        table_idx: u32,
        columns: usize,
        padded: usize,
        bytes: usize,
        /// Pointer and length of the line `walk` already scanned into
        /// `tables.scan_cells`, so `try_native_table_row` reuses it.
        scanned_ptr: usize,
        scanned_len: usize,
    },
}

/// Outcome of the native GFM block-start step inside `open_new_blocks`.
#[cfg(all(
    feature = "native-gfm",
    not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
))]
enum NativeStart {
    /// Opened or continued a native GFM table block.
    Opened(NodeId),
    /// Consumed a tasklist prefix (`[x]` / `[ ]`) and stopped the
    /// block-start loop so the remainder becomes paragraph text.
    Consumed,
    /// Nothing matched.
    None,
}

/// An open list item whose last block was a paragraph of link reference
/// definitions, which left no node: where the item sits on the open
/// stack, how many children it had then, and whether a blank line has
/// landed in it since.
#[derive(Clone, Copy)]
struct DefinitionTail {
    depth: usize,
    item: NodeId,
    children: usize,
    blank: bool,
}

/// One entry in the stack of open blocks.
pub(crate) struct Frame<'a> {
    id: NodeId,
    /// How many container blocks (block quotes, list items, and
    /// block-holding extension blocks) sit in `open[..=depth]`,
    /// including this frame itself.
    containers: u32,
    kind: OpenKind<'a>,
    /// The line number the block started on, counting from one.
    start_line: usize,
    /// The source offset where the block began.
    start_offset: usize,
    /// The source offset just past the block's last line so far.
    end_offset: usize,
}

/// A collected link reference definition with its normalized label.
/// The result of matching the open containers against one line.
enum WalkResult {
    /// Every open container matched.
    Matched,
    /// The frame at `depth` failed to match; frames at `depth..` must close.
    FailedAt(usize),
    /// A closing code fence consumed the line and closed its block; the rest
    /// of the line's processing is skipped.
    FenceClosed,
    /// An extension block closed with the line consumed whole — a closing
    /// fence; frames at `depth..` must close and the line's processing is
    /// skipped.
    ClosedAt(usize),
}

/// What the setext-underline check decided to do with an open paragraph.
enum SetextOutcome {
    /// The paragraph became a heading.
    Converted(NodeId),
    /// The paragraph was nothing but link definitions; it stays open with
    /// empty text, and the line goes on to the other block starts.
    Dissolved,
    /// The line is not a setext underline.
    NotSetext,
}

/// A parsed document: the arena tree, the root node, and the link reference
/// definitions the document defines.
#[non_exhaustive]
pub struct Document<'a> {
    /// The nodes of the document, stored in one arena.
    pub arena: Arena<'a>,
    /// The document root node.
    pub root: NodeId,
    /// The document's link reference definitions, keyed by their normalized
    /// label (lowercased, whitespace runs collapsed to one space).
    pub link_defs: HashMap<String, LinkDef<'a>>,
    /// Every link reference definition the document defines, in document
    /// order and including duplicates; see [`SpannedDef`].
    pub defs: Vec<SpannedDef<'a>>,
    /// The problems the parse noticed in its source: broken references
    /// and similar issues the tree absorbed without changing the
    /// output. Empty unless something was found; see
    /// [`crate::problems::Problem`].
    pub problems: Vec<crate::problems::Problem>,
    /// How many bytes of destinations and titles the document's
    /// reference links took from their definitions, at most; `None`
    /// when the parse left a reference as text at the expansion limit.
    /// The incremental editor reads it to tell whether an update could
    /// meet that limit. Not part of the stable API (decision 0069).
    #[doc(hidden)]
    pub reference_expansion: Option<usize>,
    /// The source the document was parsed from. Every node's span
    /// indexes it, and the renderer hands it to render hooks with each
    /// node's span (decision 0081).
    pub source: &'a str,
    /// Untrimmed raw link-definition labels parallel to `defs`, captured
    /// from the parser's container-stripped, `\n`-normalized, `\0`-replaced
    /// paragraph text.
    #[cfg_attr(not(feature = "_raw-def-labels"), allow(dead_code))]
    raw_def_labels: RawDefLabels<'a>,
}

/// The least a document's reference links may expand to, in bytes; a
/// larger document's limit is its size. Not part of the stable API
/// (decision 0069).
#[doc(hidden)]
pub const REFERENCE_EXPANSION_FLOOR: usize = crate::inline::REFERENCE_EXPANSION_FLOOR;

impl<'a> Document<'a> {
    /// A document from its parts, for the incremental editor, which
    /// assembles one from a previous document and a reparsed window.
    /// Not part of the stable API (decision 0069).
    #[doc(hidden)]
    #[must_use]
    pub fn from_parts(
        arena: Arena<'a>,
        root: NodeId,
        link_defs: HashMap<String, LinkDef<'a>>,
        defs: Vec<SpannedDef<'a>>,
        problems: Vec<crate::problems::Problem>,
        source: &'a str,
    ) -> Self {
        Document {
            arena,
            root,
            link_defs,
            defs,
            problems,
            reference_expansion: Some(0),
            source,
            #[cfg(feature = "_raw-def-labels")]
            raw_def_labels: Vec::new(),
            #[cfg(not(feature = "_raw-def-labels"))]
            raw_def_labels: (),
        }
    }

    /// The document with its reference expansion set, for the
    /// incremental editor, whose assembled document carries the
    /// previous one's. Not part of the stable API (decision 0069).
    #[doc(hidden)]
    #[must_use]
    pub fn with_reference_expansion(mut self, expansion: Option<usize>) -> Self {
        self.reference_expansion = expansion;
        self
    }

    /// The untrimmed raw label of `defs[index]` as gathered by the
    /// parser (container prefixes stripped, line endings normalized,
    /// NUL bytes replaced with U+FFFD). Not part of the stable API.
    #[doc(hidden)]
    #[must_use]
    pub fn raw_def_label(&self, index: usize) -> Option<&str> {
        #[cfg(feature = "_raw-def-labels")]
        {
            self.raw_def_labels.get(index).map(Cow::as_ref)
        }
        #[cfg(not(feature = "_raw-def-labels"))]
        {
            let _ = index;
            None
        }
    }

    /// All parser-gathered raw definition labels, parallel to `defs`.
    /// Not part of the stable API.
    #[doc(hidden)]
    #[must_use]
    pub fn raw_def_labels(&self) -> &[Cow<'a, str>] {
        #[cfg(feature = "_raw-def-labels")]
        {
            &self.raw_def_labels
        }
        #[cfg(not(feature = "_raw-def-labels"))]
        {
            &[]
        }
    }

    /// Sets the parser-gathered raw definition labels on an assembled
    /// document (used by `zmark-incremental`). Not part of the stable API.
    #[doc(hidden)]
    #[must_use]
    #[cfg_attr(not(feature = "_raw-def-labels"), allow(unused_mut))]
    pub fn with_raw_def_labels(mut self, labels: Vec<Cow<'a, str>>) -> Self {
        #[cfg(feature = "_raw-def-labels")]
        {
            self.raw_def_labels = labels;
        }
        #[cfg(not(feature = "_raw-def-labels"))]
        {
            let _ = labels;
        }
        self
    }
}

/// Parses the block structure of `src` into a [`Document`].
///
/// The block phase stores each leaf block's text; a post-pass then parses
/// every paragraph's and heading's inline content, so reference definitions
/// are visible to every leaf block in the document, as in the reference
/// parser.
#[must_use]
pub fn parse_document(src: &str) -> Document<'_> {
    parse_with(src, &crate::extension::Options::new())
}

/// The longest source any parse accepts: 4 GiB less one byte. The tree
/// stores source offsets in 32 bits (decision 0072). [`try_parse_with`]
/// and [`check_input`] refuse a longer source with [`InputTooLarge`],
/// whatever the options' own limit.
pub const MAX_INPUT_BYTES: usize = u32::MAX as usize;

/// Parses `src` with the given options: the registered extensions add
/// hooks to the parse, and their post-processing passes run once the
/// tree is complete. The nesting limit applies; the options' input size
/// limit does not, since this entry point cannot fail — [`try_parse_with`]
/// checks it.
///
/// # Panics
/// When `src` is longer than [`MAX_INPUT_BYTES`]; [`try_parse_with`]
/// reports that as an error instead.
pub fn parse_with<'a>(src: &'a str, options: &crate::extension::Options) -> Document<'a> {
    parse_reusing(src, options, &mut Scratch::default())
}

/// Parses `src` like [`parse_with`], taking the parse's working
/// storage from `scratch` and leaving it there afterwards, so a
/// [`Session`](crate::Session) parses each document in the storage the
/// ones before it grew.
pub(crate) fn parse_reusing<'a>(
    src: &'a str,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
) -> Document<'a> {
    // A parse begins: every extension gets the signal before the first
    // line, on an instance of its own for this parse where it keeps
    // state (decision 0093).
    parse_reusing_as(src, &options.begin_parse(), scratch, false)
}

/// Parses the block structure of `src`, leaving each leaf block's text
/// in place of its inline nodes for the one-call HTML path, which parses
/// the inline content as it renders each leaf (decision 0088). With
/// extensions, the leaves they need in the tree parse here, and the
/// scratch notes the others (decision 0089). The document goes only to
/// that renderer, and back to the session. The caller has begun the
/// parse: `options` is what
/// [`Options::begin_parse`](crate::extension::Options::begin_parse)
/// gave.
#[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
pub(crate) fn parse_blocks_reusing<'a>(
    src: &'a str,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
) -> Document<'a> {
    debug_assert!(
        options.prepared().scan.is_some(),
        "the extensions allow the one-call path"
    );
    parse_reusing_as(src, options, scratch, true)
}

/// Parses the block structure of `src` for the native
/// GFM one-call HTML path (decision 0099): built-in tables and tasklist
/// items run directly into `scratch.tables` without `dyn Extension`
/// hooks or per-cell heap allocations, and all leaf blocks defer their
/// inline scan to `render_native_gfm` in strict document order.
#[cfg(all(
    feature = "native-gfm",
    not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
))]
#[inline(never)]
pub(crate) fn parse_native_gfm_blocks_reusing<'a>(
    src: &'a str,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
) -> Document<'a> {
    #[allow(clippy::absurd_extreme_comparisons)]
    let fits = src.len() <= MAX_INPUT_BYTES;
    assert!(
        fits,
        "a {}-byte source is longer than the {MAX_INPUT_BYTES} bytes a parse accepts",
        src.len()
    );
    scratch.tables.clear();
    let mut parser = Parser::new(src, scratch);
    parser.max_nesting = options.nesting_limit();
    parser.defer_inlines = true;
    parser.native_gfm = true;
    let (arena, root, link_defs, problems, defs, raw_def_labels) = parser.run(scratch, None);
    Document {
        arena,
        root,
        link_defs,
        problems,
        defs,
        reference_expansion: scratch.inline.reference_expansion(),
        source: src,
        raw_def_labels,
    }
}

/// The parse both entry points above share, with the options
/// [`Options::begin_parse`](crate::extension::Options::begin_parse)
/// gave for it.
fn parse_reusing_as<'a>(
    src: &'a str,
    options: &crate::extension::Options,
    scratch: &mut Scratch,
    defer_inlines: bool,
) -> Document<'a> {
    #[allow(clippy::absurd_extreme_comparisons)]
    let fits = src.len() <= MAX_INPUT_BYTES;
    assert!(
        fits,
        "a {}-byte source is longer than the {MAX_INPUT_BYTES} bytes a parse accepts",
        src.len()
    );
    let mut parser = Parser::new(src, scratch).extensions(options);
    parser.max_nesting = options.nesting_limit();
    parser.reference_code_span_memo = options.uses_reference_code_span_memo();
    parser.defer_inlines = defer_inlines;
    let (arena, root, link_defs, problems, defs, raw_def_labels) =
        parser.run(scratch, Some(options));
    Document {
        arena,
        root,
        link_defs,
        problems,
        defs,
        reference_expansion: scratch.inline.reference_expansion(),
        source: src,
        raw_def_labels,
    }
}

/// A source longer than the options' input limit
/// ([`crate::extension::Options::max_input_bytes`]) or than any parse
/// accepts ([`MAX_INPUT_BYTES`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct InputTooLarge {
    /// The source's length in bytes.
    pub len: usize,
    /// The limit it passed, in bytes.
    pub limit: usize,
}

impl std::fmt::Display for InputTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the input is {} bytes, over the limit of {} bytes",
            self.len, self.limit
        )
    }
}

impl std::error::Error for InputTooLarge {}

/// Checks `src` against the options' input limit and
/// [`MAX_INPUT_BYTES`]: `Ok` when the source fits both.
///
/// # Errors
/// [`InputTooLarge`] when the source is longer than either limit; the
/// error names the lower.
pub fn check_input(src: &str, options: &crate::extension::Options) -> Result<(), InputTooLarge> {
    #[allow(clippy::unnecessary_min_or_max)]
    let limit = options
        .input_limit()
        .map_or(MAX_INPUT_BYTES, |limit| limit.min(MAX_INPUT_BYTES));
    if src.len() > limit {
        return Err(InputTooLarge {
            len: src.len(),
            limit,
        });
    }
    Ok(())
}

/// Parses `src` like [`parse_with`] after checking it against the
/// options' input limit; a source over the limit is not parsed at all.
///
/// # Errors
/// [`InputTooLarge`] when the source is longer than the limit.
pub fn try_parse_with<'a>(
    src: &'a str,
    options: &crate::extension::Options,
) -> Result<Document<'a>, InputTooLarge> {
    check_input(src, options)?;
    Ok(parse_with(src, options))
}

/// Puts problems in document order: by span start, then span end,
/// keeping the order problems with equal spans were recorded in.
///
/// The parse records problems in document order already; only
/// post-processing passes can append out of order. A plain merge sort
/// over indices keeps the wasm module small, where the standard
/// library's sort would add kilobytes.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn sort_problems(problems: &mut Vec<crate::problems::Problem>) {
    let key = |problem: &crate::problems::Problem| (problem.span.start, problem.span.end);
    if problems
        .windows(2)
        .all(|pair| key(&pair[0]) <= key(&pair[1]))
    {
        return;
    }
    let count = problems.len();
    let mut order: Vec<usize> = (0..count).collect();
    let mut merged = vec![0usize; count];
    let mut width = 1;
    while width < count {
        let mut start = 0;
        while start < count {
            let middle = (start + width).min(count);
            let end = (start + 2 * width).min(count);
            let (mut left, mut right, mut out) = (start, middle, start);
            while left < middle && right < end {
                // Ties take the left run first, which keeps the sort
                // stable.
                if key(&problems[order[right]]) < key(&problems[order[left]]) {
                    merged[out] = order[right];
                    right += 1;
                } else {
                    merged[out] = order[left];
                    left += 1;
                }
                out += 1;
            }
            merged[out..out + (middle - left)].copy_from_slice(&order[left..middle]);
            out += middle - left;
            merged[out..out + (end - right)].copy_from_slice(&order[right..end]);
            start = end;
        }
        std::mem::swap(&mut order, &mut merged);
        width *= 2;
    }
    let mut slots: Vec<Option<crate::problems::Problem>> =
        std::mem::take(problems).into_iter().map(Some).collect();
    problems.extend(
        order
            .into_iter()
            .map(|index| slots[index].take().expect("each index appears once")),
    );
}

/// Parses a source *fragment* — a substring of a larger document — for
/// incremental reparsing: the block and inline phases run exactly as
/// [`parse_with`] runs them over a standalone source, except that the
/// extensions' `begin_parse` and `post_process` hooks do not fire
/// (the caller drives those, per decision 0050, and passes the options
/// `Options::begin_parse` gave) and no front matter
/// prologue is claimed: a prologue exists only at the very beginning
/// of a document, and a fragment never begins one. Spans stay in
/// fragment coordinates: the caller shifts them into document
/// coordinates.
///
/// The fragment must start at a line start; the caller guarantees it.
/// `src` is any `&str` slice — the fragment parse borrows it the same
/// way a full parse borrows its source, so the returned tree's
/// `Cow::Borrowed` payloads point into `src`.
#[doc(hidden)]
#[must_use]
pub fn parse_fragment<'a>(src: &'a str, options: &crate::extension::Options) -> Document<'a> {
    let mut scratch = Scratch::default();
    let mut parser = Parser::new(src, &mut scratch).extensions(options);
    parser.claim_prologue = false;
    parser.max_nesting = options.nesting_limit();
    let (arena, root, link_defs, problems, defs, raw_def_labels) = parser.run(&mut scratch, None);
    Document {
        arena,
        root,
        link_defs,
        problems,
        defs,
        reference_expansion: scratch.inline.reference_expansion(),
        source: src,
        raw_def_labels,
    }
}

/// Reusable scratch storage for the two-phase incremental fragment seam,
/// eliminating per-edit `Scratch::default()` allocations. Not part of the
/// stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[derive(Default)]
pub struct FragmentScratch {
    parser: Scratch,
    render: crate::basic_html::Scratch,
}

#[cfg(feature = "_incremental-seam")]
impl FragmentScratch {
    /// Creates an empty reusable scratch pool.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reclaims an `Arena`'s backing buffers for subsequent parses.
    pub fn keep_arena(&mut self, arena: Arena<'_>) {
        self.parser.arena = arena.into_storage();
        self.parser.arena.trim_ext_pool(256);
    }

    /// Reclaims a `Vec<SpannedDef<'_>>`'s backing buffer for subsequent parses.
    pub fn keep_defs(&mut self, defs: Vec<SpannedDef<'_>>) {
        self.parser.defs = crate::session::reuse(defs);
    }

    /// Takes an empty `Arena` backed by this scratch's cached buffers.
    #[must_use]
    pub fn take_arena<'a>(&mut self) -> Arena<'a> {
        Arena::from_storage(std::mem::take(&mut self.parser.arena))
    }

    /// Releases oversized buffers left behind by cold open or bulk rebuilds
    /// so steady-state and post-deletion memory stays bounded.
    pub fn trim_to_normal(&mut self) {
        self.parser = Scratch::default();
        self.render = crate::basic_html::Scratch::default();
    }
}

/// Output of Phase-1 block parsing for a fragment or document. No Phase-2
/// inline work has run yet. Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub struct FragmentBlocks<'a> {
    /// The Phase-1 block tree (leaf blocks still hold raw `Node::Text`).
    pub arena: Arena<'a>,
    /// The `Node::Document` root in `arena`.
    pub root: NodeId,
    /// Link reference definitions scanned during Phase 1, in document order.
    pub defs: Vec<SpannedDef<'a>>,
    /// Parser-gathered untrimmed raw definition labels parallel to `defs`.
    pub raw_def_labels: Vec<Cow<'a, str>>,
    /// Block-level problems tagged with their emitting top-level block index.
    pub block_problems: Vec<(usize, crate::problems::Problem)>,
    /// Whether any block remained open on the parser stack at EOF before
    /// forced EOF closure (proves unclosed fences, HTML blocks 1–5, lists,
    /// indented code, or open extension blocks).
    pub last_block_unclosed: bool,
    /// `span.end` of the last top-level block (0 when `root` has no children).
    pub last_block_span_end: usize,
    /// Whether `definition_tail` was active at EOF before closure.
    pub has_open_definition_tail: bool,
    /// The exact slice parsed (truncated to the sync boundary when stopped
    /// early by [`parse_fragment_blocks_until_sync`]).
    pub source: &'a str,
    text_maps: TextMaps,
    reference_code_span_memo: bool,
}

#[cfg(feature = "_incremental-seam")]
impl<'a> FragmentBlocks<'a> {
    /// Returns this Phase-1 parse's backing storage back into `scratch`
    /// when discarding a speculative probe.
    pub fn recycle_into(mut self, scratch: &mut FragmentScratch) {
        scratch.parser.arena = self.arena.into_storage();
        scratch.parser.defs = crate::session::reuse(self.defs);
        self.text_maps.reset();
        scratch.parser.text_maps = self.text_maps;
    }

    /// Pops the trailing lookahead top-level block after forward convergence
    /// proves it started cleanly at `pre_lookahead_len`, leaving `self` as
    /// the exact Phase-1 result of `&self.source[..pre_lookahead_len]`.
    pub fn pop_lookahead_block(&mut self, pre_lookahead_len: usize) {
        let count = self.arena.children(self.root).len();
        if count > 0 {
            let lookahead_idx = count - 1;
            self.arena.pop_child(self.root);
            self.block_problems.retain(|(idx, _)| *idx != lookahead_idx);
        }
        self.source = &self.source[..pre_lookahead_len];
        self.arena
            .set_span(self.root, Span::new(0, pre_lookahead_len));
        self.last_block_unclosed = false;
        self.has_open_definition_tail = false;
        self.last_block_span_end = self
            .arena
            .children(self.root)
            .last()
            .map_or(0, |&id| self.arena.span(id).end);
    }

    /// Releases `text_maps` back to `scratch` after all range-based inline
    /// passes have completed.
    pub fn finish_text_maps(&mut self, scratch: &mut FragmentScratch) {
        self.text_maps.reset();
        scratch.parser.text_maps = std::mem::take(&mut self.text_maps);
    }
}

/// Output of Phase-2 inline parsing on a [`FragmentBlocks`]. Not part of the
/// stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub struct FragmentInlinesResult<'a> {
    /// Finalized arena with inline nodes attached.
    pub arena: Arena<'a>,
    /// Document root node.
    pub root: NodeId,
    /// Block and inline problems tagged with their emitting top-level block index.
    pub problems: Vec<(usize, crate::problems::Problem)>,
    /// Total reference-expansion bytes consumed by this fragment.
    pub ref_expansion_bytes: usize,
    /// Whether any reference link in this fragment was denied by the budget.
    pub ref_capped: bool,
}

/// Explicit CommonMark blank-line check (`\n`, `\r\n`, or lone `\r` preceded
/// only by spaces and tabs since the previous line ending or start).
#[cfg(feature = "_incremental-seam")]
fn ends_with_blank_line_bytes(bytes: &[u8]) -> bool {
    let mut end = if bytes.ends_with(b"\r\n") {
        bytes.len() - 2
    } else if matches!(bytes.last(), Some(b'\n' | b'\r')) {
        bytes.len() - 1
    } else {
        return false;
    };
    while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    end == 0 || matches!(bytes[end - 1], b'\n' | b'\r')
}

/// Phase-1 block parse for the incremental seam: runs only block structure
/// parsing (zero Phase-2 inline work), reusing `scratch`.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn parse_fragment_blocks<'a>(
    src: &'a str,
    options: &crate::extension::Options,
    claim_prologue: bool,
    scratch: &mut FragmentScratch,
) -> FragmentBlocks<'a> {
    parse_fragment_blocks_until_sync(src, &[], false, options, claim_prologue, scratch).0
}

/// Phase-1 streaming block parse that stops early at the first boundary in
/// `sync_boundaries` (`(byte_offset, page_idx)`) where the parser reaches a
/// proven neutral state.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn parse_fragment_blocks_until_sync<'a>(
    src: &'a str,
    sync_boundaries: &[(usize, usize)],
    reaches_back: bool,
    options: &crate::extension::Options,
    claim_prologue: bool,
    scratch: &mut FragmentScratch,
) -> (FragmentBlocks<'a>, Option<usize>) {
    #[allow(clippy::absurd_extreme_comparisons)]
    let fits = src.len() <= MAX_INPUT_BYTES;
    assert!(
        fits,
        "a {}-byte source is longer than the {MAX_INPUT_BYTES} bytes a parse accepts",
        src.len()
    );
    let mut parser = Parser::new(src, &mut scratch.parser).extensions(options);
    parser.claim_prologue = claim_prologue;
    parser.skip_local_link_defs = true;
    parser.max_nesting = options.nesting_limit();
    parser.reference_code_span_memo = options.uses_reference_code_span_memo();
    parser.run_blocks_only(&mut scratch.parser, sync_boundaries, reaches_back)
}

/// Runs Phase-2 inline parsing on `block_range` of `phase1`'s top-level
/// children against `global_link_defs` with an exact pre-allocation
/// `exact_budget` and an optional candidate reference-label observer.
///
/// Returns `(problems_tagged_by_block_idx, ref_expansion_bytes, ref_capped)`.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub use crate::inline::RefLabelBuf;

/// Normalizes `label` into `out` (reusing `out`'s buffer without allocating).
/// Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub fn normalize_label_into_buf(label: &str, out: &mut String) {
    normalize_label_into(label, out);
}

#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn parse_fragment_inlines_range<'a>(
    phase1: &mut FragmentBlocks<'a>,
    block_range: std::ops::Range<usize>,
    global_link_defs: &dyn crate::inline::FragmentLinkDefs,
    exact_budget: usize,
    mut ref_observer: Option<&mut RefLabelBuf>,
    options: &crate::extension::Options,
    scratch: &mut FragmentScratch,
) -> (Vec<(usize, crate::problems::Problem)>, usize, bool) {
    let extensions = (!options.is_empty()).then(|| options.extensions());
    let prepared = options.prepared();
    let dispatch = &prepared.dispatch;
    let session = &mut scratch.parser.inline;
    session.begin_parse_with_exact_budget(exact_budget);
    session.reference_memo = phase1.reference_code_span_memo;

    let text = &mut scratch.parser.join;
    let stack = &mut scratch.parser.leaves;
    let mut tagged_problems: Vec<(usize, crate::problems::Problem)> = Vec::new();
    let mut local_problems: Vec<crate::problems::Problem> = Vec::new();

    for block_idx in block_range {
        let top_id = phase1.arena.children(phase1.root)[block_idx];
        stack.clear();
        stack.push(top_id);
        while let Some(id) = stack.pop() {
            let is_leaf = match phase1.arena.kind(id) {
                Node::Paragraph | Node::Heading(_) => true,
                Node::Extension(ext) => prepared.is_inline_kind(&ext.kind),
                _ => false,
            };
            if is_leaf {
                let kids = phase1.arena.children(id);
                let lone = match kids {
                    [only] if matches!(phase1.arena.kind(*only), Node::Text(_)) => Some(*only),
                    _ => None,
                };
                let block_span = phase1.arena.span(id);
                let text_maps = &phase1.text_maps;
                let arena = &phase1.arena;
                let map_of = |text_id: NodeId| match text_maps.of(text_id) {
                    Some(map) => SpanMap::Anchors(map),
                    None => SpanMap::Linear(arena.span(text_id).start),
                };
                let mut parts: Vec<(usize, SpanMap<'_>)> = Vec::new();
                let span_map = match lone {
                    Some(only) => map_of(only),
                    None => {
                        text.clear();
                        for child in kids {
                            if let Node::Text(part) = arena.kind(*child) {
                                parts.push((text.len(), map_of(*child)));
                                text.push_str(part);
                            }
                        }
                        SpanMap::Parts(&parts)
                    }
                };
                if let Some(only) = lone {
                    let mut holds_mark = false;
                    let plain = match phase1.arena.kind(only) {
                        Node::Text(t) => crate::inline::plain_run(t, dispatch, &mut holds_mark),
                        _ => None,
                    };
                    if let Some(len) = plain {
                        let span = span_map.map_span(0, len);
                        let source = phase1.source;
                        if let Node::Text(t) = phase1.arena.kind_mut(only) {
                            match t {
                                Cow::Borrowed(s) => *s = &s[..len],
                                Cow::Owned(owned) => {
                                    owned.truncate(len);
                                    if let Some(bytes) = source
                                        .get(span.start..span.end)
                                        .filter(|bytes| *bytes == owned.as_str())
                                    {
                                        *t = Cow::Borrowed(bytes);
                                    }
                                }
                            }
                        }
                        phase1.arena.set_span(only, span);
                        continue;
                    }
                }
                let mut part: Cow<'_, str> = Cow::Borrowed("");
                if let Some(only) = lone {
                    if let Node::Text(only_text) = phase1.arena.kind_mut(only) {
                        part = std::mem::take(only_text);
                    }
                }
                let input: &str = if lone.is_some() { &part } else { text };
                phase1.arena.clear_children(id);
                local_problems.clear();
                let _ = crate::inline::parse_inlines_external(
                    session,
                    input,
                    phase1.source,
                    global_link_defs,
                    ref_observer.as_deref_mut(),
                    &mut phase1.arena,
                    id,
                    block_span,
                    &mut local_problems,
                    extensions,
                    dispatch,
                    span_map,
                    lone,
                );
                for problem in local_problems.drain(..) {
                    tagged_problems.push((block_idx, problem));
                }
            } else {
                stack.extend(phase1.arena.children(id).iter().rev().copied());
            }
        }
    }
    let spent = session.reference_spent();
    let capped = session.reference_was_capped();
    (tagged_problems, spent, capped)
}

/// Runs Phase-2 inline parsing on all top-level blocks of `phase1` against
/// `global_link_defs` and returns `text_maps` back to `scratch`.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn parse_fragment_inlines<'a>(
    mut phase1: FragmentBlocks<'a>,
    global_link_defs: &dyn crate::inline::FragmentLinkDefs,
    exact_budget: usize,
    ref_observer: Option<&mut RefLabelBuf>,
    options: &crate::extension::Options,
    scratch: &mut FragmentScratch,
) -> FragmentInlinesResult<'a> {
    let block_count = phase1.arena.children(phase1.root).len();
    let (inline_problems, ref_expansion_bytes, ref_capped) = parse_fragment_inlines_range(
        &mut phase1,
        0..block_count,
        global_link_defs,
        exact_budget,
        ref_observer,
        options,
        scratch,
    );
    phase1.finish_text_maps(scratch);
    let mut problems = phase1.block_problems;
    problems.extend(inline_problems);
    FragmentInlinesResult {
        arena: phase1.arena,
        root: phase1.root,
        problems,
        ref_expansion_bytes,
        ref_capped,
    }
}

/// Renders `document` into `out` (which must be empty) reusing `scratch`'s
/// internal render stack. Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub fn render_document_reusing(
    document: &Document<'_>,
    options: &crate::extension::Options,
    scratch: &mut FragmentScratch,
    out: &mut String,
) {
    crate::basic_html::render_reusing(document, options, &mut scratch.render, out);
}

/// Splits a front matter prologue off the very beginning of `src`,
/// returning the byte offset one past its last byte. Mirrors the
/// reference algorithm exactly: one leading byte order mark may
/// precede the opener; the opener is the delimiter followed by a line
/// ending; the closer is the first later occurrence of a line ending,
/// the delimiter, and then a line ending or the end of input —
/// searched as three patterns in the reference's priority order, so a
/// carriage-return closer anywhere in the body wins over an earlier
/// line-feed closer; the closer's own line ending and one following
/// blank line belong to the prologue. An empty body does not close
/// (the closer search needs a preceding line ending inside the body).
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn split_off_front_matter(src: &str, delimiter: &str) -> Option<usize> {
    split_off_front_matter_inner(src, delimiter)
}

#[cfg(not(feature = "_incremental-seam"))]
fn split_off_front_matter(src: &str, delimiter: &str) -> Option<usize> {
    split_off_front_matter_inner(src, delimiter)
}

#[inline(always)]
fn split_off_front_matter_inner(src: &str, delimiter: &str) -> Option<usize> {
    let mut at = 0usize;
    if src.starts_with('\u{feff}') {
        at = '\u{feff}'.len_utf8();
    }
    if !src[at..].starts_with(delimiter) {
        return None;
    }
    at += delimiter.len();
    if src[at..].starts_with('\n') {
        at += 1;
    } else if src[at..].starts_with("\r\n") {
        at += 2;
    } else {
        return None;
    }
    let body = &src[at..];
    // The first closer of each pattern, found in one pass over the line
    // endings: a substring search would add its searcher to the
    // WebAssembly modules for this alone.
    let mut line_feed = None;
    let mut bare = None;
    let mut carriage_return = None;
    for (feed, _) in body.match_indices('\n') {
        let Some(after) = body[feed + 1..].strip_prefix(delimiter) else {
            continue;
        };
        if after.starts_with("\r\n") {
            carriage_return = Some(feed);
            break;
        }
        if after.starts_with('\n') {
            line_feed = line_feed.or(Some(feed));
        }
        bare = bare.or(Some(feed));
    }
    at += carriage_return.or(line_feed).or(bare)? + 1 + delimiter.len();
    if at == src.len() {
        return Some(at);
    }
    if src[at..].starts_with('\n') {
        at += 1;
    } else if src[at..].starts_with("\r\n") {
        at += 2;
    } else {
        return None;
    }
    if src[at..].starts_with('\n') {
        at += 1;
    } else if src[at..].starts_with("\r\n") {
        at += 2;
    }
    Some(at)
}

/// Prepares a converted paragraph's prefix as paragraph text: `\|`
/// unescapes to `|` and the whole prefix is trimmed, as the reference
/// implementations prepare a table's pre-header text. Returns the text
/// with each of its bytes' offsets in `raw`: an unescaped `|` stands
/// for the pipe after its backslash.
fn unescape_pipes_trim(raw: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(raw.len());
    let mut offsets = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'|') {
            out.push('|');
            offsets.push(i + 1);
            i += 2;
        } else {
            let ch = raw[i..].chars().next().unwrap();
            out.push(ch);
            offsets.extend(i..i + ch.len_utf8());
            i += ch.len_utf8();
        }
    }
    let start = out.len() - out.trim_start().len();
    let end = out.trim_end().len().max(start);
    offsets.truncate(end);
    offsets.drain(..start);
    (out[start..end].to_owned(), offsets)
}

/// Parses the block structure of `src`.
/// The parser's working storage between documents: every vector a
/// parse grows, emptied, so a [`Session`](crate::Session) gives the next
/// parse their capacity instead of allocating it again. A one-off parse
/// starts from an empty one, which allocates nothing.
#[derive(Default)]
pub(crate) struct Scratch {
    arena: crate::arena::Storage,
    open: Vec<Frame<'static>>,
    last_line_blank: Vec<bool>,
    loose_items: Vec<bool>,
    text_maps: TextMaps,
    extension_frames: Vec<usize>,
    defs: Vec<SpannedDef<'static>>,
    problems: Vec<crate::problems::Problem>,
    inline: crate::inline::InlineSession,
    join: String,
    leaves: Vec<NodeId>,
    /// The last parse's leaf blocks whose text holds a mark byte, in
    /// document order (see `Extension::text_marks`).
    marked: Vec<NodeId>,
    /// Whether the last parse vouches for `marked`: its extensions
    /// declared marks the inline parser notes, and no hook put a text
    /// node with one outside the leaf blocks.
    marks_vouched: bool,
    /// The leaf blocks the last one-call parse with extensions left for
    /// the renderer to scan, one bit per node id (decision 0089).
    deferred: Vec<u64>,
    /// Whether the last one-call parse left every leaf block for the
    /// renderer to scan, which `deferred` then does not list (decision
    /// 0097).
    every_leaf_deferred: bool,
    /// Reusable flat-slice tables and tasklist states for the native
    /// GFM one-call fast path (decision 0099).
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    tables: crate::native_gfm::TableStore,
}

impl Scratch {
    /// The inline parser's buffers, the join buffer, and the leaves left
    /// to scan, `None` when they are all of them, for the one-call HTML
    /// path to parse each leaf's inline content as it renders it.
    pub(crate) fn inline_parts(
        &mut self,
    ) -> (
        &mut crate::inline::InlineSession,
        &mut String,
        Option<&[u64]>,
    ) {
        let deferred = (!self.every_leaf_deferred).then_some(self.deferred.as_slice());
        (&mut self.inline, &mut self.join, deferred)
    }

    /// The inline parser's buffers, join buffer, and native GFM table /
    /// tasklist store for `render_native_gfm` (decision 0099).
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    pub(crate) fn native_gfm_parts(
        &mut self,
    ) -> (
        &mut crate::inline::InlineSession,
        &mut String,
        &crate::native_gfm::TableStore,
    ) {
        (&mut self.inline, &mut self.join, &self.tables)
    }

    /// Whether the last one-call parse left any leaf to the scan.
    pub(crate) fn defers_any(&self) -> bool {
        self.every_leaf_deferred || self.deferred.iter().any(|&word| word != 0)
    }

    /// Keeps a finished document's storage for the next parse.
    pub(crate) fn keep(&mut self, document: Document<'_>) {
        self.arena = document.arena.into_storage();
        self.defs = crate::session::reuse(document.defs);
        let mut problems = document.problems;
        problems.clear();
        self.problems = problems;
    }
}

struct Parser<'a, 'ext> {
    src: &'a str,
    arena: Arena<'a>,
    open: Vec<Frame<'a>>,
    line_number: usize,
    link_defs: HashMap<String, LinkDef<'a>>,
    /// Every definition scanned, in document order with duplicates;
    /// `link_defs` keeps only the first of each label.
    defs: Vec<SpannedDef<'a>>,
    /// Untrimmed raw labels parallel to `defs`.
    raw_def_labels: RawDefLabels<'a>,
    /// Whether each node's last processed line was blank, indexed by node.
    last_line_blank: Vec<bool>,
    /// The place on the open stack of the one block there that may hold
    /// a set last-line-blank flag.
    blank_open: Option<usize>,
    /// Items that hold two blocks with a blank line between them where one
    /// of them is a paragraph of definitions, which leaves no node behind;
    /// indexed by node (see `definitions_closed`).
    loose_items: Vec<bool>,
    /// The open item whose last block was a paragraph of definitions,
    /// followed until it gains a block or closes (see
    /// `track_definitions`). There is one at most: a second paragraph
    /// of definitions closes in the same item, in a block that item
    /// gained, or after it closed.
    definition_tail: Option<DefinitionTail>,
    /// Whether the line being processed is a plain slice of the source.
    /// A line containing NUL bytes is rebuilt with U+FFFD replacements
    /// and is not, so its content must not be borrowed from the source.
    line_is_src: bool,
    /// How far into the current line `source_past_nuls` has walked: a
    /// position in the line and the source bytes it stands for; reset for
    /// every line with a NUL.
    nul_walk: std::cell::Cell<(usize, usize)>,
    /// The maps from text-buffer offsets back to source offsets, for
    /// the inline texts that are not a stretch of the source, filed
    /// under their text nodes. The inline phase reads them to place
    /// inline nodes' spans in the source.
    text_maps: TextMaps,
    /// The registered extensions, or `None` on the plain path; passed
    /// through to the inline phase's hook sites.
    extensions: Option<&'ext [std::sync::Arc<dyn crate::extension::Extension>]>,
    /// The deepest container nesting the parse opens, `None` when
    /// unlimited ([`crate::extension::Options::max_nesting`]).
    max_nesting: Option<usize>,
    /// The current line's range known to hold no thematic break (see
    /// `leaf::thematic_break`); reset for every line.
    thematic_dead: std::cell::Cell<(usize, usize)>,
    /// Stack positions of the open extension frames, in stack order. Their
    /// hooks see every line, so the blank-line shortcut in `walk` stops
    /// above the first of them.
    extension_frames: Vec<usize>,
    /// See `Options::reference_code_span_memo`; the differential tests'
    /// switch, off otherwise.
    pub(crate) reference_code_span_memo: bool,
    /// Whether the leaf blocks keep their text for the one-call HTML
    /// path to parse as it renders them (decision 0088), rather than
    /// getting their inline nodes here.
    defer_inlines: bool,
    /// Whether this parse runs the native GFM fast path
    /// (decision 0099).
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    native_gfm: bool,
    /// Flat-slice tables and tasklist states for the native GFM fast path.
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    tables: crate::native_gfm::TableStore,
    /// The problems the parse noticed, drained from the inline phase
    /// and handed to the document.
    problems: Vec<crate::problems::Problem>,
    /// Whether a block-start hook consumed the current line, which
    /// makes it not blank however empty the rest looks.
    line_consumed: bool,
    /// Extension blocks opened so far on the current line. A hook that
    /// opens a block without advancing the cursor would be offered the
    /// same text again and again; the cap ends that loop and keeps any
    /// hostile extension from spinning the parse.
    extension_opens: usize,
    /// How many extension containers matched the current line without
    /// taking any of it (see [`UNMARKED_CONTAINERS`]).
    unmarked: usize,
    /// Whether a registered front matter delimiter may claim a
    /// prologue at the source's start: true for a document, false for
    /// a fragment (see [`parse_fragment`]).
    claim_prologue: bool,
    /// The registered extensions' declarations (decision 0084), empty
    /// without extensions: the table of block start bytes and the
    /// inline phase's trigger tables among them.
    /// True when the incremental Phase-1 seam discards `self.link_defs`
    /// (building a global `LinkDefIndex` from `self.defs` instead).
    #[cfg(feature = "_incremental-seam")]
    skip_local_link_defs: bool,
    prepared: &'ext crate::prepared::Prepared,
}

use crate::prepared::EXTENSION_START_BITS;

/// How many extension blocks one line may open. Legitimate chains are
/// short (`: - item` opens two); anything past the cap cannot advance
/// the line and is an extension fighting itself.
const EXTENSION_OPENS_PER_LINE: usize = 16;

/// How many extension containers a line may pass through without a mark
/// of its own for them before it opens no more. A block quote costs each
/// of its lines a `>` and a list item its indentation, so the lines pay
/// for their depth; a container fenced by its first and last line costs
/// the lines between them nothing, and without a bound each of many
/// lines would pass through each of many such containers (decision 0094).
const UNMARKED_CONTAINERS: usize = 100;

/// The state behind a block-start hook. Its fields stay private to
/// the parser; hooks reach the state through the context's methods.
pub(crate) struct StartInner<'p, 'a, 'l, 'ext> {
    parser: &'p mut Parser<'a, 'ext>,
    pub(crate) cursor: &'p mut Cursor<'l>,
    line_offset: usize,
    line_stop: usize,
    line: &'l [u8],
    indented: bool,
    indent: usize,
    extension: usize,
    fired: bool,
    fired_node: Option<NodeId>,
}

/// What every extension asked about a line's block start is given:
/// the line's place, its content from the first non-space byte, and
/// its indentation.
struct ExtensionStart<'l> {
    line_offset: usize,
    line_stop: usize,
    line: &'l [u8],
    indent: usize,
}

impl<'p, 'a, 'l, 'ext> StartInner<'p, 'a, 'l, 'ext> {
    /// The index of the extension whose hook is running.
    pub(crate) fn extension_index(&self) -> usize {
        self.extension
    }

    /// The current line's content from its first non-space byte,
    /// without the line ending.
    pub(crate) fn line(&self) -> &'l [u8] {
        self.line
    }

    /// Whether the line's first non-space byte sits four or more
    /// virtual columns past the container prefixes.
    pub(crate) fn indented(&self) -> bool {
        self.indented
    }

    /// How many virtual columns the line's first non-space byte sits
    /// past the container prefixes.
    pub(crate) fn indent(&self) -> usize {
        self.indent
    }

    /// The arena, for hooks that build their block's children.
    pub(crate) fn arena_mut(&mut self) -> &mut crate::arena::Arena<'a> {
        &mut self.parser.arena
    }

    /// The deepest open frame's node when it is an extension block.
    pub(crate) fn open_node(&self) -> Option<NodeId> {
        let frame = self.parser.open.last().unwrap();
        match &frame.kind {
            OpenKind::Extension { .. } => Some(frame.id),
            _ => None,
        }
    }

    /// The open extension block's state, when the deepest frame is one.
    pub(crate) fn frame_state(&mut self) -> Option<&mut dyn std::any::Any> {
        match &mut self.parser.open.last_mut().unwrap().kind {
            OpenKind::Extension { state, .. } => state.as_deref_mut().map(|s| s as _),
            _ => None,
        }
    }

    /// Consumes the rest of the line as content of the open block
    /// without opening a new one, for hooks that append to the open
    /// block directly.
    pub(crate) fn absorb_line(&mut self) {
        self.parser.line_consumed = true;
        self.cursor.bump_all();
        self.fired = true;
    }

    /// Consumes `bytes` more bytes of the line at the current content
    /// position without marking the line consumed or stopping later
    /// hooks: the remaining line still opens a paragraph in the open
    /// container as usual, with the reference's exact walk-break
    /// behavior for hooks that peel a prefix off a kept line.
    pub(crate) fn consume(&mut self, bytes: usize) {
        self.cursor.bump_n(bytes);
    }

    /// The full current line, from its first byte, without its line
    /// ending. The cursor holds the line slice for its whole life, so
    /// container prefixes and leading whitespace are still in it.
    pub(crate) fn raw_line(&self) -> &'l [u8] {
        self.cursor.line()
    }

    /// The deepest open frame's node when it is a plain container.
    pub(crate) fn container_node(&self) -> Option<NodeId> {
        let frame = self.parser.open.last().unwrap();
        match frame.kind {
            OpenKind::Paragraph { .. }
            | OpenKind::Extension { .. }
            | OpenKind::Heading
            | OpenKind::CodeBlock { .. }
            | OpenKind::HtmlBlock { .. } => None,
            _ => Some(frame.id),
        }
    }

    /// What the new block would open in.
    pub(crate) fn container(&self) -> crate::extension::StartContainer {
        match &self.parser.open.last().unwrap().kind {
            OpenKind::Paragraph { .. } => crate::extension::StartContainer::Paragraph,
            OpenKind::Extension { index, .. } => {
                crate::extension::StartContainer::Extension(*index)
            }
            _ => crate::extension::StartContainer::Container,
        }
    }

    /// The line content as a slice of the source, when the parser read
    /// it from the source as it stands.
    pub(crate) fn source_line(&self) -> Option<&'a str> {
        if !self.parser.line_is_src {
            return None;
        }
        let start = self.line_start_offset();
        let line = self.parser.src.get(start..start + self.line.len())?;
        debug_assert_eq!(line.as_bytes(), self.line, "the line is the source's");
        Some(line)
    }

    /// The source offset of the line content's first byte.
    pub(crate) fn line_start_offset(&self) -> usize {
        let prefix = self.cursor.line().len() - self.line.len();
        self.parser.source_at(self.line_offset, prefix)
    }

    /// The source offset of every byte of the hook's line, and of its
    /// end. After a NUL, which the parser replaced with the three bytes
    /// of U+FFFD, positions in the line run ahead of the source, and
    /// each replacement byte maps to the NUL's own offset.
    pub(crate) fn line_source_offsets(&self) -> Vec<usize> {
        self.parser
            .rebuilt_offsets(self.line_start_offset(), self.line_stop)
            .chain([self.line_stop])
            .collect()
    }

    /// Gives `node`'s text child a source offset for each of its bytes,
    /// so the inline phase maps the nodes it parses from that text back
    /// to the source exactly.
    pub(crate) fn set_text_offsets(&mut self, node: NodeId, offsets: Vec<usize>) {
        // The map belongs to the text, so it is filed under the text
        // node and follows it wherever a hook moves it.
        let Some(&text) = self
            .parser
            .arena
            .children(node)
            .iter()
            .rev()
            .find(|&&child| matches!(self.parser.arena.kind(child), Node::Text(_)))
        else {
            return;
        };
        let id = self.parser.text_maps.fresh();
        *self.parser.text_maps.get_mut(id) = TextMap::from_offsets(offsets);
        self.parser.text_maps.assign(text, id);
    }

    /// The source span of the open paragraph text's buffer range
    /// `[start, end)`, through the paragraph's text map; the range is
    /// kept to the text.
    pub(crate) fn paragraph_span(&self, start: usize, end: usize) -> Option<Span> {
        let frame = self.parser.open.last().unwrap();
        let OpenKind::Paragraph { text, .. } = &frame.kind else {
            return None;
        };
        let end = end.min(text.len());
        let start = start.min(end);
        Some(self.parser.frame_span_map(frame).map_span(start, end))
    }

    /// The open paragraph's accumulated text, if any.
    pub(crate) fn paragraph_text(&self) -> Option<&str> {
        match &self.parser.open.last().unwrap().kind {
            OpenKind::Paragraph { text, .. } => Some(text),
            _ => None,
        }
    }

    /// Marks the open paragraph as having declined this hook.
    pub(crate) fn visit_paragraph(&mut self) {
        if let OpenKind::Paragraph { visited, .. } = &mut self.parser.open.last_mut().unwrap().kind
        {
            *visited = true;
        }
    }

    /// Converts the open paragraph into an extension block of the
    /// running extension. The text before `pre_len` becomes a
    /// paragraph in front of the new block, with `\|` unescaped
    /// and the prefix trimmed.
    pub(crate) fn convert_paragraph(
        &mut self,
        kind: crate::extension::Name,
        pre_len: usize,
        state: Box<dyn std::any::Any + Send>,
    ) -> NodeId {
        let frame = self.parser.open.pop().expect("a paragraph frame is open");
        let OpenKind::Paragraph { text, map, .. } = &frame.kind else {
            panic!("convert_paragraph without an open paragraph");
        };
        let mut pre_len = pre_len;
        while pre_len < text.len() && !text.is_char_boundary(pre_len) {
            pre_len += 1;
        }
        // The paragraph's map leaves the pool for good: the kept text's
        // map is built from it below, and nothing holds the paragraph's
        // own text after this.
        let taken = map.map(|id| std::mem::take(self.parser.text_maps.get_mut(id)));
        let span_map = match &taken {
            Some(map) => SpanMap::Anchors(map),
            None => SpanMap::Linear(frame.start_offset),
        };
        let node = self.parser.arena.extension_node(kind, Vec::new());
        self.parser.arena.set_kind(frame.id, node);
        if pre_len > text.len() {
            pre_len = 0;
        }
        // Source offsets through the paragraph's line anchors: the new
        // block starts at its first line, after the text kept in front
        // of it, so the two never overlap. With all of the text kept in
        // front, its first line is the one the hook was called with.
        let block_start = if pre_len == 0 {
            frame.start_offset
        } else if pre_len == text.len() {
            self.line_start_offset()
        } else {
            span_map.map_byte(pre_len)
        };
        self.parser
            .arena
            .set_span(frame.id, Span::empty(block_start));
        let (pre, offsets) = unescape_pipes_trim(&text[..pre_len]);
        if !pre.is_empty() {
            let parent = self.parser.open.last().unwrap().id;
            let kept = &text[..pre_len];
            let pre_end = kept.strip_suffix('\n').unwrap_or(kept).len();
            let pre_id = self
                .parser
                .arena
                .alloc(Node::Paragraph, span_map.map_span(0, pre_end));
            // The kept text is not the paragraph's text: the trim
            // and the unescaping moved its bytes. Each byte keeps
            // the source offset of the paragraph byte it came from,
            // so the inline phase maps its spans to the source.
            let sources = offsets.iter().map(|&at| span_map.map_byte(at));
            let pre_map = TextMap::from_offsets(sources.collect());
            let text_span = pre_map.map_span(0, pre.len());
            let text_id = self
                .parser
                .arena
                .alloc(Node::Text(Cow::Owned(pre)), text_span);
            self.parser.arena.push_child(pre_id, text_id);
            let pre_map_id = self.parser.text_maps.fresh();
            *self.parser.text_maps.get_mut(pre_map_id) = pre_map;
            self.parser.text_maps.assign(text_id, pre_map_id);
            // The former paragraph node was the parent's last
            // child; put the new paragraph in front of it.
            let last = self.parser.arena.pop_child(parent);
            debug_assert_eq!(last, Some(frame.id));
            self.parser.arena.push_child(parent, pre_id);
            self.parser.arena.push_child(parent, frame.id);
        }
        self.parser.set_last_line_blank(frame.id, false);
        self.parser.extension_frames.push(self.parser.open.len());
        self.parser.push_frame(
            frame.id,
            OpenKind::Extension {
                index: self.extension,
                state: Some(state),
            },
            block_start,
            self.line_stop,
        );
        self.parser.line_consumed = true;
        self.cursor.bump_all();
        self.fired = true;
        self.fired_node = Some(frame.id);
        frame.id
    }

    /// Opens an extension block of the running extension inside
    /// the container the hook was called with.
    pub(crate) fn open_extension(
        &mut self,
        kind: crate::extension::Name,
        state: Box<dyn std::any::Any + Send>,
    ) -> NodeId {
        #[cfg(feature = "_incremental-seam")]
        let id = self.open_extension_keep_rest_with_attrs(kind, Vec::new(), state);
        #[cfg(not(feature = "_incremental-seam"))]
        let id = self.open_extension_keep_rest(kind, state);
        self.parser.line_consumed = true;
        self.cursor.bump_all();
        id
    }

    /// Opens an extension block like
    /// [`open_extension`](Self::open_extension), but leaves the line's
    /// remaining bytes at the cursor for the parser to add to the new
    /// block — the way a list item's marker is consumed and the item's
    /// first line stays. The hook calls
    /// [`seek_content`](Self::seek_content) to move the cursor past
    /// its marker first.
    #[cfg(not(feature = "_incremental-seam"))]
    pub(crate) fn open_extension_keep_rest(
        &mut self,
        kind: crate::extension::Name,
        state: Box<dyn std::any::Any + Send>,
    ) -> NodeId {
        self.parser.close_until_can_contain();
        // The block starts at its own first byte, not at the prefixes of
        // the containers it is in.
        let start = self.line_start_offset();
        let parent = self.parser.open.last().unwrap().id;
        let id = self
            .parser
            .arena
            .alloc_extension(kind, Vec::new(), Span::empty(start));
        self.parser.arena.push_child(parent, id);
        self.parser.extension_frames.push(self.parser.open.len());
        self.parser.push_frame(
            id,
            OpenKind::Extension {
                index: self.extension,
                state: Some(state),
            },
            start,
            self.line_stop,
        );
        self.fired = true;
        self.fired_node = Some(id);
        id
    }

    /// Opens an extension block like
    /// [`open_extension`](Self::open_extension), attaching `attrs` at open
    /// time and leaving the line's remaining bytes at the cursor.
    #[cfg(feature = "_incremental-seam")]
    pub(crate) fn open_extension_keep_rest_with_attrs(
        &mut self,
        kind: crate::extension::Name,
        attrs: Vec<(crate::extension::Name, crate::extension::AttrValue)>,
        state: Box<dyn std::any::Any + Send>,
    ) -> NodeId {
        self.parser.close_until_can_contain();
        // The block starts at its own first byte, not at the prefixes of
        // the containers it is in.
        let start = self.line_start_offset();
        let parent = self.parser.open.last().unwrap().id;
        let id = self
            .parser
            .arena
            .alloc_extension(kind, attrs, Span::empty(start));
        self.parser.arena.push_child(parent, id);
        self.parser.extension_frames.push(self.parser.open.len());
        self.parser.push_frame(
            id,
            OpenKind::Extension {
                index: self.extension,
                state: Some(state),
            },
            start,
            self.line_stop,
        );
        self.fired = true;
        self.fired_node = Some(id);
        id
    }
}

/// Whether the one-call renderer may scan a leaf block's inline content
/// rather than the parse making it tree nodes (decision 0089): nothing
/// claimed the leaf, its kind renders its children one after another,
/// and its text holds none of `tree_bytes`.
fn scans_leaf(
    arena: &crate::arena::Arena<'_>,
    prepared: &crate::prepared::Prepared,
    id: NodeId,
    tree_bytes: &crate::prepared::TreeBytes,
) -> bool {
    let kind_scans = match arena.kind(id) {
        Node::Paragraph | Node::Heading(_) => true,
        Node::Extension(ext) => prepared.scans_kind(&ext.kind),
        _ => false,
    };
    kind_scans
        && arena.extension_of(id).is_none()
        && arena
            .children(id)
            .iter()
            .all(|&child| match arena.kind(child) {
                Node::Text(text) => {
                    !tree_bytes.held_in(text.as_bytes()) && !tree_bytes.may_refer_in(text)
                }
                _ => false,
            })
}

impl<'a, 'ext> Parser<'a, 'ext> {
    fn new(src: &'a str, scratch: &mut Scratch) -> Self {
        let mut arena = Arena::from_storage(std::mem::take(&mut scratch.arena));
        // Bulk-reserve nodes by input size so the arena vector does not
        // grow (and memmove its contents) repeatedly mid-parse. READMEs
        // hold one node per 22 bytes and prose one per 38; at 60 bytes
        // a node (decision 0072), reserving one per 20 bytes covers
        // both without a regrowth for 3 bytes per source byte.
        arena.reserve(src.len() / 20 + 64);
        let root = arena.alloc(Node::Document, Span::new(0, src.len()));
        let mut open: Vec<Frame<'a>> = crate::session::reuse(std::mem::take(&mut scratch.open));
        open.push(Frame {
            id: root,
            containers: 0,
            kind: OpenKind::Document,
            start_line: 0,
            start_offset: 0,
            end_offset: 0,
        });
        let last_line_blank = std::mem::take(&mut scratch.last_line_blank);
        Parser {
            src,
            arena,
            open,
            line_number: 0,
            link_defs: HashMap::new(),
            defs: crate::session::reuse(std::mem::take(&mut scratch.defs)),
            #[cfg(feature = "_raw-def-labels")]
            raw_def_labels: Vec::new(),
            #[cfg(not(feature = "_raw-def-labels"))]
            raw_def_labels: (),
            last_line_blank,
            blank_open: None,
            loose_items: std::mem::take(&mut scratch.loose_items),
            definition_tail: None,
            line_is_src: true,
            nul_walk: std::cell::Cell::new((0, 0)),
            text_maps: std::mem::take(&mut scratch.text_maps),
            extensions: None,
            max_nesting: None,
            thematic_dead: std::cell::Cell::new((0, 0)),
            reference_code_span_memo: false,
            defer_inlines: false,
            #[cfg(all(
                feature = "native-gfm",
                not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
            ))]
            native_gfm: false,
            #[cfg(all(
                feature = "native-gfm",
                not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
            ))]
            tables: std::mem::take(&mut scratch.tables),
            extension_frames: std::mem::take(&mut scratch.extension_frames),
            problems: std::mem::take(&mut scratch.problems),
            line_consumed: false,
            extension_opens: 0,
            unmarked: 0,
            claim_prologue: true,
            #[cfg(feature = "_incremental-seam")]
            skip_local_link_defs: false,
            prepared: &crate::prepared::PLAIN,
        }
    }

    /// Sets the parse's registered extensions from `options`; options
    /// with none (as [`Parser::new`] starts) keep the plain path.
    fn extensions(mut self, options: &'ext crate::extension::Options) -> Self {
        if !options.is_empty() {
            self.extensions = Some(options.extensions());
            self.prepared = options.prepared();
        }
        self
    }

    /// Checks the document's beginning for a front matter prologue and
    /// records it as the root's first child when one claims it. The
    /// return value is the byte offset the line loop starts at, zero
    /// when nothing claimed a prologue.
    fn claim_front_matter(&mut self) -> usize {
        if !self.claim_prologue {
            return 0;
        }
        let Some(extensions) = self.extensions else {
            return 0;
        };
        for extension in extensions {
            let Some(delimiter) = extension.front_matter_delimiter() else {
                continue;
            };
            if let Some(end) = split_off_front_matter(self.src, delimiter) {
                let raw = &self.src[..end];
                // The byte order mark, when one preceded the opener,
                // is not part of the prologue's own text.
                let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
                let node = self.arena.alloc_extension(
                    crate::extension::Name::from_static("front_matter"),
                    vec![(
                        crate::extension::Name::from_static("source"),
                        crate::extension::AttrValue::Str(raw.to_owned()),
                    )],
                    crate::span::Span::new(0, end),
                );
                self.arena.insert_child(self.open[0].id, 0, node);
                return end;
            }
        }
        0
    }

    /// Runs the whole block parse and returns the arena, root, defs and
    /// the problems the parse noticed.
    fn run(
        mut self,
        scratch: &mut Scratch,
        options: Option<&crate::extension::Options>,
    ) -> BlockRunOutput<'a> {
        let bytes = self.src.as_bytes();
        // A registered front matter delimiter claims a prologue before
        // any line is parsed; the rest parses as if the prologue were
        // not part of the source, while spans keep their real offsets.
        let mut line_start = self.claim_front_matter();
        // A document's leading byte order mark is not content: the
        // reference skips one before the first line, so a heading or a
        // list on that line still starts there. A fragment never starts
        // a document, and a prologue claimed it already.
        if line_start == 0 && self.claim_prologue && self.src.starts_with('\u{feff}') {
            line_start = '\u{feff}'.len_utf8();
        }
        while line_start < bytes.len() {
            // Lines end at `\n`, at `\r\n`, or at a bare `\r`, as in the
            // reference implementation; the carriage return itself is
            // never part of the line's content.
            // One search finds the line's end and any NUL before it.
            let mut has_nul = false;
            let mut line_end = crate::scan::find_line_end(bytes, line_start);
            while bytes.get(line_end) == Some(&0) {
                has_nul = true;
                line_end = crate::scan::find_any(bytes, line_end + 1, *b"\n\r");
            }
            let has_newline = line_end < bytes.len();
            let mut next_start = line_end;
            if has_newline {
                next_start += 1;
                if bytes[line_end] == b'\r' && bytes.get(next_start) == Some(&b'\n') {
                    next_start += 1;
                }
            }
            let line = &bytes[line_start..line_end];
            self.line_number += 1;
            let line_stop = line_start + line.len();
            // NUL bytes become U+FFFD replacement characters before any
            // processing, as the reference implementation does when it
            // reads a line. The replaced line is no longer a slice of the
            // source, so the parser must not borrow source bytes for it.
            let replaced;
            let line: &[u8] = if has_nul {
                self.nul_walk.set((0, 0));
                let mut out = Vec::with_capacity(line.len() + 16);
                let mut run_start = 0usize;
                for (i, &b) in line.iter().enumerate() {
                    if b == 0 {
                        out.extend_from_slice(&line[run_start..i]);
                        out.extend_from_slice(&[0xEF, 0xBF, 0xBD]);
                        run_start = i + 1;
                    }
                }
                out.extend_from_slice(&line[run_start..]);
                replaced = out;
                &replaced
            } else {
                line
            };
            self.line_is_src = !has_nul;
            self.process_line(line, line_start, line_stop, next_start);
            line_start = next_start;
        }
        while self.open.len() > 1 {
            self.close_last(None);
        }
        let root = self.open[0].id;
        let prepared = self.prepared;
        match (self.defer_inlines, self.extensions, &prepared.scan) {
            (true, None, _) => {
                // The leaves' inline content parses as it renders, with
                // the budget and memo rule a parse here would have set.
                scratch.inline.begin_parse(self.src.len());
                scratch.inline.reference_memo = self.reference_code_span_memo;
            }
            (true, Some(_), Some(tree_bytes)) if prepared.scans_every_leaf => {
                // No byte sends a leaf through the tree, so each leaf
                // parses as it renders, as with no extensions, unless a
                // hook built one the scan cannot read (decision 0097).
                scratch.inline.begin_parse(self.src.len());
                scratch.inline.reference_memo = self.reference_code_span_memo;
                self.defer_every_leaf(root, scratch, tree_bytes);
            }
            (true, Some(_), Some(tree_bytes)) => {
                // The leaves that need the tree parse here; the others
                // parse as they render, against what is left of the
                // budget (decision 0089).
                self.parse_all_inlines(root, scratch, Some(tree_bytes), 0);
            }
            _ => self.parse_all_inlines(root, scratch, None, 0),
        }
        if let Some(options) = options.filter(|options| !options.is_empty()) {
            // A pass that links from the scan meets the scanned leaves in
            // the scan, not in the tree, which it reads all of without the
            // marked leaves (decision 0092). When the marked-leaf proof is
            // absent (unvouched marks or an earlier pass mutated the tree),
            // materialize the remaining deferred leaves in place before the
            // linker runs instead of restarting the parse and replaying
            // earlier callbacks.
            let mut scanned = self.defer_inlines && scratch.defers_any();
            let linkers = &self.prepared.linkers;
            let pre_post_nodes = self.arena.len();
            let mut marked_valid = scratch.marks_vouched;
            let writes = self.arena.writes();
            for (index, ext) in options.extensions().iter().enumerate() {
                marked_valid &= self.arena.writes() == writes;
                if scanned && (!marked_valid || linkers.len() > 1) && linkers.contains(&index) {
                    self.parse_all_inlines(root, scratch, None, pre_post_nodes);
                    scanned = false;
                    marked_valid = false;
                }
                let marked = marked_valid.then_some(scratch.marked.as_slice());
                ext.post_process(&mut crate::extension::TreeCtx {
                    arena: &mut self.arena,
                    root,
                    source: self.src,
                    options,
                    problems: &mut self.problems,
                    marked,
                });
            }
            sort_problems(&mut self.problems);
        }
        // The working vectors go back to the scratch storage, emptied,
        // for the next parse; the tree's own storage leaves with the
        // document.
        self.open.clear();
        scratch.open = crate::session::reuse(self.open);
        self.last_line_blank.clear();
        scratch.last_line_blank = self.last_line_blank;
        self.loose_items.clear();
        scratch.loose_items = self.loose_items;
        self.text_maps.reset();
        scratch.text_maps = self.text_maps;
        self.extension_frames.clear();
        scratch.extension_frames = self.extension_frames;
        #[cfg(all(
            feature = "native-gfm",
            not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
        ))]
        {
            scratch.tables = self.tables;
        }
        (
            self.arena,
            root,
            self.link_defs,
            self.problems,
            self.defs,
            self.raw_def_labels,
        )
    }

    /// Runs ONLY Phase-1 block parsing (no Phase-2 inline work, no
    /// `post_process`), optionally stopping early at the first sync
    /// boundary in `sync_boundaries` where the parser reaches a proven
    /// neutral state.
    #[cfg(feature = "_incremental-seam")]
    fn run_blocks_only(
        mut self,
        scratch: &mut Scratch,
        sync_boundaries: &[(usize, usize)],
        reaches_back: bool,
    ) -> (FragmentBlocks<'a>, Option<usize>) {
        let bytes = self.src.as_bytes();
        let mut line_start = self.claim_front_matter();
        if line_start == 0 && self.claim_prologue && self.src.starts_with('\u{feff}') {
            line_start = '\u{feff}'.len_utf8();
        }
        let mut next_sync = 0usize;
        let mut synced: Option<(usize, usize)> = None;
        while line_start < bytes.len() {
            while next_sync < sync_boundaries.len() && sync_boundaries[next_sync].0 < line_start {
                next_sync += 1;
            }
            if next_sync < sync_boundaries.len() && sync_boundaries[next_sync].0 == line_start {
                if self.is_neutral_sync_state(bytes, line_start, reaches_back) {
                    synced = Some(sync_boundaries[next_sync]);
                    break;
                }
                next_sync += 1;
            }
            let mut has_nul = false;
            let mut line_end = crate::scan::find_line_end(bytes, line_start);
            while bytes.get(line_end) == Some(&0) {
                has_nul = true;
                line_end = crate::scan::find_any(bytes, line_end + 1, *b"\n\r");
            }
            let has_newline = line_end < bytes.len();
            let mut next_start = line_end;
            if has_newline {
                next_start += 1;
                if bytes[line_end] == b'\r' && bytes.get(next_start) == Some(&b'\n') {
                    next_start += 1;
                }
            }
            let line = &bytes[line_start..line_end];
            self.line_number += 1;
            let line_stop = line_start + line.len();
            let replaced;
            let line: &[u8] = if has_nul {
                self.nul_walk.set((0, 0));
                let mut out = Vec::with_capacity(line.len() + 16);
                let mut run_start = 0usize;
                for (i, &b) in line.iter().enumerate() {
                    if b == 0 {
                        out.extend_from_slice(&line[run_start..i]);
                        out.extend_from_slice(&[0xEF, 0xBF, 0xBD]);
                        run_start = i + 1;
                    }
                }
                out.extend_from_slice(&line[run_start..]);
                replaced = out;
                &replaced
            } else {
                line
            };
            self.line_is_src = !has_nul;
            self.process_line(line, line_start, line_stop, next_start);
            line_start = next_start;
        }
        // Also check a sync boundary sitting directly at `bytes.len()` so
        // progressive streaming fallback can synchronize at the end of a chunk
        // without copying subsequent leaves.
        if synced.is_none() {
            while next_sync < sync_boundaries.len() && sync_boundaries[next_sync].0 < line_start {
                next_sync += 1;
            }
            if next_sync < sync_boundaries.len()
                && sync_boundaries[next_sync].0 == line_start
                && self.is_neutral_sync_state(bytes, line_start, reaches_back)
            {
                synced = Some(sync_boundaries[next_sync]);
            }
        }
        let last_block_unclosed = self.open.len() > 1;
        let has_open_definition_tail = self.definition_tail.is_some();
        while self.open.len() > 1 {
            self.close_last(None);
        }
        let root = self.open[0].id;
        let effective_len = synced.map_or(self.src.len(), |(off, _)| off);
        if synced.is_some() {
            self.arena.set_span(root, Span::new(0, effective_len));
        }
        let last_block_span_end = self
            .arena
            .children(root)
            .last()
            .map_or(0, |&id| self.arena.span(id).end);
        let block_problems: Vec<(usize, crate::problems::Problem)> = self
            .problems
            .drain(..)
            .map(|problem| {
                let kids = self.arena.children(root);
                let idx = if kids.is_empty() {
                    0
                } else {
                    kids.iter()
                        .position(|&id| {
                            let sp = self.arena.span(id);
                            problem.span.start >= sp.start && problem.span.end <= sp.end
                        })
                        .or_else(|| {
                            kids.iter()
                                .rposition(|&id| self.arena.span(id).start <= problem.span.start)
                        })
                        .unwrap_or(0)
                };
                (idx, problem)
            })
            .collect();
        self.open.clear();
        scratch.open = crate::session::reuse(self.open);
        self.last_line_blank.clear();
        scratch.last_line_blank = self.last_line_blank;
        self.loose_items.clear();
        scratch.loose_items = self.loose_items;
        self.extension_frames.clear();
        scratch.extension_frames = self.extension_frames;
        scratch.problems = self.problems;
        #[cfg(all(
            feature = "native-gfm",
            not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
        ))]
        {
            scratch.tables = self.tables;
        }
        #[cfg(feature = "_raw-def-labels")]
        let raw_def_labels = self.raw_def_labels;
        #[cfg(not(feature = "_raw-def-labels"))]
        let raw_def_labels = Vec::new();
        (
            FragmentBlocks {
                arena: self.arena,
                root,
                defs: self.defs,
                raw_def_labels,
                block_problems,
                last_block_unclosed,
                last_block_span_end,
                has_open_definition_tail,
                source: &self.src[..effective_len],
                text_maps: self.text_maps,
                reference_code_span_memo: self.reference_code_span_memo,
            },
            synced.map(|(_, page_idx)| page_idx),
        )
    }

    #[cfg(feature = "_incremental-seam")]
    fn is_neutral_sync_state(&self, bytes: &[u8], boundary: usize, reaches_back: bool) -> bool {
        if self.open.len() != 1 || self.definition_tail.is_some() {
            return false;
        }
        if !ends_with_blank_line_bytes(&bytes[..boundary]) {
            return false;
        }
        if let Some(last_def) = self.defs.last() {
            if last_def.span.end > boundary {
                return false;
            }
        }
        let root = self.open[0].id;
        if let Some(&last_id) = self.arena.children(root).last() {
            if self.arena.span(last_id).end >= boundary {
                return false;
            }
            let kind = self.arena.kind(last_id);
            let tail_continues = match kind {
                Node::List(_) => true,
                Node::CodeBlock(data) => !data.fenced,
                Node::Extension(ext) => ext.kind != "front_matter" && ext.kind != "table",
                _ => false,
            };
            if tail_continues || (reaches_back && matches!(kind, Node::Paragraph)) {
                return false;
            }
        }
        true
    }

    /// Processes one line against the open block stack. `next_line_start`
    /// is the offset just past the line's ending, for anchors that map
    /// the buffer's joining newlines back to the line's ending bytes.
    fn process_line(
        &mut self,
        line: &[u8],
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) {
        let mut cursor = Cursor::new(line);
        self.extension_opens = 0;
        self.thematic_dead.set((0, 0));

        if self.top_line(&mut cursor, line_offset, line_stop, next_line_start) {
            return;
        }

        // Phase A: match the open containers. Nothing closes yet.
        match self.walk(&mut cursor, line_stop) {
            WalkResult::FenceClosed => return,
            WalkResult::ClosedAt(depth) => {
                // A closing fence consumed the line; the block closes and
                // nothing else happens to the line. The hook's block ends
                // at this line's char end, its own last content, so it does
                // not end blank, as a fenced code block does not: the lines
                // a hook took whole counted as blank.
                self.open[depth].end_offset = line_stop;
                self.set_last_line_blank(self.open[depth].id, false);
                self.close_from(depth);
                return;
            }
            WalkResult::FailedAt(depth) => {
                // A lazy continuation: the deepest open block is a paragraph,
                // the line is not blank, and no block start interrupts it.
                // The failed containers stay open.
                if self.deepest_is_paragraph()
                    && !cursor.blank_from_here()
                    && !self.block_start_matches(&cursor, depth)
                    && !self.extension_block_start_looks(
                        &cursor,
                        depth.checked_sub(1).map(|d| self.open[d].id),
                        depth,
                    )
                {
                    // A lazy line is paragraph continuation text, so its
                    // leading whitespace goes as any continuation line's
                    // does (decision 0066; cmark 0.31.2 keeps it).
                    self.append_paragraph_rest(
                        &mut cursor,
                        line_offset,
                        line_stop,
                        next_line_start,
                    );
                    self.set_frame_end(line_stop);
                    return;
                }
                self.close_from(depth);
            }
            WalkResult::Matched => {
                // Most lines are text for the paragraph that is open
                // or for a new one, and need none of what follows.
                if self.take_text_line(&mut cursor, line_offset, line_stop, next_line_start) {
                    return;
                }
            }
        }

        // Phase B: open the new blocks the line starts.
        let opened = self.open_new_blocks(&mut cursor, line_offset, line_stop);

        // Phase C: add the remaining line to the open leaf block.
        let added = self.add_text(&mut cursor, line_offset, line_stop, next_line_start);

        // The node the last-line-blank flag lands on: the block that received
        // the line's text, or the last block this line opened.
        let target = match added {
            Some(id) => id,
            None => opened.unwrap_or_else(|| self.open.last().unwrap().id),
        };
        // A line a hook consumed leaves the parse at the line's end, and the
        // reference's flag pass reads that residual position as blank, so
        // extension blocks that take whole lines count as ending blank.
        let blank = cursor.blank_from_here();
        self.update_last_line_blank(target, blank);
        self.track_definitions(blank);
    }

    /// Takes a line the short way when the document holds nothing open
    /// or only one block: a blank line with nothing open but a
    /// paragraph (see [`blank_top_line`](Self::blank_top_line)), or a
    /// line inside a fenced code block (see
    /// [`fenced_code_line`](Self::fenced_code_line)) or an HTML block
    /// (see [`html_block_line`](Self::html_block_line)). The open
    /// block's kind is read once for the three. Returns true when it
    /// took the line; false, with nothing done, otherwise.
    fn top_line(
        &mut self,
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) -> bool {
        let frame = match self.open.as_slice() {
            [_] => return self.blank_top_line(cursor),
            [_, frame] => frame,
            _ => return false,
        };
        let id = frame.id;
        match frame.kind {
            OpenKind::Paragraph { .. } => self.blank_top_line(cursor),
            OpenKind::CodeBlock {
                fenced: true,
                fence_char,
                fence_len,
                fence_offset,
                ..
            } => {
                let fence = (fence_char, fence_len, fence_offset);
                self.fenced_code_line(id, fence, cursor, line_offset, line_stop, next_line_start);
                true
            }
            OpenKind::HtmlBlock { kind, .. } => {
                self.html_block_line(id, kind, cursor, line_offset, line_stop)
            }
            _ => false,
        }
    }

    /// Takes a blank line the short way when the document holds no open
    /// block but a paragraph: the walk would match the document, fail
    /// the paragraph, which no blank line continues, and close it; then
    /// nothing opens, no text is added, and the document is the block
    /// the line lands on. This does the same and returns true. It
    /// returns false, with nothing done, for a line that is not blank.
    #[inline]
    fn blank_top_line(&mut self, cursor: &Cursor<'_>) -> bool {
        if !cursor.blank_from_here() {
            return false;
        }
        self.close_from(1);
        let id = self.open[0].id;
        self.update_last_line_blank(id, true);
        self.track_definitions(true);
        true
    }

    /// Takes a line inside block `id`, a fenced code block with the
    /// `fence` character, length, and indentation that sits in the
    /// document itself, the short way: the walk would match the
    /// document, then either close the block at a closing fence or
    /// strip the fence's indentation, and the line would go to the
    /// block whole. This does the same.
    fn fenced_code_line(
        &mut self,
        id: NodeId,
        (fence_char, fence_len, fence_offset): (u8, usize, usize),
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) {
        if leaf::fence_close(cursor, fence_char, fence_len) {
            self.close_last(Some(line_stop));
            return;
        }
        cursor.skip_up_to_cols(fence_offset);
        self.append_code_rest(id, cursor, line_offset, line_stop, next_line_start);
        // As the general path ends a line: the block received it.
        let blank = cursor.blank_from_here();
        self.update_last_line_blank(id, blank);
        self.track_definitions(blank);
    }

    /// Takes a line inside block `id`, an HTML block of `kind` that
    /// sits in the document itself, the short way: the walk would match
    /// the document and the block, which no line interrupts, and the
    /// line would go to the block whole, closing it when it holds the
    /// end the kind waits for. This does the same and returns true. It
    /// returns false, with nothing done, for a blank line that ends a
    /// block of kind 6 or 7, which the general path closes.
    fn html_block_line(
        &mut self,
        id: NodeId,
        kind: u8,
        cursor: &Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
    ) -> bool {
        let blank = cursor.blank_from_here();
        if kind >= 6 && blank {
            return false;
        }
        self.append_html_rest(id, cursor, line_offset);
        self.set_frame_end(line_stop);
        if leaf::html_block_end(kind, &cursor.line()[cursor.pos()..]) {
            self.close_last(Some(line_stop));
        }
        // As the general path ends a line: the block received it.
        self.update_last_line_blank(id, blank);
        self.track_definitions(blank);
        true
    }

    /// Takes a line of plain paragraph text the short way, when every
    /// open block matched it: text for the open paragraph, or the first
    /// line of a new one in a container that holds blocks. The line's
    /// first byte past its indentation rules every block start out (as
    /// does an indentation of four columns, inside a paragraph), so the
    /// phases after the walk would only add the line as text, flag the
    /// paragraph as not ending blank and clear its ancestors' flags;
    /// this does the same and returns true. It returns false, with
    /// nothing done, for any other line.
    fn take_text_line(
        &mut self,
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) -> bool {
        let (pos, col) = cursor.find_nonspace();
        let Some(&first) = cursor.line().get(pos) else {
            return false;
        };
        // An extension's block start may act on the line at any
        // indentation, so its bytes rule the short way out first.
        if self.prepared.start_bytes[usize::from(first)] != 0 {
            return false;
        }
        #[cfg(all(
            feature = "native-gfm",
            not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
        ))]
        if self.native_gfm {
            match self.open.last().unwrap().kind {
                OpenKind::Paragraph { visited: false, .. }
                    if matches!(first, b'|' | b':' | b'-' | 0x0b | 0x0c) =>
                {
                    return false;
                }
                OpenKind::Item { .. } if first == b'[' => return false,
                _ => {}
            }
        }
        let indent = col - cursor.col();
        match self.open.last().unwrap().kind {
            OpenKind::Paragraph { .. } => {
                if indent < 4 && may_start_block(first) {
                    return false;
                }
                self.append_paragraph_rest(cursor, line_offset, line_stop, next_line_start);
            }
            OpenKind::Document | OpenKind::BlockQuote | OpenKind::Item { .. } => {
                if indent >= 4 || may_start_block(first) {
                    return false;
                }
                cursor.skip_to_content();
                self.open_paragraph(cursor, line_offset, line_stop, next_line_start);
            }
            _ => return false,
        }
        // An open paragraph's own flag is never set, so only a flagged
        // ancestor leaves anything to clear.
        if self.blank_open.is_some() {
            self.update_last_line_blank(self.open.last().unwrap().id, false);
        }
        self.track_definitions(false);
        true
    }

    /// Matches the open containers against the line, consuming their prefix
    /// but closing nothing. Returns the depth of the first frame that fails
    /// to match, or [`WalkResult::FenceClosed`] when a fenced block's closing
    /// fence ends the line's processing.
    fn walk(&mut self, cursor: &mut Cursor<'_>, line_stop: usize) -> WalkResult {
        #[cfg(feature = "_deferred-close")]
        type DeferredClose = (usize, fn(&mut dyn std::any::Any));

        #[cfg(feature = "_deferred-close")]
        #[cold]
        #[inline(never)]
        fn fire_pending(
            open: &mut [Frame<'_>],
            cursor: &mut Cursor<'_>,
            pending: DeferredClose,
        ) -> WalkResult {
            let (d, on_close) = pending;
            if let OpenKind::Extension {
                state: Some(inner), ..
            } = &mut open[d].kind
            {
                on_close(inner.as_mut());
            }
            cursor.bump_all();
            WalkResult::ClosedAt(d)
        }

        self.unmarked = 0;
        #[cfg(feature = "_deferred-close")]
        let mut pending_close: Option<DeferredClose> = None;
        let mut failed_at: Option<usize> = None;
        for depth in 0..self.open.len() {
            // Extension frames need mutable access to their state, so
            // they are matched before the shared-borrow match below.
            if let OpenKind::Extension { index, state } = &mut self.open[depth].kind {
                let (pos, _) = cursor.find_nonspace();
                let line = &cursor.line()[pos..];
                let column = cursor.col();
                let extension = &self.extensions.unwrap()[*index];
                let mut inner = state.take();
                let state_ref: Option<&mut dyn std::any::Any> =
                    inner.as_deref_mut().map(|s| s as _);
                #[cfg(feature = "_deferred-close")]
                let mut defer_close = None;
                let mut ctx = crate::extension::BlockContinueCtx {
                    line,
                    state: state_ref,
                    cursor,
                    #[cfg(feature = "_deferred-close")]
                    defer_close: &mut defer_close,
                };
                let outcome = extension.try_continue(&mut ctx);
                *state = inner;
                match outcome {
                    crate::extension::ContinueOutcome::Continue => {
                        #[cfg(feature = "_deferred-close")]
                        if let Some(on_close) = defer_close {
                            pending_close = Some((depth, on_close));
                        } else if cursor.col() != column && cursor.rest_len() == 0 {
                            pending_close = None;
                        }
                        // The hook consumed its prefix, and any extra
                        // columns it declared, through the context's
                        // cursor. Blank lines reach the hook here too:
                        // unlike the built-in containers, a hook decides
                        // on the whole line.
                        if cursor.col() == column && extension.contains_blocks() {
                            self.unmarked += 1;
                        }
                    }
                    crate::extension::ContinueOutcome::Close => {
                        failed_at = Some(depth);
                        break;
                    }
                    crate::extension::ContinueOutcome::CloseAndConsume => {
                        // A closing fence: the line is the block's own,
                        // so it is consumed whole and starts nothing.
                        cursor.bump_all();
                        return WalkResult::ClosedAt(depth);
                    }
                }
                continue;
            }
            #[cfg(all(
                feature = "native-gfm",
                not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
            ))]
            if self.native_gfm && matches!(self.open[depth].kind, OpenKind::NativeTable { .. }) {
                if self.continue_native_table(depth, cursor) {
                    continue;
                }
                failed_at = Some(depth);
                break;
            }
            if let OpenKind::List { blank_line, .. } = &mut self.open[depth].kind {
                // The reference's guard against blank lines in deeply
                // nested lists. When the previous line also reached this
                // list blank, every block below it matched that line, and
                // nothing is left of this one: each matches it the same
                // way again (an item that began blank already closed),
                // consumes nothing and extends no span, so the walk stops
                // here. An extension block below sees every line, so it
                // keeps the full walk.
                if cursor.blank_from_here() {
                    let repeat = *blank_line && cursor.at_end();
                    *blank_line = true;
                    if repeat && self.extension_frames.last().is_none_or(|&at| at < depth) {
                        return WalkResult::Matched;
                    }
                } else {
                    *blank_line = false;
                }
                continue;
            }
            // Whether this frame's match consumed part of the line as its
            // own: if it did, the line extends the frame's span.
            let mut extends = false;
            let matched = match &self.open[depth].kind {
                OpenKind::Document | OpenKind::Heading => true,
                // Lists were handled above, with mutable access to their
                // blank-line mark.
                OpenKind::List { .. } => unreachable!("handled above"),
                OpenKind::BlockQuote => {
                    let (pos, col) = cursor.find_nonspace();
                    if col - cursor.col() > 3 {
                        false
                    } else if cursor.line().get(pos) == Some(&b'>') {
                        cursor.set_pos_col(pos, col);
                        cursor.bump();
                        if matches!(cursor.peek(), Some(b' ') | Some(b'\t')) {
                            cursor.advance_cols(1);
                        }
                        extends = true;
                        true
                    } else {
                        false
                    }
                }
                OpenKind::Item {
                    content_offset,
                    held,
                } => {
                    if cursor.blank_from_here() {
                        let id = self.open[depth].id;
                        if !*held && self.arena.children(id).is_empty() {
                            // A list item that began blank cannot continue
                            // across a blank line.
                            false
                        } else {
                            // The item's indent comes off a whitespace-only
                            // line as off any other, and what lies past it
                            // stays for the block inside: a code block keeps
                            // it, as in cmark and the specification's
                            // list-item rule.
                            let (_, col) = cursor.find_nonspace();
                            if col >= cursor.col() + *content_offset {
                                cursor.advance_cols(*content_offset);
                            } else {
                                cursor.skip_to_content();
                            }
                            true
                        }
                    } else {
                        let (_, col) = cursor.find_nonspace();
                        if col >= cursor.col() + *content_offset {
                            cursor.advance_cols(*content_offset);
                            extends = true;
                            true
                        } else {
                            false
                        }
                    }
                }
                OpenKind::Paragraph { .. } => !cursor.blank_from_here(),
                OpenKind::CodeBlock { fenced: false, .. } => {
                    let (_, col) = cursor.find_nonspace();
                    if col - cursor.col() >= 4 {
                        cursor.advance_cols(4);
                        extends = true;
                        true
                    } else if cursor.blank_from_here() {
                        cursor.skip_to_content();
                        true
                    } else {
                        false
                    }
                }
                OpenKind::CodeBlock {
                    fenced: true,
                    fence_char,
                    fence_len,
                    fence_offset,
                    ..
                } => {
                    let (ch, len, offset) = (*fence_char, *fence_len, *fence_offset);
                    if leaf::fence_close(cursor, ch, len) {
                        self.close_last(Some(line_stop));
                        return WalkResult::FenceClosed;
                    }
                    cursor.skip_up_to_cols(offset);
                    true
                }
                OpenKind::HtmlBlock { kind, .. } => {
                    // Kinds 6 and 7 end at a blank line; kinds 1 to 5 accept
                    // blank lines as content.
                    if *kind >= 6 {
                        !cursor.blank_from_here()
                    } else {
                        true
                    }
                }
                // Extension frames were handled above, with mutable
                // access to their state.
                OpenKind::Extension { .. } => unreachable!("handled above"),
                #[cfg(all(
                    feature = "native-gfm",
                    not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
                ))]
                OpenKind::NativeTable { .. } => unreachable!("handled above"),
            };
            if !matched {
                failed_at = Some(depth);
                break;
            }
            #[cfg(feature = "_deferred-close")]
            if matches!(
                self.open[depth].kind,
                OpenKind::CodeBlock { .. } | OpenKind::HtmlBlock { .. }
            ) {
                // A continuing literal leaf consumes this line as literal
                // content, so an enclosing container's deferred close does
                // not fire.
                pending_close = None;
            }
            if extends {
                self.open[depth].end_offset = line_stop;
            }
        }
        #[cfg(feature = "_deferred-close")]
        if let Some(p) = pending_close {
            return fire_pending(&mut self.open, cursor, p);
        }
        match failed_at {
            Some(depth) => WalkResult::FailedAt(depth),
            None => WalkResult::Matched,
        }
    }

    /// Whether the deepest open block is a paragraph.
    fn deepest_is_paragraph(&self) -> bool {
        matches!(self.open.last().unwrap().kind, OpenKind::Paragraph { .. })
    }

    /// Whether a registered extension would start a block on this line
    /// against the container the line still matches; the lazy
    /// continuation check consults it after the built-in starts. The
    /// container is the parent of the first block that failed to
    /// continue — the same container the block-start phase would see
    /// once the failed blocks close — so the hook's answer matches
    /// what its `try_start` will do.
    fn extension_block_start_looks(
        &self,
        cursor: &Cursor<'_>,
        container: Option<NodeId>,
        frames: usize,
    ) -> bool {
        let Some(extensions) = self.extensions else {
            return false;
        };
        let Some(container) = container else {
            return false;
        };
        let (pos, _) = cursor.find_nonspace();
        if pos >= cursor.line().len() {
            return false;
        }
        let line = &cursor.line()[pos..];
        let (_, nonspace_col) = cursor.find_nonspace();
        let ctx = crate::extension::LookCtx {
            line,
            indented: nonspace_col - cursor.col() >= 4,
            column: nonspace_col,
            arena: &self.arena,
            container,
        };
        // At the nesting limit a block-holding extension would open
        // nothing, so it does not interrupt the lazy continuation.
        let container_fits = self.unmarked < UNMARKED_CONTAINERS && self.may_open_container(frames);
        extensions
            .iter()
            .filter(|extension| container_fits || !extension.contains_blocks())
            .any(|extension| extension.block_start_looks(&ctx))
    }

    /// The source offset of the current line's byte `at`, for a line
    /// that starts at `line_offset`.
    #[inline]
    fn source_at(&self, line_offset: usize, at: usize) -> usize {
        if self.line_is_src {
            line_offset + at
        } else {
            self.source_past_nuls(line_offset, at)
        }
    }

    /// [`source_at`](Self::source_at) on a line with NUL bytes. The
    /// parser replaced each with the three bytes of U+FFFD, and a prefix
    /// an extension consumed can hold one, so the position is walked back
    /// through the expansions, from where the last answer on the line
    /// left off.
    #[cold]
    fn source_past_nuls(&self, line_offset: usize, at: usize) -> usize {
        let src = self.src.as_bytes();
        let (mut replaced, mut passed) = self.nul_walk.get();
        if replaced > at {
            (replaced, passed) = (0, 0);
        }
        while replaced < at && line_offset + passed < src.len() {
            replaced += if src[line_offset + passed] == 0 { 3 } else { 1 };
            passed += 1;
        }
        self.nul_walk.set((replaced, passed));
        line_offset + passed
    }

    /// Whether the deepest open frame is an extension block that holds
    /// other blocks; such a frame is a container for the parser, like a
    /// block quote or a list item.
    fn deepest_extension_contains_blocks(&self) -> bool {
        let Some(extensions) = self.extensions else {
            return false;
        };
        match &self.open.last().unwrap().kind {
            OpenKind::Extension { index, .. } => extensions[*index].contains_blocks(),
            _ => false,
        }
    }

    /// Whether the deepest open block is a leaf that takes no new children.
    fn deepest_is_code_or_html(&self) -> bool {
        matches!(
            self.open.last().unwrap().kind,
            OpenKind::CodeBlock { .. } | OpenKind::HtmlBlock { .. }
        )
    }

    /// Whether any new block start matches the line at the cursor; used for
    /// the lazy continuation check. Setext headings are excluded because they
    /// need an open paragraph in the matched chain, indented code blocks are
    /// excluded because they cannot break a lazy continuation, and HTML kind
    /// 7 is excluded because it cannot interrupt a paragraph.
    fn block_start_matches(&self, cursor: &Cursor<'_>, frames: usize) -> bool {
        let (pos, col) = cursor.find_nonspace();
        if pos >= cursor.line().len() {
            return false;
        }
        if col - cursor.col() >= 4 || !may_start_block(cursor.line()[pos]) {
            return false;
        }
        let container_fits = self.may_open_container(frames);
        let mut at = cursor.clone();
        at.set_pos_col(pos, col);
        (container_fits && at.peek() == Some(b'>'))
            || leaf::atx_heading(&at).is_some()
            || leaf::fence_start(&at).is_some()
            || leaf::html_block_start(&at, false).is_some()
            || leaf::thematic_break(&at, &self.thematic_dead)
            || (container_fits && self.item_start(&at, false).is_some())
    }

    /// Whether `kind` counts toward `max_nesting`: block quotes, list
    /// items and extension blocks that hold blocks. Lists themselves do
    /// not count; their items do.
    fn is_container(&self, kind: &OpenKind<'_>) -> bool {
        match kind {
            OpenKind::BlockQuote | OpenKind::Item { .. } => true,
            OpenKind::Extension { index, .. } => self
                .extensions
                .is_some_and(|extensions| extensions[*index].contains_blocks()),
            _ => false,
        }
    }

    /// Pushes an open block frame onto the stack, keeping each frame's
    /// cumulative container count up to date so `containers_in` runs in
    /// constant time for any stack prefix.
    fn push_frame(
        &mut self,
        id: NodeId,
        kind: OpenKind<'a>,
        start_offset: usize,
        end_offset: usize,
    ) {
        let prev = self.open.last().map_or(0, |frame| frame.containers);
        let containers = prev + u32::from(self.is_container(&kind));
        self.open.push(Frame {
            id,
            containers,
            kind,
            start_line: self.line_number,
            start_offset,
            end_offset,
        });
    }

    /// The containers among the first `frames` open frames: block
    /// quotes, list items and extension blocks that hold blocks. Lists
    /// themselves do not count; their items do.
    fn containers_in(&self, frames: usize) -> usize {
        frames
            .checked_sub(1)
            .map_or(0, |last| self.open[last].containers as usize)
    }

    /// Whether a new container may open under the first `frames` open
    /// frames without passing the nesting limit.
    fn may_open_container(&self, frames: usize) -> bool {
        self.max_nesting
            .is_none_or(|limit| self.containers_in(frames) < limit)
    }

    /// Opens every new block the line starts, consuming their prefixes.
    /// Returns the id of the last block opened, if any.
    fn open_new_blocks(
        &mut self,
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
    ) -> Option<NodeId> {
        let mut opened: Option<NodeId> = None;
        // A line can continue an open paragraph lazily until something new
        // opens.
        let mut maybe_lazy = self.deepest_is_paragraph();
        'line: loop {
            if self.deepest_is_code_or_html() {
                break;
            }
            // The scanners work on a view positioned at the first non-space
            // byte; the real cursor only moves inside the branch that fires,
            // the way the reference implementation advances its offset.
            let (pos, col) = cursor.find_nonspace();
            if pos >= cursor.line().len() {
                break;
            }
            let indent = col - cursor.col();
            // Four or more columns of indentation form indented code, or
            // go on with a paragraph, and start nothing else. Most other
            // lines are text: every remaining built-in block start
            // begins with one of a few bytes, so one look at the line's
            // first byte sends a text line past all of the scanners
            // below.
            'starts: {
                if indent >= 4 || !may_start_block(cursor.line()[pos]) {
                    break 'starts;
                }
                let scan_is_para = self.deepest_is_paragraph();
                let mut at = cursor.clone();
                at.set_pos_col(pos, col);

                // Block quote.
                if at.peek() == Some(b'>') && self.may_open_container(self.open.len()) {
                    self.close_until_can_contain();
                    let id = self.open_block_quote(self.source_at(line_offset, pos), line_stop);
                    cursor.set_pos_col(pos, col);
                    cursor.bump();
                    if matches!(cursor.peek(), Some(b' ') | Some(b'\t')) {
                        cursor.advance_cols(1);
                    }
                    opened = Some(id);
                    maybe_lazy = false;
                    continue 'line;
                }

                // ATX heading.
                if let Some((level, content_pos, content_len)) = leaf::atx_heading(&at) {
                    self.close_until_can_contain();
                    let id = self.open_atx_heading(
                        level,
                        &cursor.line()[content_pos..content_pos + content_len],
                        content_pos,
                        line_offset,
                        self.source_at(line_offset, pos),
                        line_stop,
                    );
                    self.raise_ancestor_ends(line_stop);
                    cursor.bump_all();
                    return Some(id);
                }

                // Fenced code. The info string stays on the line; it becomes the
                // literal's first line and is extracted when the block closes.
                if let Some(fence) = leaf::fence_start(&at) {
                    self.close_until_can_contain();
                    let id =
                        self.open_fenced_code(&fence, indent, self.source_at(line_offset, pos));
                    cursor.set_pos_col(pos, col);
                    cursor.bump_n(fence.len);
                    return Some(id);
                }

                // HTML block. Kind 7 cannot interrupt a paragraph, the one
                // this line might continue lazily included. The tag is part
                // of the text, so the cursor stays where it is.
                if let Some(start) = leaf::html_block_start(&at, !scan_is_para) {
                    self.close_until_can_contain();
                    let id =
                        self.open_html_block(start.kind, self.source_at(line_offset, cursor.pos()));
                    return Some(id);
                }

                // Setext heading, which needs the open paragraph of the matched
                // chain.
                if scan_is_para {
                    if let Some(level) = leaf::setext_underline(&at) {
                        match self.setext_heading_or_defs(level, line_stop) {
                            SetextOutcome::Converted(id) => {
                                cursor.bump_all();
                                return Some(id);
                            }
                            // Nothing is left to underline: the line goes on
                            // to the other block starts, so `---` is a
                            // thematic break and `===` paragraph text, as in
                            // cmark and commonmark.js.
                            SetextOutcome::Dissolved | SetextOutcome::NotSetext => {}
                        }
                    }
                }

                // Thematic break. It cannot appear where a paragraph failed to
                // match a container prefix, which cannot happen here: a scanned
                // paragraph always matched.
                if leaf::thematic_break(&at, &self.thematic_dead) {
                    self.close_until_can_contain();
                    let id = self.open_thematic_break(self.source_at(line_offset, pos), line_stop);
                    self.raise_ancestor_ends(line_stop);
                    cursor.bump_all();
                    return Some(id);
                }

                // List item.
                if self.may_open_container(self.open.len()) {
                    if let Some(marker) = self.item_start(&at, scan_is_para) {
                        cursor.set_pos_col(pos, col);
                        self.open_list_item(&marker, cursor, indent, line_offset, line_stop);
                        opened = Some(self.open.last().unwrap().id);
                        maybe_lazy = false;
                        continue 'line;
                    }
                }
            }

            // Indented code: four columns come off the line from where the
            // container prefixes left it, not from the first non-space byte.
            if !maybe_lazy && !cursor.blank_from_here() && indent >= 4 {
                self.close_until_can_contain();
                let id = self.open_indented_code(self.source_at(line_offset, cursor.pos()));
                cursor.advance_cols(4);
                return Some(id);
            }

            // Extension block starts: each registered hook in registration
            // order, until one opens a block or converts the paragraph.
            // The loop then continues with the rest of the line, the way
            // the reference implementation's loop does: a marker that
            // consumed only its own prefix leaves the rest free to open
            // further blocks — `: - item` opens the list inside the
            // definition.
            if self.extensions.is_some() {
                if let Some(id) = self.extension_starts(cursor, line_offset, line_stop, indent, pos)
                {
                    opened = Some(id);
                    maybe_lazy = false;
                    continue;
                }
            }
            #[cfg(all(
                feature = "native-gfm",
                not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
            ))]
            if self.native_gfm && indent < 4 {
                match self.native_gfm_starts(cursor, line_offset, line_stop, indent, pos) {
                    NativeStart::Opened(id) => {
                        opened = Some(id);
                        maybe_lazy = false;
                        continue;
                    }
                    NativeStart::Consumed => break,
                    NativeStart::None => {}
                }
            }

            break;
        }
        opened
    }

    /// Checks whether the open native GFM table at `depth` continues on `cursor`'s line.
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    #[inline(never)]
    fn continue_native_table(&mut self, depth: usize, cursor: &mut Cursor<'_>) -> bool {
        let OpenKind::NativeTable {
            padded,
            bytes,
            scanned_ptr,
            scanned_len,
            ..
        } = &mut self.open[depth].kind
        else {
            return false;
        };
        let (pos, _) = cursor.find_nonspace();
        let line = &cursor.line()[pos..];
        if line.is_empty() || *padded > crate::native_gfm::padding_limit(*bytes) {
            return false;
        }
        if crate::native_gfm::scan_row_into(line, &mut self.tables.scan_cells).is_some() {
            *scanned_ptr = line.as_ptr() as usize;
            *scanned_len = line.len();
            true
        } else {
            false
        }
    }

    /// Native GFM block starts (tables and tasklists) on the
    /// one-call fast path (decision 0099).
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    #[inline(never)]
    fn native_gfm_starts(
        &mut self,
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        indent: usize,
        pos: usize,
    ) -> NativeStart {
        let line = &cursor.line()[pos..];
        match self.open.last().unwrap().kind {
            OpenKind::Paragraph { visited: false, .. }
                if matches!(line[0], b'|' | b':' | b'-' | 0x0b | 0x0c) =>
            {
                if let Some(id) = self.try_native_table_header(cursor, line, line_stop) {
                    return NativeStart::Opened(id);
                }
            }
            OpenKind::NativeTable { .. } => {
                if let Some(id) =
                    self.try_native_table_row(cursor, line, line_offset, line_stop, pos)
                {
                    return NativeStart::Opened(id);
                }
            }
            OpenKind::Item { held: false, .. } if indent == 0 && line[0] == b'[' => {
                let frame = self.open.last().unwrap();
                let item = frame.id;
                if frame.start_line == self.line_number
                    && self.arena.children(item).is_empty()
                    && self.tables.task_state(item) == 0
                    && crate::native_gfm::scan_tasklist(cursor.line())
                {
                    let checked = crate::native_gfm::tasklist_checked(cursor.line());
                    self.tables
                        .set_task_state(item, if checked { 2 } else { 1 });
                    cursor.bump_n(3);
                    return NativeStart::Consumed;
                }
            }
            _ => {}
        }
        NativeStart::None
    }

    /// Converts the open paragraph into a native GFM table when `line`
    /// is a valid delimiter row matching the paragraph's header row.
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    #[inline(never)]
    fn try_native_table_header(
        &mut self,
        cursor: &mut Cursor<'_>,
        line: &[u8],
        line_stop: usize,
    ) -> Option<NodeId> {
        if !crate::native_gfm::scan_delimiter_row(line) {
            return None;
        }
        crate::native_gfm::scan_row_into(line, &mut self.tables.delim_cells)?;
        let delim_cols = self.tables.delim_cells.len();

        let (pre_len, header_bytes_len) = {
            let OpenKind::Paragraph { text, visited, .. } = &mut self.open.last_mut().unwrap().kind
            else {
                return None;
            };
            let Some(pre_len) =
                crate::native_gfm::scan_row_into(text.as_bytes(), &mut self.tables.scan_cells)
            else {
                *visited = true;
                return None;
            };
            if self.tables.scan_cells.len() != delim_cols {
                *visited = true;
                return None;
            }
            let header_bytes_len = text[pre_len..]
                .trim_end_matches(['\n', '\r'])
                .len()
                .saturating_add(line.len())
                .saturating_add(2);
            (pre_len, header_bytes_len)
        };

        let frame = self.open.pop().expect("a paragraph frame is open");
        let OpenKind::Paragraph { text, map, .. } = &frame.kind else {
            unreachable!("checked above");
        };
        if let Some(id) = map {
            self.text_maps.release(*id);
        }
        let mut pre_len = pre_len;
        while pre_len < text.len() && !text.is_char_boundary(pre_len) {
            pre_len += 1;
        }
        if pre_len > text.len() {
            pre_len = 0;
        }
        if pre_len > 0 {
            let (pre, _) = unescape_pipes_trim(&text[..pre_len]);
            if !pre.is_empty() {
                let parent = self.open.last().unwrap().id;
                let pre_id = self.arena.alloc(Node::Paragraph, Span::empty(0));
                let text_id = self
                    .arena
                    .alloc(Node::Text(Cow::Owned(pre)), Span::empty(0));
                self.arena.push_only_child(pre_id, text_id);
                let last = self.arena.pop_child(parent);
                debug_assert_eq!(last, Some(frame.id));
                self.arena.push_child(parent, pre_id);
                self.arena.push_child(parent, frame.id);
            }
        }

        let align_start = self.tables.push_aligns_from_delim(line);
        let Ok(cell_start) = u32::try_from(self.tables.cells.len()) else {
            self.tables.overflow = true;
            return None;
        };
        let src_base = text.source_start();
        let header_count = self.tables.scan_cells.len();
        let (Ok(header_count_u32), Ok(delim_cols_u32), Ok(row_start), Ok(table_idx)) = (
            u32::try_from(header_count),
            u32::try_from(delim_cols),
            u32::try_from(self.tables.rows.len()),
            u32::try_from(self.tables.tables.len()),
        ) else {
            self.tables.overflow = true;
            return None;
        };
        for idx in 0..header_count {
            let cell = self.tables.scan_cells[idx];
            self.tables.push_cell(text, src_base, cell);
        }
        if self.tables.overflow {
            return None;
        }
        self.tables.rows.push(crate::native_gfm::NativeTableRow {
            cell_start,
            cell_len: header_count_u32,
        });
        self.tables.tables.push(crate::native_gfm::NativeTable {
            align_start,
            columns: delim_cols_u32,
            row_start,
            row_len: 1,
        });
        self.tables.bind_table(frame.id, table_idx);
        self.set_last_line_blank(frame.id, false);
        self.push_frame(
            frame.id,
            OpenKind::NativeTable {
                table_idx,
                columns: delim_cols,
                padded: 0,
                bytes: header_bytes_len,
                scanned_ptr: 0,
                scanned_len: 0,
            },
            frame.start_offset,
            line_stop,
        );
        self.line_consumed = true;
        cursor.bump_all();
        Some(frame.id)
    }

    /// Appends a body row to the currently open native GFM table.
    #[cfg(all(
        feature = "native-gfm",
        not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
    ))]
    #[inline(never)]
    fn try_native_table_row(
        &mut self,
        cursor: &mut Cursor<'_>,
        line: &[u8],
        line_offset: usize,
        line_stop: usize,
        pos: usize,
    ) -> Option<NodeId> {
        let key = (line.as_ptr() as usize, line.len());
        let (table_id, table_idx, columns, scanned_matches) = {
            let frame = self.open.last_mut().unwrap();
            let OpenKind::NativeTable {
                table_idx,
                columns,
                scanned_ptr,
                scanned_len,
                ..
            } = &mut frame.kind
            else {
                return None;
            };
            let matches = (*scanned_ptr, *scanned_len) == key;
            *scanned_ptr = 0;
            *scanned_len = 0;
            (frame.id, *table_idx, *columns, matches)
        };
        if !scanned_matches {
            crate::native_gfm::scan_row_into(line, &mut self.tables.scan_cells)?;
        }
        let found = self.tables.scan_cells.len();
        let kept = found.min(columns);
        let (Ok(cell_start), Ok(kept_u32)) =
            (u32::try_from(self.tables.cells.len()), u32::try_from(kept))
        else {
            self.tables.overflow = true;
            return None;
        };
        let src_base = self.line_is_src.then_some(line_offset + pos);
        let copied;
        let row_text: &str = match src_base {
            Some(base) => &self.src[base..base + line.len()],
            None => {
                copied = match std::str::from_utf8(line) {
                    Ok(s) => Cow::Borrowed(s),
                    Err(_) => String::from_utf8_lossy(line),
                };
                &copied
            }
        };
        for idx in 0..kept {
            let cell = self.tables.scan_cells[idx];
            self.tables.push_cell(row_text, src_base, cell);
        }
        if self.tables.overflow {
            return None;
        }
        let Some(next_row_len) = self.tables.tables[table_idx as usize]
            .row_len
            .checked_add(1)
        else {
            self.tables.overflow = true;
            return None;
        };
        self.tables.rows.push(crate::native_gfm::NativeTableRow {
            cell_start,
            cell_len: kept_u32,
        });
        self.tables.tables[table_idx as usize].row_len = next_row_len;
        if let OpenKind::NativeTable { padded, bytes, .. } = &mut self.open.last_mut().unwrap().kind
        {
            *padded = padded.saturating_add(columns.saturating_sub(found));
            *bytes = bytes.saturating_add(line.len()).saturating_add(1);
        }
        self.set_frame_end(line_stop);
        self.line_consumed = true;
        cursor.bump_all();
        Some(table_id)
    }

    /// Runs the registered extensions' block-start hooks for the
    /// current line, in registration order, until one opens a block.
    /// Returns the new block's node then.
    ///
    /// When the deepest open block is a leaf block of an extension (one
    /// that holds no blocks, such as a table), its owner is offered the
    /// line last: a block another extension starts there interrupts it,
    /// as a core block start does, and the owner's own continuation is
    /// the fallback, as a paragraph's is (decision 0082). So a footnote
    /// definition under a table row ends the table, as in cmark-gfm.
    ///
    /// `pos` is the line's first non-space byte from the cursor, which
    /// the caller found before a byte that is not a space or tab.
    fn extension_starts(
        &mut self,
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        indent: usize,
        pos: usize,
    ) -> Option<NodeId> {
        let line = &cursor.line()[pos..];
        // The hooks this line's first byte lets through, and the one
        // extension whose own block is innermost, which is asked about
        // every line. Most lines are for none of them.
        let asked = self.prepared.start_bytes[usize::from(line[0])];
        let own = match self.open.last().unwrap().kind {
            OpenKind::Extension { index, .. } => Some(index),
            _ => None,
        };
        if asked == 0 && own.is_none() {
            return None;
        }
        // The per-line cap: past it, this line opens no further
        // extension blocks, so a hook that re-matches text it did not
        // consume cannot spin the parse.
        if self.extension_opens >= EXTENSION_OPENS_PER_LINE {
            return None;
        }
        // A paragraph that already declined a hook is not offered to
        // hooks again.
        if matches!(
            self.open.last().unwrap().kind,
            OpenKind::Paragraph { visited: true, .. }
        ) {
            return None;
        }
        let extensions = self.extensions.unwrap();
        let leaf_owner = match self.open.last().unwrap().kind {
            OpenKind::Extension { index, .. }
                if extensions
                    .get(index)
                    .is_some_and(|owner| !owner.contains_blocks()) =>
            {
                Some(index)
            }
            _ => None,
        };
        let start = ExtensionStart {
            line_offset,
            line_stop,
            line,
            indent,
        };
        let mut container_fits = None;
        // Below the top bit each extension has a bit of its own, so the
        // set bits name the hooks to ask, in registration order; the
        // innermost block's owner is asked too, and a leaf block's
        // owner last.
        let shared = 1u32 << EXTENSION_START_BITS;
        let mut named = asked & (shared - 1);
        if let Some(index) = own.filter(|&index| index < EXTENSION_START_BITS) {
            named |= 1 << index;
        }
        if let Some(index) = leaf_owner.filter(|&index| index < EXTENSION_START_BITS) {
            named &= !(1 << index);
        }
        while named != 0 {
            let index = named.trailing_zeros() as usize;
            named &= named - 1;
            if let Some(node) = self.ask_start(cursor, &start, index, &mut container_fits) {
                return node;
            }
        }
        // The extensions from the top bit on share it.
        if asked & shared != 0 || own.is_some_and(|index| index >= EXTENSION_START_BITS) {
            for index in EXTENSION_START_BITS..extensions.len() {
                if Some(index) == leaf_owner || (asked & shared == 0 && own != Some(index)) {
                    continue;
                }
                if let Some(node) = self.ask_start(cursor, &start, index, &mut container_fits) {
                    return node;
                }
            }
        }
        if let Some(index) = leaf_owner {
            if let Some(node) = self.ask_start(cursor, &start, index, &mut container_fits) {
                return node;
            }
        }
        None
    }

    /// Asks extension `index` whether the line starts its block.
    /// Returns `Some` with the new block's node, if it made one, when
    /// the hook fired. `container_fits`, whether a block-holding
    /// extension may open here, is found the first time one is asked.
    fn ask_start<'l>(
        &mut self,
        cursor: &mut Cursor<'l>,
        start: &ExtensionStart<'l>,
        index: usize,
        container_fits: &mut Option<bool>,
    ) -> Option<Option<NodeId>> {
        let extension = &self.extensions.unwrap()[index];
        // At either nesting limit a block-holding extension opens
        // nothing, like a block quote or list item there.
        if extension.contains_blocks()
            && !*container_fits.get_or_insert_with(|| {
                self.unmarked < UNMARKED_CONTAINERS && self.may_open_container(self.open.len())
            })
        {
            return None;
        }
        let inner = StartInner {
            parser: self,
            cursor,
            line_offset: start.line_offset,
            line_stop: start.line_stop,
            line: start.line,
            indented: start.indent >= 4,
            indent: start.indent,
            extension: index,
            fired: false,
            fired_node: None,
        };
        let mut ctx = crate::extension::BlockStartCtx { inner };
        extension.try_start(&mut ctx);
        let StartInner {
            fired, fired_node, ..
        } = ctx.inner;
        if fired {
            self.extension_opens += 1;
            return Some(fired_node);
        }
        None
    }

    /// Scans a list item start at the cursor, honoring the rules for
    /// interrupting a paragraph. The cursor is not advanced.
    fn item_start(&self, cursor: &Cursor<'_>, para_open: bool) -> Option<leaf::ListMarker> {
        let marker = leaf::list_marker(cursor)?;
        if !leaf::marker_followed_by_space(cursor, marker.width) {
            return None;
        }
        if para_open {
            let mut probe = cursor.clone();
            probe.bump_n(marker.width);
            if probe.blank_from_here() || (marker.ordered && marker.start != 1) {
                return None;
            }
        }
        Some(marker)
    }

    /// Closes open frames until the deepest frame can hold a new child,
    /// mirroring the reference algorithm's add-child walk: only the
    /// document, block quotes and list items accept arbitrary blocks, a
    /// list accepts items only, and leaf frames accept nothing. An open
    /// paragraph the new block interrupts closes first. Closed frames
    /// keep their own ends (see `close_last`).
    fn close_until_can_contain(&mut self) {
        while !matches!(
            self.open.last().unwrap().kind,
            OpenKind::Document | OpenKind::BlockQuote | OpenKind::Item { .. }
        ) && !self.deepest_extension_contains_blocks()
        {
            self.close_last(None);
        }
    }

    /// Raises every open frame's recorded end to `end`: an atomic block
    /// (a thematic break or an ATX heading) takes the line without a
    /// frame of its own, so the containers it landed in keep the line as
    /// their last consumed content.
    fn raise_ancestor_ends(&mut self, end: usize) {
        for frame in self.open.iter_mut() {
            frame.end_offset = frame.end_offset.max(end);
        }
    }

    /// Opens a list item at the cursor, reusing or opening the list it
    /// belongs to, and consumes the marker plus its padding.
    ///
    /// `indent` is the marker's column past the parent container's content
    /// column; the item's content offset is relative to the same column.
    fn open_list_item(
        &mut self,
        marker: &leaf::ListMarker,
        cursor: &mut Cursor<'_>,
        indent: usize,
        line_offset: usize,
        line_stop: usize,
    ) {
        // The item's span starts at its marker, the item's own first
        // byte; capture it before the cursor moves into the padding.
        let at_marker = self.source_at(line_offset, cursor.pos());
        // The item's padding: spaces and tabs after the marker, up to five
        // columns; more than four, none, or nothing but blankness rewind to
        // one column past the marker.
        cursor.bump_n(marker.width);
        let after_marker = cursor.clone();
        let save_col = cursor.col();
        let mut padding = 0usize;
        while cursor.col() - save_col <= 5 && matches!(cursor.peek(), Some(b' ') | Some(b'\t')) {
            cursor.advance_cols(1);
            padding += 1;
        }
        if !(1..5).contains(&padding) || cursor.blank_from_here() {
            *cursor = after_marker;
            if padding > 0 {
                cursor.advance_cols(1);
            }
            // The reference algorithm rewinds to one column past the marker
            // and counts a single column of padding.
            padding = 1;
        }
        let same_type = match &self.open.last().unwrap().kind {
            OpenKind::List { data, .. } => {
                data.ordered == marker.ordered && data.marker == marker.char
            }
            _ => false,
        };
        if !same_type {
            self.close_until_can_contain();
            let parent = self.open.last().unwrap().id;
            let list_id = self.arena.alloc(
                Node::List(ListData {
                    ordered: marker.ordered,
                    marker: marker.char,
                    start: marker.start,
                    tight: true,
                }),
                Span::empty(line_offset),
            );
            self.arena.push_child(parent, list_id);
            self.push_frame(
                list_id,
                OpenKind::List {
                    data: ListData {
                        ordered: marker.ordered,
                        marker: marker.char,
                        start: marker.start,
                        tight: true,
                    },
                    blank_line: false,
                },
                line_offset,
                line_offset,
            );
        }
        let list_id = self.open.last().unwrap().id;
        if !same_type {
            // The list's span starts at its first item's marker, the
            // list's own first byte.
            self.arena.set_span(list_id, Span::empty(at_marker));
            if let Some(Frame { start_offset, .. }) = self.open.last_mut() {
                *start_offset = at_marker;
            }
        }
        let id = self
            .arena
            .alloc(Node::Item(ItemData { padding: 0 }), Span::empty(at_marker));
        self.arena.push_child(list_id, id);
        self.push_frame(
            id,
            OpenKind::Item {
                content_offset: indent + marker.width + padding,
                held: false,
            },
            at_marker,
            // The item takes its line to the end, so an empty item's
            // span covers its marker and all the padding after it.
            line_stop,
        );
    }

    /// Gives a closing code block its data, in the box the block
    /// opened with rather than a new one.
    fn set_code_block(&mut self, id: NodeId, data: CodeBlockData<'a>) {
        match self.arena.kind_mut(id) {
            Node::CodeBlock(existing) => **existing = data,
            other => *other = Node::CodeBlock(Box::new(data)),
        }
    }

    /// Opens an indented code block under the deepest container.
    /// `at_indent` is the source offset of the block's own four-space
    /// indent, where the block's span starts.
    fn open_indented_code(&mut self, at_indent: usize) -> NodeId {
        let parent = self.open.last().unwrap().id;
        let id = self.arena.alloc(
            Node::CodeBlock(Box::new(CodeBlockData {
                fenced: false,
                fence_char: 0,
                info: None,
                literal: Cow::Owned(String::new()),
            })),
            Span::empty(at_indent),
        );
        self.arena.push_child(parent, id);
        self.push_frame(
            id,
            OpenKind::CodeBlock {
                fenced: false,
                fence_char: 0,
                fence_len: 0,
                fence_offset: 0,
                literal: Gathered::default(),
            },
            at_indent,
            at_indent,
        );
        id
    }

    /// Opens a fenced code block. `fence_offset` is the fence's column past
    /// the parent container's content column, which fixes how much
    /// indentation comes off each content line, and `at_fence` is the
    /// fence character's source offset, where the block's span starts.
    fn open_fenced_code(
        &mut self,
        fence: &leaf::FenceStart,
        fence_offset: usize,
        at_fence: usize,
    ) -> NodeId {
        let parent = self.open.last().unwrap().id;
        let id = self.arena.alloc(
            Node::CodeBlock(Box::new(CodeBlockData {
                fenced: true,
                fence_char: fence.ch,
                info: None,
                literal: Cow::Owned(String::new()),
            })),
            Span::empty(at_fence),
        );
        self.arena.push_child(parent, id);
        self.push_frame(
            id,
            OpenKind::CodeBlock {
                fenced: true,
                fence_char: fence.ch,
                fence_len: fence.len,
                fence_offset,
                literal: Gathered::default(),
            },
            at_fence,
            at_fence,
        );
        id
    }

    /// Opens an HTML block of the given kind. `at_start` is the source
    /// offset of the block's own first byte, where the block's span
    /// starts: the line's leading whitespace belongs to the block,
    /// container prefixes do not.
    fn open_html_block(&mut self, kind: u8, at_start: usize) -> NodeId {
        let parent = self.open.last().unwrap().id;
        let id = self.arena.alloc(
            Node::HtmlBlock(Box::new(HtmlBlockData {
                kind,
                literal: Cow::Owned(String::new()),
            })),
            Span::empty(at_start),
        );
        self.arena.push_child(parent, id);
        self.push_frame(
            id,
            OpenKind::HtmlBlock {
                kind,
                literal: Gathered::default(),
            },
            at_start,
            at_start,
        );
        id
    }

    /// Opens a thematic break, closed at once. `at_marker` is the first
    /// marker character's source offset, where the break's span starts.
    fn open_thematic_break(&mut self, at_marker: usize, line_stop: usize) -> NodeId {
        let parent = self.open.last().unwrap().id;
        let id = self
            .arena
            .alloc(Node::ThematicBreak, Span::new(at_marker, line_stop));
        self.arena.push_child(parent, id);
        id
    }

    /// Opens a block quote at the `>` the cursor found. `at_marker` is
    /// the marker's source offset, where the block's span starts, and
    /// `line_stop` is the line's char end, where the span ends: the
    /// marker line is the quote's own first line.
    fn open_block_quote(&mut self, at_marker: usize, line_stop: usize) -> NodeId {
        let parent = self.open.last().unwrap().id;
        let id = self.arena.alloc(Node::BlockQuote, Span::empty(at_marker));
        self.arena.push_child(parent, id);
        self.push_frame(id, OpenKind::BlockQuote, at_marker, line_stop);
        id
    }

    /// Opens an ATX heading with its text, closed at once. `content` is
    /// the text's bytes in the line and `content_pos` their start there,
    /// so on a line taken from the source as it is, the text is the
    /// source's own bytes and maps onto them by its start.
    fn open_atx_heading(
        &mut self,
        level: u8,
        content: &[u8],
        content_pos: usize,
        line_offset: usize,
        at_hash: usize,
        line_stop: usize,
    ) -> NodeId {
        let parent = self.open.last().unwrap().id;
        let id = self.arena.alloc(
            Node::Heading(HeadingData {
                level,
                setext: false,
            }),
            // The heading's span starts at its `#`: the marker is the
            // heading's own first byte.
            Span::new(at_hash, line_stop),
        );
        // A heading's text on a line taken from the source as it is
        // maps by its start, which is its text child's span start. On a
        // line rebuilt around NULs, each byte has its own offset.
        let text_span = Span::new(
            self.source_at(line_offset, content_pos),
            self.source_at(line_offset, content_pos + content.len()),
        );
        let source = self.src;
        let text: Cow<'a, str> = if self.line_is_src {
            Cow::Borrowed(&source[text_span.start..text_span.end])
        } else {
            Cow::Owned(String::from_utf8_lossy(content).into_owned())
        };
        let text_id = self.arena.alloc(Node::Text(text), text_span);
        if !self.line_is_src {
            let offsets = self.rebuilt_offsets(text_span.start, text_span.end);
            let offsets = TextMap::from_offsets(offsets.collect());
            let map = self.text_maps.fresh();
            *self.text_maps.get_mut(map) = offsets;
            self.text_maps.assign(text_id, map);
        }
        self.arena.push_only_child(id, text_id);
        self.arena.push_child(parent, id);
        id
    }

    /// Replaces each leaf block's text child with parsed inline nodes.
    ///
    /// This runs after the whole block parse, so every reference
    /// definition in the document is visible to every leaf block's inline
    /// content, as in the reference parser. The walk is iterative so
    /// arbitrarily deep nesting cannot overflow the call stack.
    ///
    /// With `scan`, a leaf the one-call renderer can scan is left as it is
    /// and noted in `scratch.deferred` (decision 0089). When
    /// `materialize_limit > 0`, only still-deferred leaves with
    /// `id.index() < materialize_limit` are parsed in place so a
    /// `link_from_scan` pass never restarts the parse.
    fn parse_all_inlines(
        &mut self,
        root: NodeId,
        scratch: &mut Scratch,
        mut scan: Option<&crate::prepared::TreeBytes>,
        materialize_limit: usize,
    ) {
        let materializing = materialize_limit > 0;
        let every_deferred = scratch.every_leaf_deferred;
        if !materializing {
            scratch.every_leaf_deferred = false;
            scratch.inline.begin_parse(self.src.len());
            scratch.inline.reference_memo = self.reference_code_span_memo;
        }
        let session = &mut scratch.inline;
        // One join buffer reused across every leaf block's inline text.
        let text = &mut scratch.join;
        let prepared = self.prepared;
        let dispatch = &prepared.dispatch;
        // The leaves whose text holds a mark byte, noted as the inline
        // parser reads them (decision 0086).
        let marked = &mut scratch.marked;
        let mut vouched;
        let deferred = &mut scratch.deferred;
        let stack = &mut scratch.leaves;
        // Leaves are visited in document order (children pushed in
        // reverse), so the problems they record come out in document
        // order too.
        'walk: loop {
            marked.clear();
            if !materializing {
                deferred.clear();
            }
            vouched = dispatch.marking;
            let mut any_deferred = false;
            stack.clear();
            stack.extend(self.arena.children(root).iter().rev().copied());
            while let Some(id) = stack.pop() {
                let is_leaf = match self.arena.kind(id) {
                    Node::Paragraph | Node::Heading(_) => true,
                    Node::Extension(ext) => prepared.is_inline_kind(&ext.kind),
                    // A hook's text outside every leaf is in no leaf's list.
                    Node::Text(text) => {
                        vouched &= !dispatch.holds_mark(text.as_bytes());
                        false
                    }
                    _ => false,
                };
                if is_leaf {
                    if materializing {
                        let (word, bit) = (id.index() / 64, id.index() % 64);
                        let was_deferred = id.index() < materialize_limit
                            && (every_deferred
                                || deferred
                                    .get(word)
                                    .is_some_and(|bits| (bits & (1 << bit)) != 0))
                            && self
                                .arena
                                .children(id)
                                .iter()
                                .all(|child| matches!(self.arena.kind(*child), Node::Text(_)));
                        if !was_deferred {
                            continue;
                        }
                    } else if let Some(bytes) = scan {
                        if scans_leaf(&self.arena, prepared, id, bytes) {
                            let (word, bit) = (id.index() / 64, id.index() % 64);
                            if deferred.len() <= word {
                                deferred.resize(word + 1, 0);
                            }
                            deferred[word] |= 1 << bit;
                            any_deferred = true;
                            continue;
                        }
                        if !self.link_defs.is_empty()
                            && self.extensions.is_some_and(|exts| !exts.is_empty())
                        {
                            scan = None;
                            if any_deferred {
                                continue 'walk;
                            }
                        }
                    }
                    // A leaf's one text part is the inline text as it is,
                    // borrowed from the source or owned; several parts join
                    // in the reused buffer.
                    let kids = self.arena.children(id);
                    let lone = match kids {
                        [only] if matches!(self.arena.kind(*only), Node::Text(_)) => Some(*only),
                        _ => None,
                    };
                    let block_span = self.arena.span(id);
                    // A text maps through the map filed under its node, or
                    // by its own start when it is a stretch of the source.
                    // Several texts under one leaf (a hook built them) map
                    // each through its own, from where the join put it.
                    let text_maps = &self.text_maps;
                    let arena = &self.arena;
                    let map_of = |text_id: NodeId| match text_maps.of(text_id) {
                        Some(map) => SpanMap::Anchors(map),
                        None => SpanMap::Linear(arena.span(text_id).start),
                    };
                    let mut parts: Vec<(usize, SpanMap<'_>)> = Vec::new();
                    let span_map = match lone {
                        Some(only) => map_of(only),
                        None => {
                            text.clear();
                            for child in kids {
                                if let Node::Text(part) = arena.kind(*child) {
                                    parts.push((text.len(), map_of(*child)));
                                    text.push_str(part);
                                }
                            }
                            SpanMap::Parts(&parts)
                        }
                    };
                    // A text that is one plain run is its own inline node:
                    // the text node stays, less its trailing whitespace.
                    if let Some(only) = lone {
                        let mut holds_mark = false;
                        let plain = match self.arena.kind(only) {
                            Node::Text(text) => {
                                crate::inline::plain_run(text, dispatch, &mut holds_mark)
                            }
                            _ => None,
                        };
                        if let Some(len) = plain {
                            if holds_mark {
                                marked.push(id);
                            }
                            let span = span_map.map_span(0, len);
                            let source = self.src;
                            if let Node::Text(text) = self.arena.kind_mut(only) {
                                match text {
                                    Cow::Borrowed(text) => *text = &text[..len],
                                    Cow::Owned(owned) => {
                                        // A copy that reads as the source
                                        // bytes its span covers borrows them
                                        // (decision 0068).
                                        owned.truncate(len);
                                        if let Some(bytes) = source
                                            .get(span.start..span.end)
                                            .filter(|bytes| *bytes == owned.as_str())
                                        {
                                            *text = Cow::Borrowed(bytes);
                                        }
                                    }
                                }
                            }
                            self.arena.set_span(only, span);
                            continue;
                        }
                    }
                    let mut part: Cow<'_, str> = Cow::Borrowed("");
                    if let Some(only) = lone {
                        if let Node::Text(only) = self.arena.kind_mut(only) {
                            part = std::mem::take(only);
                        }
                    }
                    let input: &str = if lone.is_some() { &part } else { text };
                    self.arena.clear_children(id);
                    let holds_mark = crate::inline::parse_inlines_into(
                        session,
                        input,
                        self.src,
                        &self.link_defs,
                        &mut self.arena,
                        id,
                        block_span,
                        &mut self.problems,
                        self.extensions,
                        dispatch,
                        span_map,
                        lone,
                    );
                    if holds_mark {
                        marked.push(id);
                    }
                } else {
                    stack.extend(self.arena.children(id).iter().rev().copied());
                }
            }
            break;
        }
        if materializing {
            deferred.clear();
            scratch.every_leaf_deferred = false;
        } else {
            scratch.marks_vouched = vouched;
        }
    }

    /// Leaves every leaf block's inline content for the one-call
    /// renderer to scan, as [`Self::parse_all_inlines`] does with a scan
    /// whose bytes send no leaf through the tree, in one pass over the
    /// arena in place of its walk (decision 0097). The block parser
    /// builds leaves that hold only text, and text only in leaves; when
    /// no extension's block hook claimed a node, put anything but text
    /// in a leaf, or put text with a mark outside every leaf, no leaf
    /// parses, none is marked, and the marks are vouched for. Otherwise
    /// the walk runs.
    fn defer_every_leaf(
        &mut self,
        root: NodeId,
        scratch: &mut Scratch,
        tree_bytes: &crate::prepared::TreeBytes,
    ) {
        let prepared = self.prepared;
        let dispatch = &prepared.dispatch;
        let arena = &self.arena;
        let is_leaf = |id: NodeId| match arena.kind(id) {
            Node::Paragraph | Node::Heading(_) => true,
            Node::Extension(ext) => prepared.is_inline_kind(&ext.kind),
            _ => false,
        };
        // A node in no child list is in no document: the walk would
        // not reach it. Text whose parent is in none is taken as out of
        // every leaf, which at worst runs the walk for nothing.
        let built = !arena.claims_any()
            && prepared.kind_hooks.is_empty()
            && arena.parents().all(|(kind, parent)| match (kind, parent) {
                (_, None) => true,
                (Node::Text(text), Some(parent)) => {
                    is_leaf(parent) || !dispatch.holds_mark(text.as_bytes())
                }
                (_, Some(parent)) => !is_leaf(parent),
            });
        if !built {
            self.parse_all_inlines(root, scratch, Some(tree_bytes), 0);
            return;
        }
        scratch.every_leaf_deferred = true;
        scratch.marked.clear();
        scratch.marks_vouched = dispatch.marking;
    }

    /// Converts the open paragraph into a setext heading of `level`, first
    /// extracting leading link reference definitions.
    fn setext_heading_or_defs(&mut self, level: u8, line_stop: usize) -> SetextOutcome {
        let (frame_text, map_id, id, frame_start) = match self.open.last_mut() {
            Some(Frame {
                kind: OpenKind::Paragraph { text, map, .. },
                id,
                start_offset,
                ..
            }) => (std::mem::take(text), map.take(), *id, *start_offset),
            _ => return SetextOutcome::NotSetext,
        };
        // The map leaves the pool for the extraction (the call needs
        // `&mut self`) and returns below: the heading's text keeps it.
        let mut map = map_id.map(|id| std::mem::take(self.text_maps.get_mut(id)));
        let span_map = match &map {
            Some(map) => SpanMap::Anchors(map),
            // A text that is a stretch of the source maps by its start.
            None => SpanMap::Linear(frame_start),
        };
        let consumed = self.extract_link_defs(&frame_text, span_map);
        let mut frame_text = frame_text;
        let mut remainder = frame_text.take();
        gathered::drop_front(&mut remainder, consumed);
        if remainder.is_empty() {
            // The paragraph was nothing but definitions; it stays open
            // with empty text, and the line goes on to the other block
            // starts. Its map goes back to the pool: nothing holds a
            // text child for it.
            if let Some(id) = map_id {
                self.text_maps.release(id);
            }
            return SetextOutcome::Dissolved;
        }
        self.arena.set_kind(
            id,
            Node::Heading(HeadingData {
                level,
                setext: true,
            }),
        );
        // The map shifts so it covers exactly the bytes the remaining
        // text child holds, which is what the inline phase's cell
        // offsets index into.
        let text_span = match &mut map {
            Some(map) => {
                map.shift(consumed);
                map.map_span(0, remainder.len())
            }
            None => {
                let start = frame_start + consumed;
                Span::new(start, start + remainder.len())
            }
        };
        if let Some(frame) = self.open.last_mut() {
            frame.start_offset = text_span.start;
        }
        let text_id = self.arena.alloc(Node::Text(remainder), text_span);
        if let (Some(map_id), Some(map)) = (map_id, map) {
            *self.text_maps.get_mut(map_id) = map;
            self.text_maps.assign(text_id, map_id);
        }
        self.arena.push_only_child(id, text_id);
        // The frame now only carries the span; the node itself is
        // finished, so the closing step must not treat it as an empty
        // paragraph.
        if let Some(Frame { kind, .. }) = self.open.last_mut() {
            if matches!(kind, OpenKind::Paragraph { .. }) {
                *kind = OpenKind::Heading;
            }
        }
        self.close_last(Some(line_stop));
        SetextOutcome::Converted(id)
    }

    /// Adds the remaining line to the open leaf block, opening a paragraph
    /// under the deepest container when none is open. Returns the id of the
    /// node that received the line, or `None` when the line was blank and
    /// added nothing.
    fn add_text(
        &mut self,
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) -> Option<NodeId> {
        let id = self.open.last().unwrap().id;
        match &self.open.last().unwrap().kind {
            OpenKind::Paragraph { .. } => {
                // A normal continuation line: its leading whitespace is
                // consumed here, as the reference parser does. Lazy lines
                // (handled in the walk) lose theirs there.
                self.append_paragraph_rest(cursor, line_offset, line_stop, next_line_start);
                Some(id)
            }
            OpenKind::Extension { index, .. } => {
                // An extension block that holds other blocks is a
                // container here, like the block quote and item arms
                // below: blank lines add nothing, other lines start a
                // paragraph inside it. Line-accumulator blocks get the
                // whole leftover line; should a hook decline after its
                // continuation matched, that is the leftover's only use.
                if self
                    .extensions
                    .is_some_and(|extensions| extensions[*index].contains_blocks())
                {
                    if cursor.blank_from_here() {
                        None
                    } else {
                        cursor.skip_to_content();
                        Some(self.open_paragraph(cursor, line_offset, line_stop, next_line_start))
                    }
                } else {
                    cursor.bump_all();
                    self.set_frame_end(line_stop);
                    Some(id)
                }
            }
            #[cfg(all(
                feature = "native-gfm",
                not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
            ))]
            OpenKind::NativeTable { .. } => {
                cursor.bump_all();
                self.set_frame_end(line_stop);
                Some(id)
            }
            OpenKind::CodeBlock { .. } => {
                self.append_code_rest(id, cursor, line_offset, line_stop, next_line_start);
                Some(id)
            }
            OpenKind::HtmlBlock { kind, .. } => {
                let kind = *kind;
                self.append_html_rest(id, cursor, line_offset);
                self.set_frame_end(line_stop);
                if leaf::html_block_end(kind, &cursor.line()[cursor.pos()..]) {
                    self.close_last(Some(line_stop));
                }
                Some(id)
            }
            _ => {
                // A container: blank lines add nothing; other lines start a
                // paragraph. A list cannot hold a paragraph, so enclosing
                // lists close first (the reference algorithm's add-child
                // walk).
                if cursor.blank_from_here() {
                    None
                } else {
                    cursor.skip_to_content();
                    self.close_until_can_contain();
                    Some(self.open_paragraph(cursor, line_offset, line_stop, next_line_start))
                }
            }
        }
    }

    /// Opens a paragraph under the deepest container, with the cursor's
    /// remaining line as its first line.
    fn open_paragraph(
        &mut self,
        cursor: &Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) -> NodeId {
        let parent = self.open.last().unwrap().id;
        let id = self.arena.alloc(Node::Paragraph, Span::empty(line_offset));
        self.arena.push_child(parent, id);
        self.push_frame(
            id,
            OpenKind::Paragraph {
                text: Gathered::default(),
                map: None,
                visited: false,
            },
            line_offset,
            line_stop,
        );
        self.append_paragraph_line(cursor, line_offset, line_stop, next_line_start, 0);
        id
    }

    /// Appends the cursor's remaining line to the text of the deepest
    /// open block, a paragraph, after a joining newline when the text
    /// has a line already.
    ///
    /// While each line follows on from the one before in the source,
    /// the text stays a stretch of the source and nothing else is
    /// recorded. The first line that does not (a stripped prefix or
    /// indentation, a `\r\n` ending before it, a tab or NUL rebuilt)
    /// gives the paragraph a text map: the stretch's lines go in first,
    /// then every line records its anchor.
    fn append_paragraph_line(
        &mut self,
        cursor: &Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
        leading_ws: usize,
    ) {
        let source = self.src;
        let from = line_offset + cursor.pos();
        // The caller moved past the line's indentation, so no tab is
        // partly consumed here, and only a line rebuilt around NULs is
        // not the source's bytes in place. It comes with its own bytes
        // and the source offset of each.
        debug_assert!(cursor.rest_is_slice());
        let rebuilt = if self.line_is_src {
            None
        } else {
            let piece = String::from_utf8_lossy(&cursor.rest()).into_owned();
            let src_start = self.source_at(line_offset, cursor.pos());
            let offsets = self.rebuilt_offsets(src_start, line_stop).collect();
            let anchor = LineAnchor::listed(offsets, next_line_start);
            Some((piece, anchor))
        };
        let Some(Frame {
            kind: OpenKind::Paragraph { text, map, .. },
            start_offset,
            ..
        }) = self.open.last_mut()
        else {
            unreachable!("the deepest open block is a paragraph");
        };
        let before = text.len();
        let stretch = text.source_start();
        let joined = before > 0;
        if joined {
            text.push_join(source);
        } else {
            // The paragraph's span starts at its own first byte, not at
            // the line's container prefixes. A paragraph whose lines so
            // far were definitions, taken out before a setext underline,
            // starts here too.
            *start_offset = match &rebuilt {
                None => from,
                Some((_, anchor)) => anchor.src_start,
            };
        }
        #[cfg_attr(not(feature = "_raw-def-labels"), allow(unused_mut))]
        let mut anchor = match rebuilt {
            None => {
                let to = from + cursor.rest_len();
                if text.push_source(source, from, to) && map.is_none() {
                    return;
                }
                LineAnchor::whole_line(from, next_line_start)
            }
            Some((piece, anchor)) => {
                text.push_copied(&piece);
                anchor
            }
        };
        #[cfg(feature = "_raw-def-labels")]
        {
            anchor.leading_ws = leading_ws;
        }
        #[cfg(not(feature = "_raw-def-labels"))]
        {
            let _ = leading_ws;
        }
        let id = match *map {
            Some(id) => id,
            None => {
                let id = self.text_maps.fresh();
                if let Some(base) = stretch {
                    self.text_maps
                        .get_mut(id)
                        .record_stretch(&text[..before], base, source);
                }
                *map = Some(id);
                id
            }
        };
        let line_start = if joined { before + 1 } else { 0 };
        self.text_maps.get_mut(id).record(line_start, anchor);
    }

    /// How the open block `frame`'s text maps back to the source.
    fn frame_span_map(&self, frame: &Frame<'_>) -> SpanMap<'_> {
        match &frame.kind {
            OpenKind::Paragraph { map: Some(id), .. } => SpanMap::Anchors(self.text_maps.get(*id)),
            _ => SpanMap::Linear(frame.start_offset),
        }
    }

    /// The source offset of each byte the parser reads the source's
    /// `from..to` as, a stretch of one line: a NUL byte became the three
    /// bytes of U+FFFD, and each of them has the NUL's own offset.
    fn rebuilt_offsets(&self, from: usize, to: usize) -> impl Iterator<Item = usize> {
        (from..to).flat_map(|at| {
            let len = if self.src.as_bytes()[at] == 0 { 3 } else { 1 };
            std::iter::repeat_n(at, len)
        })
    }

    /// Appends the cursor's remaining line to the open paragraph's text.
    fn append_paragraph_rest(
        &mut self,
        cursor: &mut Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) {
        #[cfg(feature = "_raw-def-labels")]
        let ws_src_start = self.source_at(line_offset, cursor.pos());
        cursor.skip_to_content();
        #[cfg(feature = "_raw-def-labels")]
        let leading_ws = if cursor.rest_is_slice() {
            self.source_at(line_offset, cursor.pos())
                .saturating_sub(ws_src_start)
        } else {
            0
        };
        #[cfg(not(feature = "_raw-def-labels"))]
        let leading_ws = 0;
        self.append_paragraph_line(cursor, line_offset, line_stop, next_line_start, leading_ws);
        // The paragraph's span ends at its last content line's char end,
        // trailing whitespace included; the text child's own span covers
        // the trimmed content.
        self.set_frame_end(line_stop);
    }

    /// Appends the cursor's remaining line to a code block's literal.
    fn append_code_rest(
        &mut self,
        id: NodeId,
        cursor: &Cursor<'_>,
        line_offset: usize,
        line_stop: usize,
        next_line_start: usize,
    ) {
        let source = self.src;
        let from = line_offset + cursor.pos();
        let slice = self.line_is_src && cursor.rest_is_slice();
        let rebuilt = (!slice).then(|| String::from_utf8_lossy(&cursor.rest()).into_owned());
        for frame in self.open.iter_mut().rev() {
            if frame.id == id {
                if let OpenKind::CodeBlock {
                    literal, fenced, ..
                } = &mut frame.kind
                {
                    literal.push_line(source, from, cursor.rest_len(), rebuilt.as_deref());
                    // A fenced block's span covers its literal's line ends,
                    // but only at the document's end, where the flow's
                    // final newline belongs to the unclosed fence; a fence
                    // that stops mid-document ends at its last line's char
                    // end. An indented block's span always ends at its last
                    // content char, and a blank line adds nothing.
                    if *fenced {
                        frame.end_offset = if next_line_start == self.src.len() {
                            next_line_start
                        } else {
                            line_stop
                        };
                    } else if cursor.rest_len() > 0 {
                        frame.end_offset = line_stop;
                    }
                    return;
                }
            }
        }
    }

    /// Appends the cursor's remaining line to an HTML block's literal.
    fn append_html_rest(&mut self, id: NodeId, cursor: &Cursor<'_>, line_offset: usize) {
        let source = self.src;
        let from = line_offset + cursor.pos();
        let slice = self.line_is_src && cursor.rest_is_slice();
        let rebuilt = (!slice).then(|| String::from_utf8_lossy(&cursor.rest()).into_owned());
        for frame in self.open.iter_mut().rev() {
            if frame.id == id {
                if let OpenKind::HtmlBlock { literal, .. } = &mut frame.kind {
                    literal.push_line(source, from, cursor.rest_len(), rebuilt.as_deref());
                    return;
                }
            }
        }
    }

    /// Extends the deepest frame's span to `end`.
    fn set_frame_end(&mut self, end: usize) {
        self.open.last_mut().unwrap().end_offset = end;
    }

    /// Writes one node's last-line-blank flag. The table reads as
    /// unset past its end, so only a set flag makes it grow.
    fn set_last_line_blank(&mut self, id: NodeId, blank: bool) {
        let index = id.index();
        match self.last_line_blank.get_mut(index) {
            Some(flag) => *flag = blank,
            None if blank => self.grow_last_line_blank(index),
            None => {}
        }
    }

    /// Sets the flag of node `index` past the end of the flags. They
    /// grow to room for a flag every eight bytes of source, more nodes
    /// than most documents make, so they seldom grow twice.
    #[cold]
    #[inline(never)]
    fn grow_last_line_blank(&mut self, index: usize) {
        let room = (index + 1).max(self.src.len() / 8 + 16);
        self.last_line_blank
            .reserve(room - self.last_line_blank.len());
        self.last_line_blank.resize(index + 1, false);
        self.last_line_blank[index] = true;
    }

    /// Records whether a node's last processed line was blank, clearing the
    /// flags of its ancestors. A blank line also marks the container's last
    /// child blank, which is how tight-versus-loose decisions see blank
    /// lines inside blocks that closed on the blank line. Block quotes,
    /// headings, thematic breaks, fenced code blocks and freshly opened
    /// empty list items are never counted as blank.
    ///
    /// `target` is the deepest open block, or a block that this line
    /// opened and closed again.
    fn update_last_line_blank(&mut self, target: NodeId, blank: bool) {
        let top = self.open.len() - 1;
        let open = self.open[top].id == target;
        if blank {
            if let Some(&last) = self.arena.children(target).last() {
                self.set_last_line_blank(last, true);
            }
        }
        let flag = blank
            && match self.arena.kind(target) {
                Node::BlockQuote | Node::Heading(_) | Node::ThematicBreak => false,
                Node::CodeBlock(data) => !data.fenced,
                Node::HtmlBlock(data) => data.kind >= 6,
                // An item just opened on a blank-content line does not
                // count as blank.
                Node::Item(_) => !open || self.open[top].start_line != self.line_number,
                _ => true,
            };
        self.set_last_line_blank(target, flag);
        // The node's ancestors are never blank. Each line leaves at most
        // one flag set on the open stack, its target's, so there is one
        // to clear at most.
        if let Some(frame) = self.blank_open.and_then(|at| self.open.get(at)) {
            if frame.id != target {
                self.set_last_line_blank(frame.id, false);
            }
        }
        self.blank_open = (flag && open).then_some(top);
    }

    /// Closes frames from `depth` to the end of the open stack, each at its
    /// own recorded end (see `close_last`).
    fn close_from(&mut self, depth: usize) {
        while self.open.len() > depth.max(1) {
            self.close_last(None);
        }
    }

    /// Closes the deepest open block, finalizing it. `line_stop` is the
    /// current line's char end; when given, the frame's end is at least
    /// that, because the frame consumed the line itself (a closing fence,
    /// a setext underline). When `None`, the frame keeps its own recorded
    /// end: the char end of the last line its subtree consumed, which a
    /// blank or sibling line must not extend. Either way, the closed
    /// frame's end raises its parent's recorded end, so a container's end
    /// covers its last consumed descendant line.
    fn close_last(&mut self, line_stop: Option<usize>) {
        let mut frame = self.open.pop().expect("the document frame stays open");
        if matches!(frame.kind, OpenKind::Extension { .. }) {
            self.extension_frames.pop();
        }
        // The span an extension's close hook left on its block, joined
        // with the block's own lines below.
        let mut widened: Option<Span> = None;
        if let Some(line_stop) = line_stop {
            frame.end_offset = line_stop.max(frame.end_offset);
        }
        let end = frame.end_offset;
        match &mut frame.kind {
            OpenKind::Paragraph { text, map, .. } => {
                // A text that is a stretch of the source maps by its
                // start; any other maps through its line anchors.
                let base = frame.start_offset;
                let (mut text, map_id) = (text.take(), map.take());
                // Only a text that starts like a definition goes to the
                // scanner, and only then does a map leave the pool (the
                // extraction needs `&mut self`).
                let consumed = if text.starts_with('[') {
                    let map = map_id.map(|id| std::mem::take(self.text_maps.get_mut(id)));
                    let span_map = match &map {
                        Some(map) => SpanMap::Anchors(map),
                        None => SpanMap::Linear(base),
                    };
                    let consumed = self.extract_link_defs(&text, span_map);
                    if let (Some(id), Some(map)) = (map_id, map) {
                        *self.text_maps.get_mut(id) = map;
                    }
                    consumed
                } else {
                    0
                };
                if consumed == text.len() {
                    if let Some(id) = map_id {
                        self.text_maps.release(id);
                    }
                    self.remove_last_child_of_parent(frame.id);
                    self.definitions_closed();
                } else {
                    // The map shifts so it covers exactly the bytes the
                    // remaining text child holds, which is what the
                    // inline phase's cell offsets index into.
                    let text_span = match map_id {
                        Some(id) => {
                            let map = self.text_maps.get_mut(id);
                            map.shift(consumed);
                            map.map_span(0, text.len() - consumed)
                        }
                        None => Span::new(base + consumed, base + text.len()),
                    };
                    gathered::drop_front(&mut text, consumed);
                    // Without the definitions, the paragraph starts at
                    // its own text.
                    frame.start_offset = text_span.start;
                    let text_id = self.arena.alloc(Node::Text(text), text_span);
                    if let Some(id) = map_id {
                        self.text_maps.assign(text_id, id);
                    }
                    self.arena.push_only_child(frame.id, text_id);
                }
            }
            OpenKind::CodeBlock {
                fenced: false,
                literal,
                ..
            } => {
                // Remove trailing blank lines: walk back over spaces, tabs
                // and line ends to the last real byte, then cut at the next
                // line end and re-add one, as the reference finalize does.
                let mut text = literal.take();
                let mut end = text.len();
                while end > 0 && matches!(text.as_bytes()[end - 1], b' ' | b'\t' | b'\r' | b'\n') {
                    end -= 1;
                }
                if end == 0 {
                    self.remove_last_child_of_parent(frame.id);
                } else {
                    // The first line end at or after the last real byte
                    // marks the start of the trailing blank lines.
                    let cut = text.as_bytes()[end..]
                        .iter()
                        .position(|&b| b == b'\n' || b == b'\r')
                        .map_or(text.len(), |pos| end + pos);
                    // The cut leaves the line end the literal had there
                    // when it is a `\n`, so a borrowed literal stays
                    // borrowed.
                    if text.as_bytes().get(cut) == Some(&b'\n') {
                        gathered::truncate(&mut text, cut + 1);
                    } else {
                        let owned = text.to_mut();
                        owned.truncate(cut);
                        owned.push('\n');
                    }
                    self.set_code_block(
                        frame.id,
                        CodeBlockData {
                            fenced: false,
                            fence_char: 0,
                            info: None,
                            literal: text,
                        },
                    );
                }
            }
            OpenKind::CodeBlock {
                fenced: true,
                fence_char,
                literal,
                ..
            } => {
                let (fence_char, mut text) = (*fence_char, literal.take());
                // The literal's first line is the opening fence's info
                // string: HTML-unescaped, trimmed, then backslash-unescaped.
                let end = text.find('\n').unwrap_or(text.len());
                let info = decode_info_string(&text[..end]).map(|info| match &text {
                    Cow::Borrowed(whole) => gathered::within(&info, whole)
                        .map_or_else(|| Cow::Owned(info.into_owned()), Cow::Borrowed),
                    Cow::Owned(_) => Cow::Owned(info.into_owned()),
                });
                let len = text.len();
                gathered::drop_front(&mut text, (end + 1).min(len));
                self.set_code_block(
                    frame.id,
                    CodeBlockData {
                        fenced: true,
                        fence_char,
                        info,
                        literal: text,
                    },
                );
            }
            OpenKind::HtmlBlock { kind, literal } => {
                let (kind, text) = (*kind, literal.take());
                self.arena.set_kind(
                    frame.id,
                    Node::HtmlBlock(Box::new(HtmlBlockData {
                        kind,
                        literal: text,
                    })),
                );
            }
            OpenKind::List { .. } => {
                self.finalize_list_tightness(frame.id);
            }
            OpenKind::Extension { index, state } => {
                let mut state = state.take().expect("an extension frame carries its state");
                let extensions = self.extensions.unwrap();
                let mut ctx = crate::extension::CloseCtx {
                    arena: &mut self.arena,
                    node: frame.id,
                    start_offset: frame.start_offset,
                    end_offset: end,
                };
                extensions[*index].close(state.as_mut(), &mut ctx);
                // A close hook may widen its block's span — a
                // description item that took the paragraph before it
                // as its term starts there — and the block's own lines
                // join that.
                widened = Some(self.arena.span(frame.id));
            }
            _ => {}
        }
        if let Some(parent) = self.open.last_mut() {
            parent.end_offset = parent.end_offset.max(end);
        }
        self.arena
            .set_span(frame.id, Span::new(frame.start_offset, end));
        if let Some(span) = widened {
            self.arena.extend_span(frame.id, span);
        }
    }

    /// Records, for looseness, that a paragraph of link reference
    /// definitions just closed directly inside a list item and left no
    /// node. A definition is a leaf block (specification section 4.7), so
    /// a blank line between it and another block of the item makes the
    /// list loose, as in the specification and commonmark.js; cmark
    /// counts it only sometimes (decision 0071). The block before it is
    /// the item's last child now; a block after it is checked line by
    /// line in `track_definitions`.
    fn definitions_closed(&mut self) {
        let depth = self.open.len() - 1;
        let item = self.open[depth].id;
        if !matches!(self.open[depth].kind, OpenKind::Item { .. }) {
            return;
        }
        if let Some(before) = self.arena.last_child(item) {
            if self.ends_with_blank_line(before) {
                self.mark_item_loose(item);
            }
            // The definitions are the item's last block now, and they
            // did not end with a blank line: a blank line before them
            // is inside the item, not at its end, so it loosens no list
            // around this one. A blank line after them sets the flags
            // again when it lands.
            let mut id = before;
            loop {
                if let Some(flag) = self.last_line_blank.get_mut(id.index()) {
                    *flag = false;
                }
                match self.arena.kind(id) {
                    Node::List(_) | Node::Item(_) => match self.arena.last_child(id) {
                        Some(child) => id = child,
                        None => break,
                    },
                    _ => break,
                }
            }
        }
        let children = self.arena.children(item).len();
        self.definition_tail = Some(DefinitionTail {
            depth,
            item,
            children,
            blank: false,
        });
    }

    /// Follows the item whose last block was a paragraph of definitions
    /// (see `definitions_closed`) after a line: a blank line is the gap,
    /// and a block the item gains after a gap makes the list loose. A
    /// block without a gap, or the item closing, ends the watch.
    #[inline]
    fn track_definitions(&mut self, blank: bool) {
        let Some(tail) = &mut self.definition_tail else {
            return;
        };
        let (item, gap) = (tail.item, tail.blank);
        let open = self
            .open
            .get(tail.depth)
            .is_some_and(|frame| frame.id == item);
        let grew = self.arena.children(item).len() > tail.children;
        tail.blank |= blank;
        if !open || grew {
            self.definition_tail = None;
        }
        if open && grew && gap {
            self.mark_item_loose(item);
        }
    }

    /// Marks a list item as holding two blocks with a blank line between
    /// them where one of them left no node, for its list's tightness.
    fn mark_item_loose(&mut self, item: NodeId) {
        if self.loose_items.len() <= item.index() {
            self.loose_items.resize(item.index() + 1, false);
        }
        self.loose_items[item.index()] = true;
    }

    /// Removes a node from its parent's children (the parent is the frame
    /// just below the closed one, or the document root).
    fn remove_last_child_of_parent(&mut self, id: NodeId) {
        let parent = self
            .open
            .last()
            .expect("the document frame remains open")
            .id;
        if let Some(last) = self.arena.last_child(parent) {
            if last == id {
                self.arena.pop_child(parent);
                // An item whose only block was a paragraph of definitions
                // did not begin blank, though it has no child now.
                if let Some(Frame {
                    kind: OpenKind::Item { held, .. },
                    ..
                }) = self.open.last_mut()
                {
                    *held = true;
                }
            }
        }
    }

    /// Computes a list's tightness from its items' blank-line flags: a list
    /// is loose when a non-final item ends with a blank line, or when any
    /// item but the last, or any child of an item but the last child of the
    /// last item, ends with a blank line.
    fn finalize_list_tightness(&mut self, list_id: NodeId) {
        let items = self.arena.children(list_id);
        let mut tight = true;
        'items: for (index, &item) in items.iter().enumerate() {
            let item_has_next = index + 1 < items.len();
            if self.loose_items.get(item.index()).copied().unwrap_or(false) {
                tight = false;
                break;
            }
            if item_has_next && self.is_last_line_blank(item) {
                tight = false;
                break;
            }
            let subs = self.arena.children(item);
            for (sub_index, &sub) in subs.iter().enumerate() {
                let sub_has_next = sub_index + 1 < subs.len();
                if (item_has_next || sub_has_next) && self.ends_with_blank_line(sub) {
                    tight = false;
                    break 'items;
                }
            }
        }
        if let Node::List(data) = self.arena.kind_mut(list_id) {
            data.tight = tight;
        }
    }

    /// Reads a node's last-line-blank flag.
    fn is_last_line_blank(&self, id: NodeId) -> bool {
        self.last_line_blank
            .get(id.index())
            .copied()
            .unwrap_or(false)
    }

    /// Whether the block ends with a blank line, following the last-child
    /// chain through lists and items.
    fn ends_with_blank_line(&self, id: NodeId) -> bool {
        let mut id = id;
        loop {
            if self.is_last_line_blank(id) {
                return true;
            }
            match self.arena.kind(id) {
                Node::List(_) | Node::Item(_) => match self.arena.last_child(id) {
                    Some(child) => id = child,
                    None => return false,
                },
                _ => return false,
            }
        }
    }

    /// Extracts the link reference definitions at the start of a
    /// paragraph's text, recording them and returning the consumed byte
    /// count. Only whitespace may separate consecutive definitions; the
    /// first non-definition text stops the scan.
    fn extract_link_defs(&mut self, text: &str, map: SpanMap<'_>) -> usize {
        let mut consumed = 0usize;
        #[cfg(feature = "_raw-def-labels")]
        let mut anchor_cursor = 0usize;
        loop {
            // Each line comes without its indentation, so what can stand
            // before the next definition is a line that an extension's
            // hook consumed whole.
            let rest = text.as_bytes()[consumed..].iter();
            let skip = rest.take_while(|&&byte| byte == b'\n').count();
            let Some(scanned) = leaf::scan_link_def(&text[consumed + skip..]) else {
                break;
            };
            let buf_start = consumed + skip;
            let buf_end = buf_start + scanned.consumed;
            let consumed_len = scanned.consumed;
            // The fields borrow the source where the paragraph's text
            // does and cleaning changed nothing.
            let source = self.src;
            let def = LinkDef {
                label: gathered::rebase(Cow::Borrowed(scanned.label), source),
                destination: gathered::rebase(crate::inline::unescape(scanned.destination), source),
                title: scanned
                    .title
                    .map(crate::inline::clean_title)
                    .map(|title| gathered::rebase(title, source)),
            };
            // The definition's span: the scanned buffer bytes mapped back
            // to the source, then trimmed of the line ending the scan
            // consumed so the span stops at the line's last byte.
            let mut span = map.map_span(buf_start, buf_end);
            while span.end > span.start
                && matches!(
                    self.src.as_bytes().get(span.end - 1),
                    Some(b'\n') | Some(b'\r')
                )
            {
                span.end -= 1;
            }
            self.defs.push(SpannedDef {
                span,
                def: def.clone(),
                titled: scanned.titled,
            });
            #[cfg(feature = "_raw-def-labels")]
            {
                let raw_label = if scanned.raw_label.as_bytes().contains(&b'\n') {
                    rebuild_multiline_raw_label(
                        scanned.raw_label,
                        buf_start,
                        map,
                        source,
                        &mut anchor_cursor,
                    )
                } else if scanned.raw_label == scanned.label {
                    def.label.clone()
                } else {
                    gathered::rebase(Cow::Borrowed(scanned.raw_label), source)
                };
                self.raw_def_labels.push(raw_label);
            }
            #[cfg(feature = "_incremental-seam")]
            let populate_local = !self.skip_local_link_defs;
            #[cfg(not(feature = "_incremental-seam"))]
            let populate_local = true;
            if populate_local {
                let key = normalize_label(&def.label);
                if let std::collections::hash_map::Entry::Vacant(e) = self.link_defs.entry(key) {
                    e.insert(def);
                }
            }
            consumed += skip + consumed_len;
        }
        consumed
    }
}

#[cfg(feature = "_raw-def-labels")]
#[cold]
#[inline(never)]
fn rebuild_multiline_raw_label<'a>(
    raw_label: &str,
    buf_start: usize,
    map: SpanMap<'_>,
    source: &'a str,
    anchor_cursor: &mut usize,
) -> Cow<'a, str> {
    let SpanMap::Anchors(anchors) = map else {
        return gathered::rebase(Cow::Borrowed(raw_label), source);
    };
    let label_buf_start = buf_start + 1;
    let bytes = raw_label.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut line_start = 0usize;
    let mut i = 0usize;
    while i <= bytes.len() {
        if i == bytes.len() || bytes[i] == b'\n' {
            if line_start > 0 {
                out.push('\n');
                if let Some((ws_from, ws_to)) =
                    anchors.leading_ws_at_cursor(label_buf_start + line_start, anchor_cursor)
                {
                    if let Some(ws) = source.get(ws_from..ws_to) {
                        out.push_str(ws);
                    }
                }
            }
            out.push_str(&raw_label[line_start..i]);
            line_start = i + 1;
        }
        i += 1;
    }
    Cow::Owned(out)
}

/// Whether a line whose first byte past its indentation is `first` can
/// start a block quote, a heading of either kind, a fenced code block,
/// an HTML block, a thematic break or a list item. Each of their
/// scanners turns down every other byte at once; asking here first
/// spares a line of text all of them.
fn may_start_block(first: u8) -> bool {
    matches!(
        first,
        b'>' | b'#' | b'`' | b'~' | b'<' | b'=' | b'-' | b'*' | b'_' | b'+' | b'0'..=b'9'
    )
}

/// Decodes a fenced code block's info string: backslash escapes and
/// character references, then trimming. Empty results become `None`.
fn decode_info_string(raw: &str) -> Option<Cow<'_, str>> {
    // The trim follows the reference's `cmark_isspace`, whose class is
    // the spec's whitespace definition: vertical tab and form feed are
    // whitespace and trim away. It comes last, as the reference's does,
    // so whitespace a character reference stands for goes too.
    let is_space = |c: char| matches!(c, ' ' | '\t' | '\x0B' | '\x0C' | '\r' | '\n');
    let info = match crate::inline::unescape(raw) {
        Cow::Borrowed(info) => Cow::Borrowed(info.trim_matches(is_space)),
        Cow::Owned(info) => Cow::Owned(info.trim_matches(is_space).to_owned()),
    };
    (!info.is_empty()).then_some(info)
}

/// Normalizes a link label: Unicode case folding with ASCII whitespace
/// runs collapsed to a single space, as the reference parser does.
pub fn normalize_label(label: &str) -> String {
    let mut out = String::new();
    normalize_label_into(label, &mut out);
    out
}

/// Resolves a link label's escapes and character references, by the rules
/// a destination or a title is read by: an escaped `&` starts no
/// reference, and a backslash before anything but ASCII punctuation is
/// itself.
#[must_use]
pub fn decode_label(label: &str) -> String {
    crate::inline::unescape(label).into_owned()
}

/// Writes the normalized form of `label` into `out`, which is cleared
/// first; reuse the buffer to skip the allocation per lookup.
pub(crate) fn normalize_label_into(label: &str, out: &mut String) {
    out.clear();
    let mut pending_ws = false;
    for ch in label.chars() {
        // The reference's label whitespace is `cmark_isspace`, whose
        // class is the spec's whitespace definition: vertical tab and
        // form feed are whitespace in a label too.
        if matches!(ch, ' ' | '\t' | '\x0B' | '\x0C' | '\n' | '\r') {
            pending_ws = true;
            continue;
        }
        if pending_ws && !out.is_empty() {
            out.push(' ');
        }
        pending_ws = false;
        if ch.is_ascii() {
            // ASCII folds to its lowercase; no override touches it.
            out.push(ch.to_ascii_lowercase());
            continue;
        }
        let overrides = crate::inline::fold::FOLD_OVERRIDES;
        if let Ok(idx) = overrides.binary_search_by(|(cp, _)| (*cp).cmp(&(ch as u32))) {
            out.push_str(overrides[idx].1);
        } else {
            out.extend(ch.to_lowercase());
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Scratch {
    /// Total heap backing capacity retained by this parser scratch, in bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        let total = self
            .arena
            .retained_bytes()
            .saturating_add(
                self.open
                    .capacity()
                    .saturating_mul(core::mem::size_of::<Frame<'static>>()),
            )
            .saturating_add(
                self.last_line_blank
                    .capacity()
                    .saturating_mul(core::mem::size_of::<bool>()),
            )
            .saturating_add(
                self.loose_items
                    .capacity()
                    .saturating_mul(core::mem::size_of::<bool>()),
            )
            .saturating_add(self.text_maps.retained_bytes())
            .saturating_add(
                self.extension_frames
                    .capacity()
                    .saturating_mul(core::mem::size_of::<usize>()),
            )
            .saturating_add(
                self.defs
                    .capacity()
                    .saturating_mul(core::mem::size_of::<SpannedDef<'static>>()),
            )
            .saturating_add(
                self.problems
                    .capacity()
                    .saturating_mul(core::mem::size_of::<crate::problems::Problem>()),
            )
            .saturating_add(self.inline.retained_bytes())
            .saturating_add(self.join.capacity())
            .saturating_add(
                self.leaves
                    .capacity()
                    .saturating_mul(core::mem::size_of::<NodeId>()),
            )
            .saturating_add(
                self.marked
                    .capacity()
                    .saturating_mul(core::mem::size_of::<NodeId>()),
            )
            .saturating_add(
                self.deferred
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u64>()),
            );
        #[cfg(feature = "native-gfm")]
        let total = total.saturating_add(self.tables.retained_bytes());
        total
    }
}
