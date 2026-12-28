//! The zMark CommonMark writer: serializes a parsed document tree back to
//! normalized CommonMark source.
//!
//! The writer walks the arena tree the parser produced and emits normalized
//! Markdown: ATX headings, `-` bullets, fenced code blocks, inline links and
//! images, and conservative escaping, so that re-parsing the output yields a
//! tree that renders to the same HTML as the original document.
//!
//! Scope: the seventeen core node kinds, and, through
//! [`to_common_mark_with`], the syntax of every built-in extension. A
//! node of an extension the writer has no rule for (a loaded or host
//! extension) is copied from its source span, so no text is lost; see
//! decision 0058.

mod syntax;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{AttrValue, ExtNode, Options};
use zmark_core::node::{CodeBlockData, HtmlBlockData, Node, SpannedDef};
use zmark_core::parser::{Document, parse_document};
use zmark_core::unicode::{is_punct_or_symbol, is_space};

use syntax::{Builtin, Enclosing, Escapes, Syntax};

/// Serializes `document` back to normalized CommonMark source.
///
/// The output is deterministic: the same tree always serializes to the same
/// text. It ends with a single newline after the last block, and every link
/// reference definition the document carries is re-emitted in
/// `[label]: destination "title"` form: one that stands directly in a list
/// item in that item, where it decides whether the list is loose, and the
/// rest at the end.
///
/// This form knows only the core syntax: extension nodes fall back to
/// their children, and text is escaped for plain CommonMark. A document
/// parsed with extensions goes through [`to_common_mark_with`].
#[must_use]
pub fn to_common_mark(document: &Document<'_>) -> String {
    write(document, None, None, &[])
}

/// Serializes `document`, parsed from `source` with `options`, back to
/// normalized Markdown that the same options parse to the same HTML.
///
/// Every built-in extension's nodes are written in that extension's own
/// syntax, and text is escaped against every registered built-in's
/// syntax as well as the core's. A node owned by any other extension
/// is copied from `source` by its span. `source` must be the text the
/// document was parsed from.
///
/// The output is checked: it is parsed again, and a top-level block
/// that does not read back the same is written more cautiously, then
/// copied from `source`. When nothing else reads back the same, the
/// result is `source` itself. Checking costs one parse of the output
/// per pass, at most four passes; [`to_common_mark_unverified`] skips
/// it.
#[must_use]
pub fn to_common_mark_with(document: &Document<'_>, source: &str, options: &Options) -> String {
    let roots = document.arena.children(document.root).len();
    let mut modes = vec![Mode::Write(Trigger::Edges); roots];
    // Each pass parses its output again and compares the top-level
    // blocks with the document's. A block that reads differently is
    // written more cautiously in the next pass, and copied from the
    // source in the last; if even that fails, the source is returned.
    let tiers = [
        Mode::Write(Trigger::Raw),
        Mode::Write(Trigger::Escaped),
        Mode::Copy,
    ];
    for tier in 0..=tiers.len() {
        let out = write(document, Some(source), Some(options), &modes);
        let Some(range) = mismatch(document, &out, options) else {
            return out;
        };
        let Some(&next) = tiers.get(tier) else {
            break;
        };
        for mode in &mut modes[range] {
            if *mode < next {
                *mode = next;
            }
        }
    }
    with_last_line_ended(source)
}

/// `source` with a line ending after its last line, when it has a line.
fn with_last_line_ended(source: &str) -> String {
    let mut out = source.to_owned();
    if !matches!(source.chars().last(), None | Some('\n')) {
        out.push('\n');
    }
    out
}

/// Serializes `document` as [`to_common_mark_with`] does, in one pass
/// and without checking the output. The extension syntax a writer
/// cannot express unambiguously, such as a delimiter character next to
/// a run of the same character, can then read back differently.
#[must_use]
pub fn to_common_mark_unverified(
    document: &Document<'_>,
    source: &str,
    options: &Options,
) -> String {
    write(document, Some(source), Some(options), &[])
}

/// How the writer writes one top-level block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Mode {
    /// In normalized form, with extension delimiter characters in text
    /// written the way the trigger says.
    Write(Trigger),
    /// Copied from the source.
    Copy,
}

/// The range of the document's top-level blocks that `written`, parsed
/// with `options`, does not reproduce, or `None` when it reproduces
/// them all. Blocks are compared from both ends; whatever lies between
/// the matching prefix and the matching suffix is the range.
fn mismatch(
    document: &Document<'_>,
    written: &str,
    options: &Options,
) -> Option<std::ops::Range<usize>> {
    let again = zmark_core::parser::parse_with(written, options);
    let tokens = |doc: &Document<'_>| -> Vec<Vec<Token>> {
        doc.arena
            .children(doc.root)
            .iter()
            .map(|&id| {
                let mut tokens = Vec::new();
                push_tokens(&doc.arena, id, &mut tokens);
                tokens
            })
            .collect()
    };
    let before = tokens(document);
    let after = tokens(&again);
    if before == after {
        return None;
    }
    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let room = before.len().min(after.len()) - prefix;
    let suffix = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    let end = before.len() - suffix;
    if prefix < end {
        return Some(prefix..end);
    }
    // Blocks were added or merged between two that match: the blocks on
    // either side of the seam are the suspects.
    Some(prefix.saturating_sub(1)..(prefix + 1).min(before.len()))
}

fn write(
    document: &Document<'_>,
    source: Option<&str>,
    options: Option<&Options>,
    modes: &[Mode],
) -> String {
    let syntax = options.map(Syntax::new).unwrap_or_default();
    let escapes = syntax.escapes();
    let mut defs_by_start: Vec<usize> = (0..document.defs.len()).collect();
    defs_by_start.sort_by_key(|&at| document.defs[at].span.start);
    let written_from = source.map_or(document.arena.span(document.root).end, str::len);
    let mut writer = Writer {
        arena: &document.arena,
        root: document.root,
        out: String::new(),
        source,
        line_starts: source.map(line_starts).unwrap_or_default(),
        syntax,
        escapes,
        defs: &document.defs,
        defs_by_start,
        def_written: vec![false; document.defs.len()],
        floor: 0,
        enclosing: Enclosing::default(),
        segments: vec![Segment {
            parent: 0,
            text: String::new(),
            len: 0,
            solid: 0,
        }],
        chain: Vec::new(),
        spare: SPARE + SPARE_PER_BYTE * written_from,
        item_defs: None,
        tail: Tail::Closed,
        last_top: 0,
        memo: RefCell::new(Memo::new(document.arena.len())),
    };
    writer.run(document.root, modes);
    let rest: Vec<usize> = (0..document.defs.len())
        .filter(|&index| !writer.def_written[index])
        .collect();
    if !rest.is_empty() {
        // Raw HTML still open at the document's own level takes every
        // line after it: the definitions go before it.
        let after = match document.arena.children(document.root).last() {
            Some(&last)
                if writer.leaves_html_open(ROOT)
                    && matches!(document.arena.kind(last), Node::HtmlBlock(_)) =>
            {
                writer.out.split_off(writer.last_top)
            }
            _ => String::new(),
        };
        if !writer.out.is_empty() && after.is_empty() && !writer.leaves_html_open(ROOT) {
            writer.out.push('\n');
        }
        for index in rest {
            writer.write_def(&document.defs[index], ROOT, false);
        }
        if !after.is_empty() {
            writer.out.push('\n');
            writer.out.push_str(&after);
        }
    }
    writer.out
}

/// The byte offset where each line of `source` starts. A line ends at a
/// line feed, a carriage return, or the two together, as the parser has
/// it.
fn line_starts(source: &str) -> Vec<usize> {
    let bytes = source.as_bytes();
    let ends = |at: usize| match bytes[at] {
        b'\n' => true,
        b'\r' => bytes.get(at + 1) != Some(&b'\n'),
        _ => false,
    };
    let after = (0..bytes.len()).filter(|&at| ends(at)).map(|at| at + 1);
    std::iter::once(0).chain(after).collect()
}

/// The lines of `text`, a piece of the source, without their ends. Text
/// that ends in a line end has an empty last line.
fn split_lines(text: &str) -> Vec<&str> {
    let starts = line_starts(text);
    let ends = starts.iter().skip(1).copied().chain([text.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| text[start..end].trim_end_matches(['\n', '\r']))
        .collect()
}

/// Whether sibling blocks inside a container are separated by blank lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sep {
    /// A blank line between sibling blocks.
    Blank,
    /// No blank line: the blocks of one tight list item.
    Tight,
}

/// The character-class context the escaper and the emphasis writer track at
/// each position.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    /// The start or end of the rendered content: behaves like whitespace for
    /// the flanking rules.
    Edge,
    /// Unicode whitespace.
    Ws,
    /// Unicode punctuation or symbol.
    Punct,
    /// Anything else: letters, digits and the rest.
    Other,
}

fn class_of(c: char) -> Class {
    if is_punct_or_symbol(c) {
        Class::Punct
    } else if is_space(c) {
        Class::Ws
    } else {
        Class::Other
    }
}

impl Class {
    /// The whitespace-like view used by the flanking rules, where line edges
    /// count as whitespace.
    fn as_ws(self) -> Class {
        match self {
            Class::Edge => Class::Ws,
            other => other,
        }
    }
}

/// The widths (1 for emphasis, 2 for strong) of the nested emphasis
/// nodes in a run of same-character delimiters, outermost first, kept
/// as far as the writer asks about them: whether the run splits the
/// canonical way.
///
/// A fully matched run of n characters splits from the inside out into
/// pairs that close as strong, with a leftover single character
/// wrapping them as emphasis: outermost first, an optional 1 and then
/// 2s. So a run is canonical exactly when every width after the first
/// is 2, which one flag records however long the run grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chain {
    /// Every width after the first is 2.
    rest_two: bool,
}

impl Chain {
    /// A run of one node.
    const ONE: Chain = Chain { rest_two: true };

    /// The run with a node of `width` nested inside its innermost one.
    fn then(self, width: u8) -> Chain {
        Chain {
            rest_two: self.rest_two && width == 2,
        }
    }

    /// Whether the run splits into its nodes the canonical way.
    fn canonical(self) -> bool {
        self.rest_two
    }
}

/// A run of same-character emphasis delimiters at one boundary: the
/// character, the nested emphasis nodes (see [`Chain`]), and, for a
/// closing run, the character that follows the outermost closer, which
/// decides whether a member may switch to the other marker character.
#[derive(Clone, Copy)]
struct Touch {
    ch: char,
    chain: Chain,
    after: Option<char>,
}

fn could_flank(c: char, prev: Class, next: Class) -> bool {
    let prev = prev.as_ws();
    let next = next.as_ws();
    let left = next != Class::Ws && (next != Class::Punct || prev != Class::Other);
    let right =
        prev != Class::Ws && (prev != Class::Punct || matches!(next, Class::Ws | Class::Punct));
    if c == '*' {
        left || right
    } else {
        let open = left && (!right || prev == Class::Punct);
        let close = right && (!left || next == Class::Punct);
        open || close
    }
}

/// A line prefix: the container markers and indentation every line of
/// a block starts with. Prefixes form a tree of segments, each level
/// adding one segment to its parent's, so a deeply nested block does
/// not copy every enclosing prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Prefix(usize);

/// The empty prefix of a top-level block.
const ROOT: Prefix = Prefix(0);

/// How many bytes of line prefixes a document is written with before the
/// lines that can do without theirs lose them: this many for each byte
/// of the source, and [`SPARE`] more.
///
/// A line that stands in its containers in the source has their markers
/// there, and its written prefix is at most a few times as long. Only a
/// line the source left bare can cost more than it brought: a lazy
/// continuation line, or a blank line in a list. Many of those under many
/// containers would write a text as long as the product of the two, so
/// past this allowance they are written as bare as they came (decision
/// 0094).
const SPARE_PER_BYTE: usize = 8;

/// See [`SPARE_PER_BYTE`].
const SPARE: usize = 64 * 1024;

/// One level's part of a [`Prefix`].
struct Segment {
    /// The enclosing level's segment; the root is its own parent.
    parent: usize,
    text: String,
    /// The length of the whole prefix, the enclosing levels' included.
    len: usize,
    /// The innermost segment, this one or an enclosing one, that is not
    /// all spaces: what a blank line's prefix needs to reach.
    solid: usize,
}

/// One line of an extension node copied from the source.
struct SourceLine<'s> {
    /// The line without the container prefix it carried.
    text: &'s str,
    /// The whole line, when it carried less than its block's prefix: a
    /// lazy continuation line.
    lazy: Option<&'s str>,
}

/// What the writer learns about inline nodes as it asks, kept so that
/// no question walks the same subtree twice. Each vector is indexed by
/// node.
struct Memo {
    /// The first character a node renders with, from [`Writer::boundary`].
    first: Vec<Option<Option<char>>>,
    /// The last character a node renders with.
    last: Vec<Option<Option<char>>>,
    /// Whether a node's rendered form ends with a line break.
    ends_line: Vec<Option<bool>>,
    /// The answer of [`Writer::descendant_opener_after_content`].
    opener: Vec<Option<bool>>,
    /// The answers of [`Writer::starts_empty`], for the few lists asked
    /// about.
    starts_empty: HashMap<NodeId, bool>,
}

impl Memo {
    fn new(nodes: usize) -> Memo {
        Memo {
            first: vec![None; nodes],
            last: vec![None; nodes],
            ends_line: vec![None; nodes],
            opener: vec![None; nodes],
            starts_empty: HashMap::new(),
        }
    }
}

/// A container the block writer is partway through. The writer keeps
/// these on an explicit stack rather than recursing, so nesting depth
/// costs heap, not call stack.
enum Frame {
    /// A run of sibling blocks: the children of `parent`.
    Blocks(Siblings),
    /// The items of a list.
    List(Items),
    /// The items of a description list.
    Descriptions(Descriptions),
}

impl Frame {
    /// The children of `parent`, inside a container below the top level.
    fn blocks(parent: NodeId, lp: Prefix, flp: Prefix, sep: Sep) -> Frame {
        Frame::item_blocks(parent, lp, flp, sep, Vec::new())
    }

    /// The children of a list item, with `defs`, the link reference
    /// definitions that stand directly in the item, written among them
    /// in source order.
    fn item_blocks(parent: NodeId, lp: Prefix, flp: Prefix, sep: Sep, defs: Vec<usize>) -> Frame {
        Frame::Blocks(Siblings {
            parent,
            lp,
            flp,
            sep,
            top: false,
            index: 0,
            written: 0,
            defs: defs.into_iter(),
            prev_def: false,
            prev_para: false,
            prev_marker: None,
        })
    }
}

/// Sibling blocks being written. `lp` prefixes every line, `flp` the
/// first block's first line (a list item's marker line).
struct Siblings {
    parent: NodeId,
    lp: Prefix,
    flp: Prefix,
    sep: Sep,
    /// The document's own blocks, which the modes apply to.
    top: bool,
    /// The next block to write.
    index: usize,
    /// How many blocks and definitions are written.
    written: usize,
    /// The definitions still to write among the blocks, by index into
    /// the document's definitions, in source order (a list item's own).
    defs: std::vec::IntoIter<usize>,
    /// The last thing written is a definition.
    prev_def: bool,
    /// The previous block is a paragraph.
    prev_para: bool,
    /// The marker of the previous block, when it is a list.
    prev_marker: Option<(bool, char)>,
}

/// A list being written, with the marker character it uses.
struct Items {
    list: NodeId,
    ordered: bool,
    start: u64,
    tight: bool,
    marker: char,
    /// Write the items' text four columns in: what follows the list is
    /// indented itself, and must not read as part of the last item.
    wide: bool,
    lp: Prefix,
    flp: Prefix,
    /// The next item to write.
    index: usize,
}

/// A description list being written: the item and the part of it that
/// come next, and the prefix of the next line written for the item.
struct Descriptions {
    list: NodeId,
    lp: Prefix,
    flp: Prefix,
    item: usize,
    part: usize,
    started: bool,
    first: Prefix,
}

/// What one step of a frame leaves to do.
enum Step {
    /// The frame is finished.
    Done,
    /// The frame has more to write.
    Next,
    /// The frame has more to write after the container it opened.
    Enter(Frame),
}

/// Where a run of inline content sits, which decides how it is
/// written: `prev0` classifies the character before the first node
/// and `prev_delim` reports that it is an emphasis delimiter
/// character; `touch` is the same-character delimiter run opening at
/// the first node's position, `close_touch` the run closing at the
/// last node's position; `close` is the enclosing delimiter that
/// follows the last node; `at_start` reports that the position opens a
/// line; and `single_line` forbids real line breaks (ATX heading
/// content).
#[derive(Clone, Copy)]
struct Context {
    prev0: Class,
    prev_delim: bool,
    touch: Option<Touch>,
    close_touch: Option<Touch>,
    close: Option<char>,
    at_start: bool,
    single_line: bool,
    /// The content is a link's: a link in it, which only an autolink can
    /// be, must stay one.
    in_link: bool,
    /// The content is an image's, which renders as its plain text.
    in_image: bool,
}

impl Context {
    /// The whole inline content of a leaf block.
    fn leaf(single_line: bool) -> Context {
        Context {
            prev0: Class::Edge,
            prev_delim: false,
            touch: None,
            close_touch: None,
            close: None,
            at_start: true,
            single_line,
            in_link: false,
            in_image: false,
        }
    }
}

/// What the writer writes after an inline node's children.
#[derive(Clone, Copy)]
enum Closing {
    /// An emphasis node's closer, in the character its opener used.
    Emphasis(char),
    /// A link's `](destination "title")`.
    Link,
    /// An extension span's closing delimiter.
    Delimiter(&'static str),
    /// Nothing: an extension node written as its children.
    Transparent,
}

/// A run of sibling inline nodes being written, kept on an explicit
/// stack like the block [`Frame`]s.
struct Inlines {
    ids: Vec<NodeId>,
    /// The autolink form of each node that has one.
    forms: Vec<Option<(String, bool)>>,
    /// The first and last character each node renders with.
    bounds: Vec<(Option<char>, Option<char>)>,
    /// The last character rendered before each node, when one is.
    before: Vec<Option<char>>,
    /// The first character rendered after each node, when one is.
    after: Vec<Option<char>>,
    cx: Context,
    line_start: bool,
    line_empty: bool,
    /// How many digits the line starts with, while it holds nothing
    /// else and they could still number a list item.
    digits: u8,
    prev_close: Option<char>,
    prev_was_delim: bool,
    /// The node being written.
    index: usize,
    /// What remains of that node once the run of its children, above
    /// this one on the stack, is written.
    open: Option<Closing>,
}

impl Inlines {
    /// Whether `out`, the block's text so far, is one raw HTML tag: a
    /// first line that ended here would open an HTML block.
    fn lone_tag(&self, arena: &Arena<'_>, out: &str) -> bool {
        let before = self.index.checked_sub(1).and_then(|at| self.ids.get(at));
        before.is_some_and(
            |&id| matches!(arena.kind(id), Node::InlineHtml(tag) if out == tag.as_ref()),
        )
    }

    /// The character before node `index`, classified.
    fn prev(&self, index: usize) -> Class {
        self.before[index].map_or(self.cx.prev0, class_of)
    }

    /// The character after node `index`.
    fn next(&self, index: usize) -> Option<char> {
        self.after[index].or(self.cx.close)
    }
}

/// What the last line written leaves open for the next one to continue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tail {
    /// Nothing that matters.
    Closed,
    /// An HTML block whose end condition no line met: a blank line would
    /// be one more line of its text, unless it ends a container the block
    /// is in. Its prefix tells.
    OpenHtml(Prefix),
}

struct Writer<'a, 's> {
    arena: &'a Arena<'a>,
    /// The document's root node.
    root: NodeId,
    out: String,
    /// The text the document was parsed from, when the caller gave it:
    /// the source of verbatim copies.
    source: Option<&'s str>,
    /// Where each line of the source starts.
    line_starts: Vec<usize>,
    /// The registered extensions, by name and by kind.
    syntax: Syntax,
    /// The characters text must escape for the registered built-ins.
    escapes: Escapes,
    /// The document's link reference definitions.
    defs: &'a [SpannedDef<'a>],
    /// The definitions' indexes, in the order of their spans' starts.
    defs_by_start: Vec<usize>,
    /// Which definitions were already written in place; the rest go
    /// at the end.
    def_written: Vec<bool>,
    /// The source offset where the block being written may start: the
    /// end of its previous sibling. Definitions after it belong to the
    /// gap before the block.
    floor: usize,
    /// The delimiter characters of the extension spans being written
    /// around the current inline content, which must stay escaped.
    enclosing: Enclosing,
    /// The segments of every line prefix in use (see [`Prefix`]).
    segments: Vec<Segment>,
    /// Scratch space for walking a prefix's segments.
    chain: Vec<usize>,
    /// How many more bytes of prefixes every line gets (see
    /// [`SPARE_PER_BYTE`]).
    spare: usize,
    /// The definitions that stand directly in each list item, found when
    /// the first item asks.
    item_defs: Option<HashMap<NodeId, Vec<usize>>>,
    /// What the last line written leaves open.
    tail: Tail,
    /// Where the last top-level block starts in the output.
    last_top: usize,
    memo: RefCell<Memo>,
}

impl<'a, 's> Writer<'a, 's> {
    /// Writes the document's blocks, `modes` saying how each top-level
    /// block is written (empty: every one in normalized form).
    fn run(&mut self, root: NodeId, modes: &[Mode]) {
        let mut stack = vec![Frame::Blocks(Siblings {
            parent: root,
            lp: ROOT,
            flp: ROOT,
            sep: Sep::Blank,
            top: true,
            index: 0,
            written: 0,
            defs: Vec::new().into_iter(),
            prev_def: false,
            prev_para: false,
            prev_marker: None,
        })];
        while let Some(mut frame) = stack.pop() {
            let step = match &mut frame {
                Frame::Blocks(siblings) => self.step_blocks(siblings, modes),
                Frame::List(items) => self.step_list(items),
                Frame::Descriptions(list) => self.step_descriptions(list),
            };
            match step {
                Step::Done => {}
                Step::Next => stack.push(frame),
                Step::Enter(inner) => {
                    stack.push(frame);
                    stack.push(inner);
                }
            }
        }
    }

    /// The prefix `prefix` followed by `text`.
    fn extend(&mut self, prefix: Prefix, text: &str) -> Prefix {
        if text.is_empty() {
            return prefix;
        }
        let at = self.segments.len();
        let enclosing = &self.segments[prefix.0];
        self.segments.push(Segment {
            parent: prefix.0,
            text: text.to_owned(),
            len: enclosing.len + text.len(),
            solid: if text.trim_end().is_empty() {
                enclosing.solid
            } else {
                at
            },
        });
        Prefix(at)
    }

    /// Fills `self.chain` with the segments of `prefix`, innermost first.
    fn walk(&mut self, prefix: Prefix) {
        self.chain.clear();
        let mut at = prefix.0;
        while at != ROOT.0 {
            self.chain.push(at);
            at = self.segments[at].parent;
        }
    }

    /// Writes `prefix`.
    fn push_prefix(&mut self, prefix: Prefix) {
        self.spare = self.spare.saturating_sub(self.segments[prefix.0].len);
        self.walk(prefix);
        for &at in self.chain.iter().rev() {
            self.out.push_str(&self.segments[at].text);
        }
    }

    /// Writes `prefix` before `line`, a line of a leaf block's literal
    /// text. Past the allowance a blank line gets no spaces that nothing
    /// follows: a list item holds a blank line at any indentation.
    fn push_literal_prefix(&mut self, prefix: Prefix, line: &str) {
        if self.spare > 0 || !line.trim_end_matches('\r').is_empty() {
            self.push_prefix(prefix);
            return;
        }
        self.push_prefix(Prefix(self.segments[prefix.0].solid));
        while self.out.ends_with(' ') {
            self.out.pop();
        }
    }

    /// Writes `prefix` before `line`, a paragraph's second or later line.
    /// Past the allowance the line goes without, as a lazy continuation
    /// line, unless it would open a block of its own there.
    fn push_continuation_prefix(&mut self, prefix: Prefix, line: &str) {
        if self.spare > 0 || !continues_lazily(line) {
            self.push_prefix(prefix);
        }
    }

    /// The bullet that `prefix` ends with, when it is a `-` or a `*`: a
    /// rule of the same character on its line would take it in.
    fn last_bullet(&self, prefix: Prefix) -> Option<char> {
        let marker = &self.segments[self.segments[prefix.0].solid].text;
        marker.chars().next().filter(|c| matches!(c, '-' | '*'))
    }

    /// Writes the next block of a run of siblings.
    fn step_blocks(&mut self, frame: &mut Siblings, modes: &[Mode]) -> Step {
        let arena = self.arena;
        let ids = arena.children(frame.parent);
        let next = ids.get(frame.index).copied();
        if let Some(&def) = frame.defs.as_slice().first() {
            let before = next.is_none_or(|id| self.defs[def].span.start < arena.span(id).start);
            if before {
                frame.defs.next();
                // Past the allowance a definition right after another
                // continues its paragraph, as it can in the source.
                let bare = frame.prev_def && self.spare == 0;
                if frame.written > 0 && frame.sep == Sep::Blank && !bare {
                    self.separator(frame.lp);
                }
                let first = if frame.written == 0 {
                    frame.flp
                } else {
                    frame.lp
                };
                frame.written += 1;
                frame.prev_def = true;
                frame.prev_para = false;
                frame.prev_marker = None;
                self.def_written[def] = true;
                self.write_def(&self.defs[def], first, bare);
                return Step::Next;
            }
        }
        let Some(id) = next else {
            if frame.top {
                self.escapes.trigger = Trigger::Edges;
            }
            return Step::Done;
        };
        let index = frame.index;
        if frame.written > 0 && frame.sep == Sep::Blank {
            self.separator(frame.lp);
        }
        let first = if frame.written == 0 {
            frame.flp
        } else {
            frame.lp
        };
        frame.written += 1;
        let adjacency = frame.prev_marker;
        if index > 0 {
            self.floor = arena.span(ids[index - 1]).end;
        }
        let after_para = frame.prev_para && frame.sep == Sep::Tight;
        let mode = if frame.top {
            modes.get(index).copied()
        } else {
            None
        };
        if frame.top {
            self.last_top = self.out.len();
        }
        frame.index += 1;
        frame.prev_def = false;
        frame.prev_para = matches!(arena.kind(id), Node::Paragraph);
        frame.prev_marker = self.list_marker(id, adjacency, mode == Some(Mode::Copy), first);
        if mode == Some(Mode::Copy) {
            self.escapes.trigger = Trigger::Edges;
            self.copy_block(id);
            self.tail = self.copied_tail(id);
            return Step::Next;
        }
        if let Some(Mode::Write(trigger)) = mode {
            self.escapes.trigger = trigger;
        }
        let mut step = self.block(id, frame.lp, first, after_para, frame.prev_marker);
        if let Step::Enter(Frame::List(items)) = &mut step {
            items.wide = ids.get(index + 1).is_some_and(|&next| {
                matches!(arena.kind(next), Node::HtmlBlock(data)
                    if data.literal.starts_with([' ', '\t']))
            });
        }
        step
    }

    /// The marker a list block is written with: chosen to differ from
    /// `adjacency`, the previous sibling list's, so the two do not
    /// re-parse as one list; or, for a list copied from the source,
    /// the source's own. `None` for any other block.
    fn list_marker(
        &self,
        id: NodeId,
        adjacency: Option<(bool, char)>,
        copied: bool,
        first: Prefix,
    ) -> Option<(bool, char)> {
        let Node::List(data) = self.arena.kind(id) else {
            return None;
        };
        if copied || self.claimed_by_other(id) {
            return self.source_marker(id);
        }
        let marker = if data.ordered {
            match adjacency {
                Some((true, '.')) => ')',
                _ => '.',
            }
        } else {
            match adjacency {
                Some((false, '-')) => '+',
                Some((false, '+')) => '*',
                // Three bullets with nothing after them are a rule.
                _ if self.dashes(first) == 2 && self.starts_empty(id) => '+',
                _ => '-',
            }
        };
        Some((data.ordered, marker))
    }

    /// How many `-` bullets end `prefix`, up to three: with nothing after
    /// them, three on one line are a thematic break.
    fn dashes(&self, prefix: Prefix) -> usize {
        let mut at = prefix.0;
        let mut count = 0;
        while count < 3 && self.segments[at].text.trim_end() == "-" {
            count += 1;
            at = self.segments[at].parent;
        }
        count
    }

    /// Whether the first line of the bullet list `list` is markers only.
    /// The answer holds for every list that starts on that line, so each
    /// learns it and a deep one is walked once.
    fn starts_empty(&self, list: NodeId) -> bool {
        if let Some(&known) = self.memo.borrow().starts_empty.get(&list) {
            return known;
        }
        let arena = self.arena;
        let mut lists = vec![list];
        let mut last = list;
        let answer = loop {
            let item = arena.children(last).first();
            let Some(&inner) = item.and_then(|&item| arena.children(item).first()) else {
                break true;
            };
            match arena.kind(inner) {
                // So does an item with a box.
                Node::List(_)
                    if arena
                        .children(inner)
                        .first()
                        .is_some_and(|&item| self.task_box(item).is_some()) =>
                {
                    break true;
                }
                Node::List(data) if !data.ordered => lists.push(inner),
                // Indented raw HTML goes on the next line.
                Node::HtmlBlock(data) => break data.literal.starts_with([' ', '\t']),
                _ => break false,
            }
            last = inner;
        };
        let mut memo = self.memo.borrow_mut();
        memo.starts_empty
            .extend(lists.into_iter().map(|list| (list, answer)));
        answer
    }

    /// The marker a list starts with in the source.
    fn source_marker(&self, id: NodeId) -> Option<(bool, char)> {
        let text = self.source_slice(id)?;
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        let ordered = rest.len() < text.len();
        match (ordered, rest.chars().next()?) {
            (true, c @ ('.' | ')')) | (false, c @ ('-' | '+' | '*')) => Some((ordered, c)),
            _ => None,
        }
    }

    /// Writes one blank separator line at the container's own level,
    /// unless raw HTML the last container left open would take it: only
    /// the end of its container ends that, and the next line is it.
    fn separator(&mut self, lp: Prefix) {
        if self.leaves_html_open(lp) {
            return;
        }
        self.tail = Tail::Closed;
        self.push_prefix(lp);
        self.out.push('\n');
    }

    /// Writes one block, or opens it when it is a container. `lp`
    /// prefixes every line, `flp` the block's first line (a list item's
    /// marker line); `after_para` reports that a paragraph immediately
    /// precedes with no blank line between, which makes a `---` rule
    /// read as a setext underline; `marker` is the marker a list is
    /// written with.
    fn block(
        &mut self,
        id: NodeId,
        lp: Prefix,
        flp: Prefix,
        after_para: bool,
        marker: Option<(bool, char)>,
    ) -> Step {
        if self.claimed_by_other(id) {
            // An extension claimed this core node and renders it its own
            // way: the node's source is the only faithful form.
            let lines = self.verbatim_lines(id);
            self.emit_lines(&lines, lp, flp);
            return Step::Next;
        }
        let arena = self.arena;
        match arena.kind(id) {
            Node::BlockQuote => {
                if arena.children(id).is_empty() {
                    // An empty quote still has to exist after re-parsing.
                    self.push_prefix(flp);
                    self.out.push('>');
                    self.out.push('\n');
                } else {
                    let inner_lp = self.extend(lp, "> ");
                    let inner_flp = if flp == lp {
                        inner_lp
                    } else {
                        self.extend(flp, "> ")
                    };
                    return Step::Enter(Frame::blocks(id, inner_lp, inner_flp, Sep::Blank));
                }
            }
            Node::List(data) => {
                return Step::Enter(Frame::List(Items {
                    list: id,
                    ordered: data.ordered,
                    start: data.start,
                    tight: data.tight,
                    marker: marker.map_or('-', |(_, marker)| marker),
                    wide: false,
                    lp,
                    flp,
                    index: 0,
                }));
            }
            Node::Heading(data) => {
                if self.heading_needs_lines(id) {
                    // A hard break renders as <br />, which cannot be
                    // encoded inside a single ATX line, and a line break
                    // in a tag cannot be encoded at all; a setext
                    // underline can cover several paragraph lines, so
                    // keep that shape.
                    let body = self.inline_body(id, false);
                    self.emit_multiline(&body, lp, flp);
                    self.push_prefix(lp);
                    self.out
                        .push_str(if data.level <= 1 { "===" } else { "---" });
                    self.out.push('\n');
                } else {
                    let body = self.inline_body(id, true);
                    let body = guard_heading_hashes(body);
                    let hashes = "#".repeat(usize::from(data.level));
                    self.push_prefix(flp);
                    self.out.push_str(&hashes);
                    self.out.push(' ');
                    self.out.push_str(&body);
                    self.out.push('\n');
                }
            }
            Node::ThematicBreak => {
                self.push_prefix(flp);
                // With front matter registered, a `---` that starts the
                // document would open a prologue.
                let at_document_start = self.out.is_empty() && self.syntax.has("front_matter");
                let marker = self.last_bullet(flp);
                self.out
                    .push_str(thematic_rule(marker, after_para || at_document_start));
                self.out.push('\n');
            }
            Node::Paragraph => {
                self.paragraph_lines(id, lp, flp);
                return Step::Next;
            }
            Node::CodeBlock(data) => self.code_block(data, lp, flp),
            Node::HtmlBlock(data) => {
                let lines: Vec<&str> = data.literal.split('\n').collect();
                let body = if lines.last().is_some_and(|last| last.is_empty()) {
                    &lines[..lines.len() - 1]
                } else {
                    &lines[..]
                };
                let mut first = flp;
                let indented = data.literal.starts_with([' ', '\t']);
                if indented && flp != lp {
                    // After a list marker the text's own indentation
                    // would count as the marker's: the marker stands
                    // alone and the text starts on the next line.
                    self.marker_alone(flp);
                    first = lp;
                }
                for (index, &line) in body.iter().enumerate() {
                    let prefix = if index == 0 { first } else { lp };
                    self.push_literal_prefix(prefix, line);
                    let start = self.segments[prefix.0].len;
                    if index == 0 && reads_as_code(start, line) {
                        // A tab is wider here than it was in the source.
                        // A quote's own marker may stand up to three
                        // columns in, and one of them fits the tab;
                        // elsewhere spaces take its place.
                        let shift = (1..4).find(|by| !reads_as_code(start + by, line));
                        if let (true, Some(by)) = (first == lp && self.out.ends_with("> "), shift) {
                            let at = self.out.len() - 2;
                            self.out.insert_str(at, &" ".repeat(by));
                            self.out.push_str(line);
                        } else {
                            self.out.push_str("   ");
                            self.out.push_str(line.trim_start_matches([' ', '\t']));
                        }
                    } else {
                        self.out.push_str(line);
                    }
                    self.out.push('\n');
                }
                self.tail = if html_left_open(data) {
                    Tail::OpenHtml(lp)
                } else {
                    Tail::Closed
                };
                return Step::Next;
            }
            Node::Extension(ext) => match self.syntax.builtin(&ext.kind) {
                Some(Builtin::FrontMatter) => self.front_matter(ext),
                Some(Builtin::Table) => self.table(id, ext, lp, flp),
                Some(Builtin::MathBlock) => self.math_block(ext, lp, flp),
                Some(Builtin::FootnoteDefinition) => {
                    return self.footnote_definition(id, ext, lp, flp);
                }
                Some(Builtin::DescriptionList) => {
                    return Step::Enter(Frame::Descriptions(Descriptions {
                        list: id,
                        lp,
                        flp,
                        item: 0,
                        part: 0,
                        started: false,
                        first: flp,
                    }));
                }
                _ if self.source_slice(id).is_some() => {
                    let lines = self.verbatim_lines(id);
                    self.emit_lines(&lines, lp, flp);
                }
                _ => {
                    if !arena.children(id).is_empty() {
                        return Step::Enter(Frame::blocks(id, lp, flp, Sep::Blank));
                    }
                }
            },
            // The other kinds never appear at block level; render them as
            // a one-line paragraph so nothing is silently dropped.
            _ => {
                let mut body = String::new();
                self.inlines(vec![id], Context::leaf(false), &mut body);
                self.emit_multiline(&body, lp, flp);
            }
        }
        self.tail = Tail::Closed;
        Step::Next
    }

    /// Writes one fenced code block (indented code blocks are normalized to
    /// fenced form, which renders identically).
    fn code_block(&mut self, data: &CodeBlockData<'_>, lp: Prefix, flp: Prefix) {
        let info = data.info.as_deref().unwrap_or("");
        let ch: char = if info.contains('`') { '~' } else { '`' };
        let longest = longest_run(&data.literal, ch);
        let fence_len = 3.max(longest + 1);
        let fence: String = ch.to_string().repeat(fence_len);
        self.push_prefix(flp);
        self.out.push_str(&fence);
        // The stored info has no leading or trailing whitespace (the
        // parser strips it), so fence and info sit flush — unless the
        // info itself starts with the fence character, where the
        // opening run would swallow it: `~~~~` before `~~~a` reads as a
        // five-tilde fence. One space keeps the run's edge.
        if info.starts_with(ch) {
            self.out.push(' ');
        }
        if !info.is_empty() {
            self.out.push_str(&encode_info(info));
        }
        self.out.push('\n');
        // The literal always ends with a newline; only the trailing split
        // artifact is dropped, interior blank lines stay.
        let lines: Vec<&str> = data.literal.split('\n').collect();
        let body = if lines.last().is_some_and(|last| last.is_empty()) {
            &lines[..lines.len() - 1]
        } else {
            &lines[..]
        };
        for line in body {
            self.push_literal_prefix(lp, line);
            self.out.push_str(line);
            self.out.push('\n');
        }
        self.push_prefix(lp);
        self.out.push_str(&fence);
        self.out.push('\n');
    }

    /// What the last line of `block`, copied from the source, leaves
    /// open.
    fn copied_tail(&self, block: NodeId) -> Tail {
        let mut last = block;
        while let Some(child) = self.arena.last_child(last) {
            if matches!(self.arena.kind(last), Node::BlockQuote) {
                return Tail::Closed;
            }
            last = child;
        }
        match self.arena.kind(last) {
            Node::HtmlBlock(data) if html_left_open(data) => Tail::OpenHtml(ROOT),
            _ => Tail::Closed,
        }
    }

    /// Whether raw HTML left open would take a blank line written with
    /// the prefix `lp`: a blank line ends a block quote it has no marker
    /// for, but not a list item.
    fn leaves_html_open(&self, lp: Prefix) -> bool {
        match self.tail {
            Tail::OpenHtml(html) => self.segments[html.0].solid == self.segments[lp.0].solid,
            _ => false,
        }
    }

    /// Writes the next item of a list, or opens it.
    fn step_list(&mut self, frame: &mut Items) -> Step {
        let arena = self.arena;
        let Some(&item) = arena.children(frame.list).get(frame.index) else {
            return Step::Done;
        };
        let index = frame.index;
        frame.index += 1;
        if index > 0 && !frame.tight {
            self.separator(frame.lp);
        }
        let mut marker = if frame.ordered {
            format!("{}{} ", frame.start + index as u64, frame.marker)
        } else {
            format!("{} ", frame.marker)
        };
        // Indented raw HTML starts on the line after the marker, where only
        // the marker and one space count.
        let alone = arena.children(item).first().is_some_and(|&first| {
            matches!(arena.kind(first), Node::HtmlBlock(data)
                if data.literal.starts_with([' ', '\t']))
        });
        while frame.wide && !alone && marker.len() < 4 {
            marker.push(' ');
        }
        let pad = " ".repeat(marker.len());
        let item_lp = self.extend(frame.lp, &pad);
        // Only the first item stands on the line of the markers around
        // the list.
        let mut line = if index == 0 { frame.flp } else { frame.lp };
        let task_box = self.task_box(item);
        let boxed = task_box.is_some();
        if let Some(checked) = task_box {
            if index == 0 && frame.flp != frame.lp {
                // A box is read only behind the first marker of its line.
                self.marker_alone(frame.flp);
                line = frame.lp;
            }
            // The task list claims the item and its `[ ]` or `[x]`:
            // the box follows the marker on the item's first line.
            marker.push_str(if checked { "[x] " } else { "[ ] " });
        } else if self.claimed_by_other(item) {
            let item_flp = self.extend(line, &marker);
            let lines = self.verbatim_item_lines(item);
            self.emit_lines(&lines, item_lp, item_flp);
            self.tail = Tail::Closed;
            return Step::Next;
        }
        let mut item_flp = self.extend(line, &marker);
        let defs = self.item_defs(item);
        if arena.children(item).is_empty() && defs.is_empty() {
            // An empty item is still an item: emit the bare marker.
            self.tail = Tail::Closed;
            self.push_prefix(item_flp);
            self.out.push('\n');
            return Step::Next;
        }
        let starts_with_text = arena
            .children(item)
            .first()
            .is_some_and(|&first| matches!(arena.kind(first), Node::Paragraph));
        if boxed && !starts_with_text {
            // The box is a paragraph's own text, all of it here: what
            // follows it is another block.
            self.push_prefix(item_flp);
            self.out.push('\n');
            item_flp = item_lp;
        }
        // A tight item's blocks have no blank lines between them, which
        // would loosen the list.
        let sep = if frame.tight { Sep::Tight } else { Sep::Blank };
        Step::Enter(Frame::item_blocks(item, item_lp, item_flp, sep, defs))
    }

    /// Writes one link reference definition, after `prefix` unless
    /// `bare`.
    fn write_def(&mut self, def: &SpannedDef<'_>, prefix: Prefix, bare: bool) {
        self.tail = Tail::Closed;
        if !bare {
            self.push_prefix(prefix);
        }
        let mut line = String::new();
        push_def(&mut line, def, self.syntax.has("footnotes"));
        self.out.push_str(&line);
    }

    /// Writes the lines of a paragraph or of a description's term.
    fn paragraph_lines(&mut self, id: NodeId, lp: Prefix, flp: Prefix) {
        let mut body = self.inline_body(id, false);
        let first_line = body.split('\n').next().unwrap_or_default().to_owned();
        let mut first = flp;
        if first_line.starts_with('<')
            && !self.ends_with_a_box(flp)
            && !continues_lazily(&first_line)
        {
            // A tag alone on a paragraph's first line can only
            // come after a definition that the paragraph's text
            // began with; without one it opens an HTML block.
            if let Some(at) = self.definition_before(id) {
                self.def_written[at] = true;
                self.write_def(&self.defs[at], flp, false);
                first = lp;
                if interrupts_a_paragraph(&first_line) {
                    body.insert_str(0, "    ");
                }
            }
        }
        self.emit_multiline(&body, lp, first);
        self.tail = Tail::Closed;
    }

    /// Whether `prefix` ends with a task list item's box, which keeps what
    /// follows it on its line from opening a block.
    fn ends_with_a_box(&self, prefix: Prefix) -> bool {
        let marker = &self.segments[prefix.0].text;
        marker.ends_with("[x] ") || marker.ends_with("[ ] ")
    }

    /// A definition to write right before the paragraph `id`: the one
    /// that stood there, or any other, whose repetition changes nothing.
    fn definition_before(&self, id: NodeId) -> Option<usize> {
        let end = self.arena.span(id).end;
        let after = self
            .defs_by_start
            .partition_point(|&at| self.defs[at].span.start < end);
        self.defs_by_start[after.saturating_sub(1)..]
            .first()
            .copied()
    }

    /// Renders a leaf block's inline content into a prefix-free string.
    /// `single_line` forces breaks into numeric references so the content
    /// stays on one line (ATX headings).
    fn inline_body(&mut self, id: NodeId, single_line: bool) -> String {
        let kids: Vec<NodeId> = self.arena.children(id).to_vec();
        let mut out = String::new();
        self.inlines(kids, Context::leaf(single_line), &mut out);
        out
    }

    /// Emits a rendered inline body line by line under the container's
    /// prefixes.
    fn emit_multiline(&mut self, body: &str, lp: Prefix, flp: Prefix) {
        for (index, line) in body.split('\n').enumerate() {
            if index == 0 {
                self.push_prefix(flp);
            } else {
                self.push_continuation_prefix(lp, line);
            }
            self.out.push_str(line);
            self.out.push('\n');
        }
    }

    /// Ends the line after the markers of `prefix`: what they hold starts
    /// on the next.
    fn marker_alone(&mut self, prefix: Prefix) {
        self.push_prefix(prefix);
        while self.out.ends_with(' ') {
            self.out.pop();
        }
        // A colon needs a space to be a description's marker.
        let colon = self.out.ends_with(':');
        self.out.push_str(if colon { " \n" } else { "\n" });
    }

    /// Whether a heading's content cannot stand on one line: a hard break
    /// or a raw HTML tag written over several lines sits in it.
    fn heading_needs_lines(&self, id: NodeId) -> bool {
        let mut stack = vec![id];
        while let Some(node) = stack.pop() {
            for &kid in self.arena.children(node) {
                match self.arena.kind(kid) {
                    Node::HardBreak => return true,
                    Node::InlineHtml(tag) if tag.contains('\n') => return true,
                    Node::Emphasis | Node::Strong | Node::Link(_) | Node::Extension(_) => {
                        stack.push(kid);
                    }
                    _ => {}
                }
            }
        }
        false
    }

    /// Whether any emphasis node nested inside `id` opens right after a
    /// non-whitespace character. Such an opener could close an enclosing
    /// emphasis of the same character early, so the enclosure must not
    /// share that character.
    ///
    /// The answer for `id` is the answer for any of its inline
    /// container children, or that child itself opening an emphasis
    /// after content; each node's answer is worked out once, children
    /// first, so a deep tree costs one pass.
    fn descendant_opener_after_content(&self, id: NodeId) -> bool {
        if let Some(known) = self.memo.borrow().opener[id.index()] {
            return known;
        }
        let arena = self.arena;
        let container = |node: NodeId| {
            matches!(
                arena.kind(node),
                Node::Emphasis | Node::Strong | Node::Link(_) | Node::Extension(_)
            )
        };
        let mut order = Vec::new();
        let mut stack = vec![id];
        while let Some(node) = stack.pop() {
            order.push(node);
            let memo = self.memo.borrow();
            stack.extend(
                arena
                    .children(node)
                    .iter()
                    .copied()
                    .filter(|&kid| container(kid) && memo.opener[kid.index()].is_none()),
            );
        }
        // Children come after their parent in `order`: answer in reverse.
        for &node in order.iter().rev() {
            let found = arena.children(node).iter().any(|&kid| {
                if !container(kid) {
                    return false;
                }
                let inside = self.memo.borrow().opener[kid.index()] == Some(true);
                inside
                    || (matches!(arena.kind(kid), Node::Emphasis | Node::Strong)
                        && self.opens_after_content(kid))
            });
            self.memo.borrow_mut().opener[node.index()] = Some(found);
        }
        self.memo.borrow().opener[id.index()] == Some(true)
    }

    /// Whether an emphasis child of `id` opens right after a character
    /// of `id`'s own content that is not whitespace. Only such an opener
    /// can close `id`'s opener early; one that touches `id`'s own opener
    /// is handled by the canonical run logic instead.
    fn opens_after_content(&self, id: NodeId) -> bool {
        // The character right before each child: the last one of the
        // nearest earlier sibling that renders any.
        let mut last: Option<char> = None;
        for &kid in self.arena.children(id) {
            if matches!(self.arena.kind(kid), Node::Emphasis | Node::Strong) {
                if let Some(last) = last {
                    if class_of(last) != Class::Ws && class_of(last) != Class::Edge {
                        return true;
                    }
                }
            }
            if let Some(c) = self.boundary(kid).1 {
                last = Some(c);
            }
        }
        false
    }

    /// Whether what follows a text, sibling `from`, swallows a space at
    /// the text's end: a line break, or the end of the inline content.
    /// It is never a text, since texts side by side are written as one.
    fn trailing_eats_space(&self, ids: &[NodeId], from: usize, close: Option<char>) -> bool {
        match ids.get(from) {
            None => matches!(close, None | Some('*' | '_' | '~' | '=' | '$')),
            Some(&id) => matches!(self.arena.kind(id), Node::SoftBreak | Node::HardBreak),
        }
    }

    /// Whether a node's rendered form ends with a line break: whether
    /// the innermost last descendant through inline containers is one.
    fn ends_line(&self, id: NodeId) -> bool {
        let mut path = Vec::new();
        let mut at = id;
        let answer = loop {
            if let Some(known) = self.memo.borrow().ends_line[at.index()] {
                break known;
            }
            path.push(at);
            match self.arena.kind(at) {
                Node::SoftBreak | Node::HardBreak => break true,
                Node::Emphasis | Node::Strong | Node::Link(_) | Node::Extension(_) => {
                    match self.arena.children(at).last() {
                        Some(&last) => at = last,
                        None => break false,
                    }
                }
                _ => break false,
            }
        };
        let mut memo = self.memo.borrow_mut();
        for node in path {
            memo.ends_line[node.index()] = Some(answer);
        }
        answer
    }

    /// The `(first, last)` characters a node renders with, computed
    /// structurally. Escaping preserves character classes at boundaries, so
    /// these logical characters stand in for the rendered ones everywhere
    /// the flanking and entity rules look at a neighbor.
    fn boundary(&self, id: NodeId) -> (Option<char>, Option<char>) {
        (self.edge(id, true), self.edge(id, false))
    }

    /// The first (`first`) or last character a node renders with. A
    /// node written as its children takes the edge of its first or last
    /// child, so the walk follows that chain down, and every node on it
    /// learns the answer.
    fn edge(&self, id: NodeId, first: bool) -> Option<char> {
        let mut path = Vec::new();
        let mut at = id;
        let answer = loop {
            let known = {
                let memo = self.memo.borrow();
                if first {
                    memo.first[at.index()]
                } else {
                    memo.last[at.index()]
                }
            };
            if let Some(known) = known {
                break known;
            }
            path.push(at);
            match self.own_edge(at, first) {
                Ok(edge) => break edge,
                Err(kid) => at = kid,
            }
        };
        let mut memo = self.memo.borrow_mut();
        let slots = if first {
            &mut memo.first
        } else {
            &mut memo.last
        };
        for node in path {
            slots[node.index()] = Some(answer);
        }
        answer
    }

    /// The first or last character `id` itself renders with, or the
    /// child whose edge it shares when it is written as its children.
    fn own_edge(&self, id: NodeId, first: bool) -> Result<Option<char>, NodeId> {
        let pick = |text: &str| {
            if first {
                text.chars().next()
            } else {
                text.chars().last()
            }
        };
        let pair = |open: char, close: char| Ok(Some(if first { open } else { close }));
        let through = || {
            let kids = self.arena.children(id);
            match if first { kids.first() } else { kids.last() } {
                Some(&kid) => Err(kid),
                None => Ok(None),
            }
        };
        match self.arena.kind(id) {
            Node::Text(value) => Ok(pick(value)),
            Node::CodeSpan(_) => pair('`', '`'),
            Node::InlineHtml(value) => Ok(pick(value)),
            Node::SoftBreak => pair('\n', '\n'),
            Node::HardBreak => pair(' ', '\n'),
            Node::Emphasis | Node::Strong => pair('*', '*'),
            Node::Link(_) => pair('[', ']'),
            Node::Extension(ext) => match self.syntax.builtin(&ext.kind) {
                Some(Builtin::Strikethrough) => pair('~', '~'),
                Some(Builtin::Mark) => pair('=', '='),
                Some(Builtin::MathInline | Builtin::MathDisplay) => pair('$', '$'),
                Some(Builtin::WikiLink | Builtin::FootnoteReference) => pair('[', ']'),
                Some(_) => through(),
                None if self.source_slice(id).is_some() => Ok(pick(&self.verbatim_text(id))),
                None => through(),
            },
            _ => Ok(None),
        }
    }

    /// Renders inline nodes into `out`, in the context `cx`.
    ///
    /// Each run of siblings is an [`Inlines`] frame on an explicit
    /// stack; a container node opens a frame for its children and is
    /// closed when that frame is done, so nesting depth costs heap, not
    /// call stack.
    fn inlines(&mut self, ids: Vec<NodeId>, cx: Context, out: &mut String) {
        let mut stack = vec![self.open_inlines(ids, cx)];
        while let Some(top) = stack.last_mut() {
            if let Some(closing) = top.open.take() {
                let id = top.ids[top.index];
                self.close_inline(top, id, closing, out);
                self.finish_inline(top, id);
                top.index += 1;
                continue;
            }
            if top.index >= top.ids.len() {
                stack.pop();
                continue;
            }
            if let Some(inner) = self.write_inline(top, out) {
                stack.push(inner);
            }
        }
    }

    /// A frame for the run of siblings `ids`, with what the writer needs
    /// to know about each sibling's neighbors worked out once.
    fn open_inlines(&self, ids: Vec<NodeId>, cx: Context) -> Inlines {
        let forms: Vec<Option<(String, bool)>> = (0..ids.len())
            .map(|index| self.autolink_form(&ids, index, &cx))
            .collect();
        let bounds: Vec<(Option<char>, Option<char>)> = ids
            .iter()
            .zip(&forms)
            .enumerate()
            .map(|(at, (&id, form))| match form {
                Some((text, _)) => (text.chars().next(), text.chars().last()),
                None if self.break_encoded(&ids, at, cx.single_line) => (Some('&'), Some(';')),
                None => self.boundary(id),
            })
            .collect();
        let mut before = Vec::with_capacity(ids.len());
        let mut last = None;
        for bound in &bounds {
            before.push(last);
            last = bound.1.or(last);
        }
        let mut after = vec![None; ids.len()];
        let mut next = None;
        for (slot, bound) in after.iter_mut().zip(&bounds).rev() {
            *slot = next;
            next = bound.0.or(next);
        }
        Inlines {
            ids,
            forms,
            bounds,
            before,
            after,
            line_start: cx.at_start,
            line_empty: cx.at_start,
            digits: 0,
            prev_close: None,
            prev_was_delim: cx.prev_delim,
            index: 0,
            open: None,
            cx,
        }
    }

    /// Whether `ids[at]` is a line break that is written as a character
    /// reference whatever stands before it: the content must stay on one
    /// line, or inline HTML that could open a block follows.
    fn break_encoded(&self, ids: &[NodeId], at: usize, single_line: bool) -> bool {
        match self.arena.kind(ids[at]) {
            Node::HardBreak => single_line,
            Node::SoftBreak => {
                single_line
                    || ids
                        .get(at + 1)
                        .is_some_and(|&n| matches!(self.arena.kind(n), Node::InlineHtml(_)))
            }
            _ => false,
        }
    }

    /// The state every node leaves behind it, once written.
    fn finish_inline(&self, frame: &mut Inlines, id: NodeId) {
        let kind = self.arena.kind(id);
        if !matches!(kind, Node::Emphasis | Node::Strong) {
            frame.prev_close = None;
            frame.prev_was_delim = false;
        }
        if !matches!(kind, Node::Text(_) | Node::SoftBreak | Node::HardBreak) {
            frame.line_empty = false;
            // A break sets the flag itself: an encoded one does not
            // start a line.
            frame.line_start = self.ends_line(id);
        }
    }

    /// Writes what follows a container node's children.
    fn close_inline(
        &mut self,
        frame: &mut Inlines,
        id: NodeId,
        closing: Closing,
        out: &mut String,
    ) {
        match closing {
            Closing::Emphasis(ch) => {
                let width = if matches!(self.arena.kind(id), Node::Strong) {
                    2
                } else {
                    1
                };
                for _ in 0..width {
                    out.push(ch);
                }
                // A space after this node's closer is fine as-is; only
                // the position right after an opener (passed to the
                // children) needs the encoded form.
                frame.prev_close = Some(ch);
                frame.prev_was_delim = false;
            }
            Closing::Link => {
                if let Node::Link(data) = self.arena.kind(id) {
                    out.push_str("](");
                    out.push_str(&encode_destination(&data.url));
                    if let Some(title) = &data.title {
                        out.push_str(" \"");
                        out.push_str(&encode_title(title));
                        out.push('"');
                    }
                    out.push(')');
                }
                frame.prev_close = None;
                frame.prev_was_delim = false;
            }
            Closing::Delimiter(delimiter) => {
                if let Some(c) = delimiter.chars().next() {
                    self.enclosing.pop(c);
                }
                out.push_str(delimiter);
                frame.prev_close = None;
                frame.prev_was_delim = false;
            }
            Closing::Transparent => {
                frame.prev_close = None;
                frame.prev_was_delim = false;
            }
        }
    }

    /// Writes the frame's current node, or opens it: a container node
    /// writes its opening, records its closing, and returns the frame
    /// for its children.
    #[allow(clippy::too_many_lines)]
    fn write_inline(&mut self, frame: &mut Inlines, out: &mut String) -> Option<Inlines> {
        let arena = self.arena;
        let index = frame.index;
        let id = frame.ids[index];
        let is_text = |id: NodeId| matches!(arena.kind(id), Node::Text(_));
        if index > 0 && is_text(id) && is_text(frame.ids[index - 1]) {
            // Written with the run of text it belongs to.
            frame.index += 1;
            return None;
        }
        let prev = frame.prev(index);
        let next = frame.next(index);
        let close = frame.cx.close;
        let single_line = frame.cx.single_line;
        let node_touch = if index == 0 { frame.cx.touch } else { None };
        let node_close_touch = if index + 1 == frame.ids.len() {
            frame.cx.close_touch
        } else {
            None
        };
        match arena.kind(id) {
            Node::Text(value) => {
                // Adjacent text nodes are written as one, so how the
                // source split its text (at escapes, at entities)
                // does not change the output.
                let mut value = value.to_string();
                let mut end = index;
                while let Some(Node::Text(more)) = frame.ids.get(end + 1).map(|&n| arena.kind(n)) {
                    value.push_str(more);
                    end += 1;
                }
                let next = frame.next(end);
                // A space directly before the next node would merge
                // into a line break; a space directly before the
                // enclosing emphasis closer would break its
                // right-flanking rule. Both must be written as a
                // numeric reference. A space before a sibling
                // emphasis opener is fine: the opener only needs a
                // non-whitespace character after it.
                let next_eats_space = self.trailing_eats_space(&frame.ids, end + 1, close);
                let prev_char = index.checked_sub(1).and_then(|at| frame.bounds[at].1);
                let mut escapes = self.escapes.clone();
                // Inside emphasis, a trigger character right after
                // the opener or right before the closer is written
                // raw: the reference reads a raw one there as a
                // letter, an escaped one as punctuation, and the
                // letter reading is the one every delimiter run
                // accepts on its inner side.
                let in_emphasis = matches!(close, Some('*' | '_'));
                escapes.inner_start = in_emphasis && index == 0;
                escapes.inner_end = end + 1 == frame.ids.len()
                    && (in_emphasis
                        || matches!(close, Some('~' | '=')) && value.chars().nth(1).is_some());
                escapes.enclosing = self.enclosing;
                escape_text(
                    &value,
                    escapes,
                    prev_char,
                    prev,
                    next,
                    next_eats_space,
                    frame.prev_was_delim,
                    &mut frame.line_start,
                    &mut frame.line_empty,
                    &mut frame.digits,
                    out,
                );
            }
            Node::CodeSpan(content) => out.push_str(&encode_code_span(content)),
            Node::InlineHtml(value) => {
                // At the start of a later line a tag such as `<div>`
                // would interrupt the paragraph; four columns in, it
                // cannot, and a paragraph drops its lines' indentation.
                if out.ends_with('\n') && interrupts_a_paragraph(value) {
                    out.push_str("    ");
                }
                for (at, line) in value.split('\n').enumerate() {
                    if at > 0 {
                        out.push('\n');
                        // A tag's later line can start with what opens a
                        // block only when it is indented that far.
                        if line.starts_with(|c: char| !c.is_alphabetic()) {
                            out.push_str("    ");
                        }
                    }
                    out.push_str(line);
                }
            }
            Node::SoftBreak => {
                if self.break_encoded(&frame.ids, index, single_line)
                    || frame.line_empty
                    || frame.lone_tag(arena, out)
                {
                    // A leading break would leave an empty first line
                    // that the parser drops, and a break before inline
                    // HTML, or after a first line that is one tag, would
                    // let the tag start an HTML block; an encoded newline
                    // keeps the rendered character. An image's text
                    // renders a break as a space.
                    out.push_str(if frame.cx.in_image { "&#32;" } else { "&#10;" });
                    frame.line_start = false;
                    frame.line_empty = false;
                } else {
                    out.push('\n');
                    frame.line_start = true;
                    frame.line_empty = true;
                }
            }
            Node::HardBreak => {
                if single_line {
                    // Unreachable for well-formed headings; keep the
                    // content on one line regardless.
                    out.push_str("&#10;");
                    frame.line_start = false;
                    frame.line_empty = false;
                } else if frame.line_empty
                    || frame.lone_tag(arena, out)
                    || (index == 0 && close.is_some())
                {
                    // `  ` alone would be a blank line, after a first
                    // line that is one tag it would let the tag start an
                    // HTML block, and right after a delimiter it would
                    // keep it from opening; the backslash form still
                    // makes a hard break there.
                    out.push_str("\\\n");
                    frame.line_start = true;
                    frame.line_empty = true;
                } else {
                    out.push_str("  \n");
                    frame.line_start = true;
                    frame.line_empty = true;
                }
            }
            Node::Emphasis | Node::Strong => {
                let width: u8 = if matches!(arena.kind(id), Node::Strong) {
                    2
                } else {
                    1
                };
                let kids = arena.children(id);
                // A switch to the other marker character only survives
                // when the underscore's intraword rules hold: it cannot
                // open right after a letter (its opener's left neighbor)
                // nor close right before one (its closer's right
                // neighbor).
                let opener_ok = prev != Class::Other;
                let closer_ok = next.is_none_or(|c| class_of(c) != Class::Other);
                // Opener side: a same-character run opening here must
                // split into the canonical nesting for its width.
                let (mut ch, mut chain) = match node_touch {
                    Some(t) if t.ch == '*' => {
                        let widths = t.chain.then(width);
                        if widths.canonical() {
                            ('*', widths)
                        } else if opener_ok && closer_ok {
                            ('_', Chain::ONE)
                        } else {
                            ('*', widths)
                        }
                    }
                    _ => ('*', Chain::ONE),
                };
                // If this node merged with its parent's opener run, a first
                // child that is emphasis extends the run further, and
                // never canonically: only strong may follow. When that
                // child could not switch markers itself (its closer would
                // sit before a letter), switch this node instead so the
                // runs separate here.
                let first_kid = kids.first().map(|&first| arena.kind(first));
                if ch == '*' && matches!(first_kid, Some(Node::Emphasis)) {
                    // The child's closer is followed by the next sibling's
                    // first character, or by this node's own closer when
                    // it is the last child.
                    let child_next = kids.get(1).and_then(|&sibling| self.edge(sibling, true));
                    let child_viable = match child_next {
                        Some(c) => class_of(c) != Class::Other,
                        None => closer_ok,
                    };
                    if !child_viable && opener_ok && closer_ok {
                        ch = '_';
                        chain = Chain::ONE;
                    }
                }
                // Closer side: the same check for the run closing here.
                // Switching this node to the other marker splits the
                // run, which leaves the enclosing closer preceded by
                // punctuation; that is only safe when what follows the
                // closer keeps it right-flanking, so an unusable
                // switch keeps the merged run instead.
                if let Some(t) = node_close_touch {
                    if t.ch == ch {
                        let widths = t.chain.then(width);
                        if widths.canonical() {
                            chain = widths;
                        } else if t.after.is_none_or(|c| class_of(c) != Class::Other) && opener_ok {
                            ch = if ch == '*' { '_' } else { '*' };
                            chain = Chain::ONE;
                        } else {
                            chain = widths;
                        }
                    }
                }
                // A descendant emphasis whose opener directly follows
                // non-whitespace could act as a closer for this node's
                // opener when they share a character, closing this node
                // early. In the source tree the two used different
                // characters; keep them different by moving this node
                // to the underscore.
                if ch == '*'
                    && opener_ok
                    && closer_ok
                    && (self.opens_after_content(id) || self.descendant_opener_after_content(id))
                {
                    ch = '_';
                    chain = Chain::ONE;
                }
                // Adjacent siblings must not run their delimiters
                // together: `*a**b*` re-parses as one mangled
                // emphasis, so one of the pair must switch. Prefer
                // switching here when the next node's own switch would
                // not survive (its closer would sit right before a
                // letter).
                if ch == '*' && opener_ok {
                    if let Some(&next_sibling) = frame.ids.get(index + 1) {
                        if matches!(arena.kind(next_sibling), Node::Emphasis | Node::Strong) {
                            let after_next = frame
                                .ids
                                .get(index + 2)
                                .and_then(|&far| self.edge(far, true))
                                .or(close);
                            let next_viable =
                                after_next.is_none_or(|c| class_of(c) != Class::Other);
                            if !next_viable {
                                ch = '_';
                                chain = Chain::ONE;
                            }
                        }
                    }
                }
                if frame.prev_close == Some(ch) && closer_ok {
                    ch = if ch == '*' { '_' } else { '*' };
                    chain = Chain::ONE;
                }
                for _ in 0..width {
                    out.push(ch);
                }
                frame.open = Some(Closing::Emphasis(ch));
                return Some(self.open_inlines(
                    kids.to_vec(),
                    Context {
                        prev0: Class::Punct,
                        prev_delim: true,
                        touch: Some(Touch {
                            ch,
                            chain,
                            after: None,
                        }),
                        close_touch: Some(Touch {
                            ch,
                            chain,
                            after: next,
                        }),
                        close: Some(ch),
                        at_start: false,
                        single_line,
                        in_link: frame.cx.in_link,
                        in_image: frame.cx.in_image,
                    },
                ));
            }
            Node::Link(_)
                if frame.forms[index].as_ref().is_some_and(|(_, needs_space)| {
                    // A bare URL needs real whitespace (or an edge)
                    // before it, since an escaped space would hide
                    // it; the `<…>` form, when the link has one, is
                    // the fallback.
                    !needs_space
                        || bare_fits(self.at_edge(&frame.ids, index), out)
                        || self.angle_form(id).is_some()
                }) =>
            {
                let (form, needs_space) = frame.forms[index].clone().unwrap_or_default();
                if !needs_space || bare_fits(self.at_edge(&frame.ids, index), out) {
                    out.push_str(&form);
                } else {
                    out.push_str(&self.angle_form(id).unwrap_or_default());
                }
            }
            Node::Link(data) => {
                if data.image {
                    out.push('!');
                }
                out.push('[');
                frame.open = Some(Closing::Link);
                return Some(self.open_inlines(
                    arena.children(id).to_vec(),
                    Context {
                        prev0: Class::Punct,
                        prev_delim: false,
                        touch: None,
                        close_touch: None,
                        close: Some(']'),
                        at_start: false,
                        single_line,
                        in_link: frame.cx.in_link || !data.image,
                        in_image: frame.cx.in_image || data.image,
                    },
                ));
            }
            Node::Extension(ext)
                if matches!(
                    self.syntax.builtin(&ext.kind),
                    Some(Builtin::MathInline | Builtin::MathDisplay)
                ) =>
            {
                // Math holds its source in `value` (decision 0082), which
                // is written as it was read, between dollar runs no run
                // inside it can close.
                let value = ext
                    .attrs
                    .iter()
                    .find(|(name, _)| name.as_str() == "value")
                    .and_then(|(_, value)| match value {
                        zmark_core::extension::AttrValue::Str(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .unwrap_or("");
                out.push_str(&encode_math(
                    value,
                    self.syntax.builtin(&ext.kind) == Some(Builtin::MathDisplay),
                ));
            }
            Node::Extension(ext) => {
                let delimiter = match self.syntax.builtin(&ext.kind) {
                    Some(Builtin::Strikethrough) => Some("~~"),
                    Some(Builtin::Mark) => Some("=="),
                    _ => None,
                };
                let kids = arena.children(id);
                if let Some(delimiter) = delimiter {
                    out.push_str(delimiter);
                    let first = delimiter.chars().next();
                    if let Some(c) = first {
                        self.enclosing.push(c);
                    }
                    frame.open = Some(Closing::Delimiter(delimiter));
                    return Some(self.open_inlines(
                        kids.to_vec(),
                        Context {
                            prev0: Class::Punct,
                            prev_delim: true,
                            touch: None,
                            close_touch: None,
                            close: first,
                            at_start: false,
                            single_line,
                            in_link: frame.cx.in_link,
                            in_image: frame.cx.in_image,
                        },
                    ));
                } else if let Some(text) = self.inline_syntax(ext) {
                    out.push_str(&text);
                } else if self.source_slice(id).is_some() {
                    out.push_str(&self.verbatim_text(id));
                } else if !kids.is_empty() {
                    frame.open = Some(Closing::Transparent);
                    return Some(self.open_inlines(
                        kids.to_vec(),
                        Context {
                            prev0: prev,
                            prev_delim: frame.prev_was_delim,
                            touch: None,
                            close_touch: None,
                            close: next,
                            at_start: frame.line_start,
                            single_line,
                            in_link: frame.cx.in_link,
                            in_image: frame.cx.in_image,
                        },
                    ));
                }
            }
            // Block kinds never appear among inlines; skip them rather
            // than emit broken lines.
            _ => {}
        }
        self.finish_inline(frame, id);
        frame.index += 1;
        None
    }
}
/// is written with the item.
const CLAIMS_WRITTEN_AS_CORE: &[&str] = &["tasklist", "heading_identifiers"];

impl<'s> Writer<'_, 's> {
    /// Writes the front matter prologue exactly as it was, followed by
    /// one line ending; the block separator supplies the blank line.
    fn front_matter(&mut self, ext: &ExtNode) {
        if let Some(source) = str_attr(ext, "source") {
            self.out.push_str(source.trim_end_matches('\n'));
            self.out.push('\n');
        }
    }

    /// Writes a display math block: its source between two fences longer
    /// than any run of dollars in it, so no line closes it early.
    fn math_block(&mut self, ext: &ExtNode, lp: Prefix, flp: Prefix) {
        let source = str_attr(ext, "value").unwrap_or_default();
        let fence = "$".repeat(2.max(longest_run(source, '$') + 1));
        self.push_prefix(flp);
        self.out.push_str(&fence);
        self.out.push('\n');
        if !source.is_empty() {
            for line in source.split('\n') {
                self.push_literal_prefix(lp, line);
                self.out.push_str(line);
                self.out.push('\n');
            }
        }
        self.push_prefix(lp);
        self.out.push_str(&fence);
        self.out.push('\n');
    }

    /// Writes a table: the header row, the delimiter row from the
    /// columns' alignments, then the body rows, one line each.
    fn table(&mut self, id: NodeId, ext: &ExtNode, lp: Prefix, flp: Prefix) {
        let rows: Vec<NodeId> = self.arena.children(id).to_vec();
        let aligns: Vec<String> = match str_attr(ext, "aligns") {
            Some(joined) => joined.split(',').map(str::to_owned).collect(),
            None => {
                let columns = rows
                    .first()
                    .map_or(1, |&row| self.arena.children(row).len());
                vec![String::new(); columns.max(1)]
            }
        };
        for (index, &row) in rows.iter().enumerate() {
            let line = self.table_row(row);
            self.push_prefix(if index == 0 { flp } else { lp });
            self.out.push_str(&line);
            self.out.push('\n');
            if index == 0 {
                self.push_prefix(lp);
                self.out.push('|');
                for align in &aligns {
                    self.out.push_str(match align.as_str() {
                        "left" => " :-- |",
                        "right" => " --: |",
                        "center" => " :-: |",
                        _ => " --- |",
                    });
                }
                self.out.push('\n');
            }
        }
    }

    /// One table row on one line, every cell between pipes.
    fn table_row(&mut self, row: NodeId) -> String {
        let cells: Vec<NodeId> = self.arena.children(row).to_vec();
        let mut line = String::from("|");
        for cell in cells {
            // The table splits its rows at unescaped pipes before any
            // inline parsing, and a `\|` inside a cell stands for a pipe
            // everywhere, even inside a code span or a link destination.
            // So the cell is written without pipe escapes, and then every
            // pipe in it is escaped once.
            let saved = self.escapes.clone();
            self.escapes.pipe = false;
            let body = self.inline_body(cell, true);
            self.escapes = saved;
            line.push(' ');
            line.push_str(&body.replace('|', "\\|"));
            line.push_str(" |");
        }
        line
    }

    /// Writes a footnote definition: `[^label]:` and its blocks, the
    /// first on the label's line and the rest indented four columns.
    fn footnote_definition(&mut self, id: NodeId, ext: &ExtNode, lp: Prefix, flp: Prefix) -> Step {
        let label = str_attr(ext, "label").unwrap_or_default();
        if self.arena.children(id).is_empty() {
            self.push_prefix(flp);
            self.out.push_str("[^");
            self.out.push_str(label);
            self.out.push_str("]:\n");
            self.tail = Tail::Closed;
            return Step::Next;
        }
        let inner_lp = self.extend(lp, "    ");
        let inner_flp = self.extend(flp, &format!("[^{label}]: "));
        Step::Enter(Frame::blocks(id, inner_lp, inner_flp, Sep::Blank))
    }

    /// Writes the next part of a description list: each item's term
    /// lines, then each of its details after a `: ` marker, a loose one
    /// after a blank line. A details part with blocks opens them.
    fn step_descriptions(&mut self, frame: &mut Descriptions) -> Step {
        let arena = self.arena;
        let items = arena.children(frame.list);
        loop {
            let Some(&item) = items.get(frame.item) else {
                return Step::Done;
            };
            let parts = arena.children(item);
            if !frame.started {
                frame.started = true;
                self.open_description(frame, items, item, parts);
            }
            let Some(&part) = parts.get(frame.part) else {
                frame.item += 1;
                frame.part = 0;
                frame.started = false;
                continue;
            };
            frame.part += 1;
            let Node::Extension(ext) = arena.kind(part) else {
                continue;
            };
            let first = frame.first;
            let lp = frame.lp;
            match ext.kind.as_str() {
                "description_term" => {
                    frame.first = lp;
                    self.paragraph_lines(part, lp, first);
                }
                "description_details" | "description_details_loose" => {
                    frame.first = lp;
                    if ext.kind.ends_with("_loose") {
                        self.separator(lp);
                    }
                    if arena.children(part).is_empty() {
                        // A bare colon is text; the marker needs the
                        // space after it even with nothing following.
                        self.push_prefix(first);
                        self.out.push_str(": \n");
                        self.tail = Tail::Closed;
                    } else {
                        let inner_lp = self.extend(lp, "  ");
                        let inner_flp = self.extend(first, ": ");
                        self.tail = Tail::Closed;
                        return Step::Enter(Frame::blocks(part, inner_lp, inner_flp, Sep::Blank));
                    }
                }
                _ => frame.first = lp,
            }
        }
    }

    /// Starts a description list item: the separator before it and the
    /// link reference definitions in the gap before a termless one.
    fn open_description(
        &mut self,
        frame: &mut Descriptions,
        items: &[NodeId],
        item: NodeId,
        parts: &[NodeId],
    ) {
        let index = frame.item;
        // An item with no term follows a paragraph that held only
        // link reference definitions: they are written right before
        // its marker line, which makes the same empty term again.
        let termless = parts.first().is_some_and(|&part| {
            !matches!(self.arena.kind(part), Node::Extension(ext) if ext.kind == "description_term")
        });
        let floor = if index > 0 {
            self.arena.span(items[index - 1]).end
        } else {
            self.floor
        };
        let gap: Vec<usize> = if termless {
            let start = self.arena.span(item).start;
            self.defs_within(floor, start)
                .into_iter()
                .filter(|&at| !self.def_written[at])
                .collect()
        } else {
            Vec::new()
        };
        if index > 0 {
            self.separator(frame.lp);
        }
        frame.first = if index == 0 { frame.flp } else { frame.lp };
        for (index, at) in gap.into_iter().enumerate() {
            self.def_written[at] = true;
            let def = &self.defs[at];
            let bare = index > 0 && self.spare == 0;
            self.write_def(def, frame.first, bare);
            frame.first = frame.lp;
        }
    }

    /// The indexes of the definitions that lie within `start..end` of
    /// the source, in document order.
    fn defs_within(&self, start: usize, end: usize) -> Vec<usize> {
        let defs = self.defs;
        let from = self
            .defs_by_start
            .partition_point(|&at| defs[at].span.start < start);
        let mut within: Vec<usize> = self.defs_by_start[from..]
            .iter()
            .copied()
            .take_while(|&at| defs[at].span.start <= end)
            .filter(|&at| defs[at].span.end <= end)
            .collect();
        within.sort_unstable();
        within
    }

    /// The link reference definitions that stand directly in list item
    /// `item`, in source order: inside its span and outside every one of
    /// its children's. A definition counts as a block when deciding
    /// whether a list is loose (decision 0071), so these are written in
    /// the item, where they stand, and not at the document's end.
    fn item_defs(&mut self, item: NodeId) -> Vec<usize> {
        if self.defs.is_empty() {
            return Vec::new();
        }
        if self.item_defs.is_none() {
            self.item_defs = Some(self.defs_by_item());
        }
        let mut defs = self
            .item_defs
            .as_mut()
            .and_then(|by_item| by_item.remove(&item))
            .unwrap_or_default();
        defs.retain(|&at| !self.def_written[at]);
        defs
    }

    /// The definitions that stand directly in each list item, in source
    /// order. One walk over the blocks beside the definitions, both in
    /// source order, with the blocks open at the current definition on a
    /// stack; asking each item for its own would look at every
    /// definition once for each level it is nested.
    fn defs_by_item(&self) -> HashMap<NodeId, Vec<usize>> {
        let arena = self.arena;
        let mut by_item: HashMap<NodeId, Vec<usize>> = HashMap::new();
        // The blocks still to pass, the next one last.
        let mut ahead: Vec<NodeId> = arena.children(self.root).iter().rev().copied().collect();
        let mut open: Vec<NodeId> = Vec::new();
        for &at in &self.defs_by_start {
            let def = self.defs[at].span;
            while let Some(&block) = ahead.last() {
                if arena.span(block).start > def.start {
                    break;
                }
                ahead.pop();
                while open
                    .last()
                    .is_some_and(|&top| Some(top) != arena.parent(block))
                {
                    open.pop();
                }
                open.push(block);
                if !matches!(arena.kind(block), Node::Paragraph | Node::Heading(_)) {
                    ahead.extend(arena.children(block).iter().rev());
                }
            }
            while open
                .last()
                .is_some_and(|&top| arena.span(top).end <= def.start)
            {
                open.pop();
            }
            if let Some(&block) = open.last() {
                if matches!(arena.kind(block), Node::Item(_)) && def.end <= arena.span(block).end {
                    by_item.entry(block).or_default().push(at);
                }
            }
        }
        by_item
    }

    /// The start of the source line holding byte `at`.
    fn line_start_of(&self, at: usize) -> usize {
        let line = self.line_starts.partition_point(|&start| start <= at);
        self.line_starts[line.saturating_sub(1)]
    }

    /// The text of a built-in inline node written whole, without
    /// inline children: a wiki link or a footnote reference.
    fn inline_syntax(&self, ext: &ExtNode) -> Option<String> {
        match self.syntax.builtin(&ext.kind)? {
            Builtin::WikiLink => {
                let target = str_attr(ext, "target").unwrap_or_default();
                match str_attr(ext, "children") {
                    Some(label) if label != target => Some(format!("[[{target}|{label}]]")),
                    _ => Some(format!("[[{target}]]")),
                }
            }
            Builtin::FootnoteReference => {
                let label = str_attr(ext, "label").unwrap_or_default();
                Some(format!("[^{label}]"))
            }
            _ => None,
        }
    }

    /// How the link at `ids[index]` is written when it can be written
    /// as an autolink, which reads back as the same link: a `<…>`
    /// autolink from the source as it was; with the autolink extension
    /// registered, the bare text the extension links (a `www.` domain or
    /// a URL as the source had it, or an email address the extension
    /// links on its own); or a `<…>` autolink the core reads as the same
    /// link. The extension finds a bare link's extent in the raw text
    /// around it, so a bare or converted form needs neighbors escaping
    /// cannot change: whitespace, a line break written as one, or the
    /// edge of the inline content.
    ///
    /// The flag says whether a bare form needs real whitespace before
    /// it. An email address does not: the extension finds addresses in
    /// the text after parsing, where escapes are gone, so any written
    /// form of the same text finds it again.
    fn autolink_form(&self, ids: &[NodeId], index: usize, cx: &Context) -> Option<(String, bool)> {
        let id = ids[index];
        if let Some(slice) = self.source_angle(id) {
            return Some((slice.to_owned(), false));
        }
        if cx.in_link {
            if let Some(form) = self.angle_form(id) {
                return Some((form, false));
            }
        }
        if !self.syntax.has("autolink") {
            return None;
        }
        let Node::Link(data) = self.arena.kind(id) else {
            return None;
        };
        if data.image || data.title.is_some() {
            return None;
        }
        let text = self.link_text(id)?;
        let text: &str = text.as_ref();
        let url: &str = data.url.as_ref();
        if url.strip_prefix("mailto:") == Some(text) && self.bare_email(text) {
            return Some((text.to_owned(), false));
        }
        // The nearest neighbor on one side that writes anything: an empty
        // text (the URL match leaves one in front of its link) is skipped.
        let nearest = |before: bool| {
            let mut at = index;
            loop {
                at = if before {
                    at.checked_sub(1)?
                } else {
                    Some(at + 1).filter(|&n| n < ids.len())?
                };
                if !matches!(self.arena.kind(ids[at]), Node::Text(t) if t.is_empty()) {
                    return Some(at);
                }
            }
        };
        let clear = |neighbor: Option<usize>, before: bool| {
            let Some(at) = neighbor else {
                // The edge of the inline content: the start of a span,
                // where the extension accepts the delimiter before it,
                // or the end of the leaf block. The end of a span is not
                // clear, since the extension reads on past its closer.
                return before || cx.close.is_none();
            };
            match self.arena.kind(ids[at]) {
                Node::HardBreak => true,
                Node::SoftBreak => !self.break_encoded(ids, at, cx.single_line),
                Node::Text(near) if before => near.ends_with([' ', '\t']),
                Node::Text(_) => {
                    // The text up to the next node of another kind. Its
                    // first character is whitespace to the extension
                    // unless it is written as a reference, which it is
                    // when it ends its line.
                    let texts = ids[at..].iter().map_while(|&id| match self.arena.kind(id) {
                        Node::Text(text) => Some(text.as_ref()),
                        _ => None,
                    });
                    let mut chars = texts.clone().flat_map(str::chars);
                    let first = chars.next();
                    let second = chars.next();
                    let is_space = |c: char| c == ' ' || c == '\t';
                    let ends_line = || {
                        second.into_iter().chain(chars).all(is_space)
                            && ids.get(at + texts.count()).is_none_or(|&n| {
                                matches!(self.arena.kind(n), Node::SoftBreak | Node::HardBreak)
                            })
                    };
                    first.is_some_and(is_space)
                        && !matches!(second, Some('\n' | '\r'))
                        && !ends_line()
                }
                _ => false,
            }
        };
        if !clear(nearest(true), true) || !clear(nearest(false), false) {
            return None;
        }
        let from_source = self.source_slice(id) == Some(text);
        let www = url.strip_prefix("http://") == Some(text) && text.starts_with("www.");
        let scheme = url == text && text.contains("://");
        if (www || scheme) && from_source {
            return Some((text.to_owned(), true));
        }
        self.angle_form(id).map(|form| (form, false))
    }

    /// Whether nothing is written before `ids[index]` in its inline
    /// content: every earlier sibling is an empty text.
    fn at_edge(&self, ids: &[NodeId], index: usize) -> bool {
        ids[..index]
            .iter()
            .all(|&id| matches!(self.arena.kind(id), Node::Text(t) if t.is_empty()))
    }

    /// A `<…>` autolink the core reads as the same link as `id`: one
    /// whose text is its destination, or an email address.
    fn angle_form(&self, id: NodeId) -> Option<String> {
        let Node::Link(data) = self.arena.kind(id) else {
            return None;
        };
        if data.image || data.title.is_some() {
            return None;
        }
        let text = self.link_text(id)?;
        let (text, url): (&str, &str) = (text.as_ref(), data.url.as_ref());
        if url == text || url.strip_prefix("mailto:") == Some(text) {
            let written = format!("<{text}>");
            return core_autolink(&written, url, text).then_some(written);
        }
        None
    }

    /// The text of the link `id`, when the link holds text alone. An
    /// escape or a character reference in the source splits a text in
    /// two nodes, and what is written reads back as one, so a link's
    /// form goes by its whole text: the form is then the same when the
    /// written document is written again.
    fn link_text(&self, id: NodeId) -> Option<Cow<'_, str>> {
        match self.arena.children(id) {
            [] => None,
            [kid] => match self.arena.kind(*kid) {
                Node::Text(text) => Some(Cow::Borrowed(text.as_ref())),
                _ => None,
            },
            kids => {
                let mut whole = String::new();
                for kid in kids {
                    let Node::Text(text) = self.arena.kind(*kid) else {
                        return None;
                    };
                    whole.push_str(text);
                }
                Some(Cow::Owned(whole))
            }
        }
    }

    /// Whether an email address written bare is linked by the autolink
    /// extension on its own, and cannot open anything else: its edges
    /// are not emphasis delimiters, and smart typography sees no dash or
    /// ellipsis in it.
    fn bare_email(&self, text: &str) -> bool {
        if text.starts_with('_') || text.ends_with('_') {
            return false;
        }
        if self.escapes.smart && (text.contains("--") || text.contains("..")) {
            return false;
        }
        let Some(autolink) = self.syntax.autolink() else {
            return false;
        };
        let mut options = Options::new();
        options.extension(autolink);
        let document = zmark_core::parser::parse_with(text, &options);
        let arena = &document.arena;
        let [paragraph] = arena.children(document.root) else {
            return false;
        };
        let [link] = non_empty(arena, *paragraph)[..] else {
            return false;
        };
        let Node::Link(data) = arena.kind(link) else {
            return false;
        };
        let [kid] = arena.children(link) else {
            return false;
        };
        data.url.strip_prefix("mailto:") == Some(text)
            && matches!(arena.kind(*kid), Node::Text(t) if t.as_ref() == text)
    }

    /// The source text of a `<…>` autolink whose text is what the angle
    /// brackets hold, which reads back as the same link anywhere.
    fn source_angle(&self, id: NodeId) -> Option<&'s str> {
        let [kid] = self.arena.children(id) else {
            return None;
        };
        let Node::Text(text) = self.arena.kind(*kid) else {
            return None;
        };
        let slice = self.source_slice(id)?;
        let inner = slice.strip_prefix('<')?.strip_suffix('>')?;
        (inner == text.as_ref()).then_some(slice)
    }

    /// The box state of a task list item, when the task list claimed it.
    fn task_box(&self, item: NodeId) -> Option<bool> {
        let owner = self.arena.extension_of(item)?;
        if self.syntax.name_at(owner)? != "tasklist" {
            return None;
        }
        Some(matches!(
            self.arena.attr(item, "checked"),
            Some(AttrValue::Bool(true))
        ))
    }

    /// Whether a core node was claimed by an extension that renders it
    /// its own way, so only its source text keeps it as it was.
    fn claimed_by_other(&self, id: NodeId) -> bool {
        if matches!(self.arena.kind(id), Node::Extension(_)) {
            return false;
        }
        let Some(owner) = self.arena.extension_of(id) else {
            return false;
        };
        match self.syntax.name_at(owner) {
            Some(name) => {
                !CLAIMS_WRITTEN_AS_CORE.contains(&name) && self.source_slice(id).is_some()
            }
            None => false,
        }
    }

    /// Copies a top-level block from the source, whole lines, and marks
    /// the link reference definitions inside it as written.
    fn copy_block(&mut self, id: NodeId) {
        let Some(source) = self.source else {
            return;
        };
        if let Node::Extension(ext) = self.arena.kind(id) {
            if self.syntax.builtin(&ext.kind) == Some(Builtin::FrontMatter) {
                // Which line ends the prologue depends on how its lines
                // end, so it keeps them.
                return self.front_matter(ext);
            }
        }
        let span = self.arena.span(id);
        // Whole lines, so a span from an extension that leaves the source
        // or cuts a character does no harm.
        let start = self.line_start_of(span.start);
        let next_line = self.line_starts.partition_point(|&start| start <= span.end);
        let end = self
            .line_starts
            .get(next_line)
            .copied()
            .unwrap_or(source.len());
        let end = end.max(start);
        for index in self.defs_within(start, end) {
            self.def_written[index] = true;
        }
        let text = source[start..end].trim_end_matches(['\n', '\r']);
        for line in split_lines(text) {
            self.out.push_str(line);
            self.out.push('\n');
        }
    }

    /// The source text of a node's span, when the source is known and
    /// the span lies on character boundaries inside it.
    fn source_slice(&self, id: NodeId) -> Option<&'s str> {
        let source = self.source?;
        let span = self.arena.span(id);
        source.get(span.start..span.end)
    }

    /// The source lines of a node's span. Each line after the first
    /// loses the container prefix it carried in the source: up to as
    /// many bytes as the span's first line started into its line, while
    /// they are spaces, tabs or block quote markers. The writer's own
    /// prefixes replace them.
    fn verbatim_lines(&self, id: NodeId) -> Vec<SourceLine<'s>> {
        let span = self.arena.span(id);
        self.source_lines(span.start, span.end)
    }

    /// The [`verbatim_lines`](Writer::verbatim_lines) of an inline node,
    /// as one text.
    fn verbatim_text(&self, id: NodeId) -> String {
        let lines: Vec<&str> = self
            .verbatim_lines(id)
            .iter()
            .map(|line| line.text)
            .collect();
        lines.join("\n")
    }

    /// The source lines of a list item an extension claimed, from just
    /// after its list marker: the writer writes its own marker.
    fn verbatim_item_lines(&self, item: NodeId) -> Vec<SourceLine<'s>> {
        let Some(text) = self.source_slice(item) else {
            return Vec::new();
        };
        let span = self.arena.span(item);
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        let rest = rest.strip_prefix(['-', '+', '*', '.', ')']).unwrap_or(rest);
        let spaces = rest.bytes().take(4).take_while(|&b| b == b' ').count();
        self.source_lines(span.end - rest.len() + spaces, span.end)
    }

    /// The lines of `source[start..end]`, prefixes stripped as
    /// [`Writer::verbatim_lines`] describes.
    fn source_lines(&self, start: usize, end: usize) -> Vec<SourceLine<'s>> {
        let Some(source) = self.source else {
            return Vec::new();
        };
        let Some(text) = source.get(start..end) else {
            return Vec::new();
        };
        let column = start - self.line_start_of(start);
        let mut lines: Vec<SourceLine<'s>> = Vec::new();
        for (index, line) in split_lines(text).into_iter().enumerate() {
            if index == 0 {
                lines.push(SourceLine {
                    text: line,
                    lazy: None,
                });
                continue;
            }
            let strip = line
                .bytes()
                .take(column)
                .take_while(|b| matches!(b, b' ' | b'\t' | b'>'))
                .count();
            lines.push(SourceLine {
                text: &line[strip..],
                lazy: (strip < column).then_some(line),
            });
        }
        if lines.last().is_some_and(|line| line.text.is_empty()) {
            lines.pop();
        }
        lines
    }

    /// Emits lines under the container's prefixes, `flp` on the first.
    /// Past the allowance a lazy line is written as it stands in the
    /// source.
    fn emit_lines(&mut self, lines: &[SourceLine<'_>], lp: Prefix, flp: Prefix) {
        if lines.is_empty() {
            self.push_prefix(flp);
            self.out.push('\n');
            return;
        }
        for (index, line) in lines.iter().enumerate() {
            match line.lazy {
                Some(whole) if self.spare == 0 && !whole.trim().is_empty() => {
                    self.out.push_str(whole);
                }
                _ => {
                    self.push_literal_prefix(if index == 0 { flp } else { lp }, line.text);
                    self.out.push_str(line.text);
                }
            }
            self.out.push('\n');
        }
    }
}

/// Whether `line` is indented code when it starts at `start`, a column
/// where its containers' content does.
fn reads_as_code(start: usize, line: &str) -> bool {
    let mut column = start;
    for c in line.chars() {
        match c {
            ' ' => column += 1,
            '\t' => column += 4 - column % 4,
            _ => break,
        }
    }
    column >= start + 4
}

/// Whether no line of the HTML block met its kind's end condition, so
/// that it ends only with its container.
fn html_left_open(data: &HtmlBlockData<'_>) -> bool {
    let has = |end: &str| data.literal.contains(end);
    match data.kind {
        1 => {
            let text = data.literal.to_ascii_lowercase();
            !["</script>", "</pre>", "</style>", "</textarea>"]
                .iter()
                .any(|end| text.contains(end))
        }
        2 => !has("-->"),
        3 => !has("?>"),
        4 => !has(">"),
        5 => !has("]]>"),
        // A blank line ends the other kinds.
        _ => false,
    }
}

/// Whether the raw HTML `tag` opens an HTML block even right after a
/// paragraph's line.
fn interrupts_a_paragraph(tag: &str) -> bool {
    let alone = parse_document(tag);
    alone.arena.children(alone.root).first().is_some_and(
        |&block| matches!(alone.arena.kind(block), Node::HtmlBlock(data) if data.kind != 7),
    )
}

/// Whether `line`, standing under fewer containers than the paragraph
/// before it, continues that paragraph. It does unless it opens a block
/// of its own, and a line that opens one there opens it at a document's
/// start too.
fn continues_lazily(line: &str) -> bool {
    let alone = parse_document(line);
    alone
        .arena
        .children(alone.root)
        .iter()
        .all(|&block| matches!(alone.arena.kind(block), Node::Paragraph))
}

/// A string attribute of an extension node.
fn str_attr<'n>(ext: &'n ExtNode, name: &str) -> Option<&'n str> {
    ext.attrs.iter().find_map(|(n, value)| match value {
        AttrValue::Str(text) if n == name => Some(text.as_str()),
        _ => None,
    })
}

/// The maximal trailing run of `#` characters in a heading body must not be
/// readable as the closing sequence: when a space (or the content start)
/// precedes the run, escape the run so the backslash breaks it up.
fn guard_heading_hashes(body: String) -> String {
    let trimmed = body.len() - body.trim_end_matches('#').len();
    if trimmed == 0 {
        return body;
    }
    let content = &body[..body.len() - trimmed];
    let before = content
        .chars()
        .next_back()
        .is_none_or(|c| c == ' ' || c == '\t');
    if !before {
        return body;
    }
    let mut out = content.to_string();
    for _ in 0..trimmed {
        out.push('\\');
        out.push('#');
    }
    out
}

/// Picks the rule characters for a thematic break. After a paragraph with
/// no blank line, `---` would read as a setext underline; and on a list
/// item's marker line the rule characters would merge with the marker into
/// one same-character run that is itself a rule (`- ---`), so the rule
/// character must differ from the marker's right before it.
fn thematic_rule(marker: Option<char>, after_para: bool) -> &'static str {
    for candidate in ["---", "***", "___"] {
        let ch = candidate.chars().next().unwrap_or_default();
        if after_para && ch == '-' {
            continue;
        }
        if marker == Some(ch) {
            continue;
        }
        return candidate;
    }
    "___"
}

/// The longest run of `ch` anywhere in `text`.
fn longest_run(text: &str, ch: char) -> usize {
    let mut longest = 0usize;
    let mut current = 0usize;
    for c in text.chars() {
        if c == ch {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

/// Writes a math span's source between dollar runs: one dollar for
/// inline math, and for display math the shortest run of two or more
/// that no run of dollars in the source matches, so none closes early.
fn encode_math(value: &str, display: bool) -> String {
    let mut fence = "$".to_owned();
    if display {
        let runs: HashSet<&str> = value.split(|c| c != '$').collect();
        fence.push('$');
        while runs.contains(fence.as_str()) {
            fence.push('$');
        }
    }
    format!("{fence}{value}{fence}")
}

/// Wraps raw code span content in a backtick fence that cannot collide with
/// it, padding with one space on both sides when either edge is a backtick.
fn encode_code_span(content: &str) -> String {
    // A line ending in a code span renders as a space, and the content
    // may have to fit on one line (an ATX heading, a table cell).
    let content = &content.replace("\r\n", " ").replace(['\r', '\n'], " ");
    let fence_len = 1.max(longest_run(content, '`') + 1);
    let fence = '`'.to_string().repeat(fence_len);
    let pad = content.starts_with('`') || content.ends_with('`');
    if pad {
        format!("{fence} {content} {fence}")
    } else {
        format!("{fence}{content}{fence}")
    }
}

/// Re-encodes a cleaned (entity-decoded, backslash-unescaped) info string so
/// it parses back to the same value: backslashes double, and entity-starting
/// ampersands and line ends become numeric references. A parsed info string
/// has no whitespace at its edges, however it was written.
fn encode_info(info: &str) -> String {
    let mut out = String::with_capacity(info.len());
    for (index, c) in info.char_indices() {
        match c {
            '\\' => out.push_str("\\\\"),
            '&' => push_ampersand(info, index, &mut out),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
    out
}

/// Re-encodes a cleaned link destination: the pointy `<...>` form when the
/// value holds whitespace, parentheses or angle brackets (with `<`, `>`,
/// `\` escaped and edge whitespace encoded), and bare otherwise.
fn encode_destination(dest: &str) -> String {
    let needs_pointy = dest.is_empty()
        || dest.chars().any(|c| {
            matches!(c, '(' | ')' | '<' | '>' | '\n' | '\r') || is_space(c) || c.is_ascii_control()
        });
    let mut body = String::with_capacity(dest.len());
    let chars: Vec<(usize, char)> = dest.char_indices().collect();
    for (position, &(index, c)) in chars.iter().enumerate() {
        match c {
            '\\' => body.push_str("\\\\"),
            '&' => push_ampersand(dest, index, &mut body),
            ' ' | '\t' if position == 0 || position + 1 == chars.len() => {
                body.push_str(if c == ' ' { "&#32;" } else { "&#9;" });
            }
            '\n' => body.push_str("&#10;"),
            '\r' => body.push_str("&#13;"),
            '<' => body.push_str("\\<"),
            '>' => body.push_str("\\>"),
            _ => body.push(c),
        }
    }
    if needs_pointy {
        format!("<{body}>")
    } else {
        body
    }
}

/// Re-encodes a cleaned link title in double quotes: backslashes and quotes
/// escaped, entity-starting ampersands and line breaks encoded.
fn encode_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for (index, c) in title.char_indices() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '&' => push_ampersand(title, index, &mut out),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
    out
}

/// Pushes `&` as `&amp;` when the following character could start an entity
/// reference, and as a plain ampersand otherwise.
fn push_ampersand(source: &str, index: usize, out: &mut String) {
    let rest = &source[index + 1..];
    let risky = rest
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '#');
    if risky {
        out.push_str("&amp;");
    } else {
        out.push('&');
    }
}

#[allow(clippy::too_many_arguments)]
/// Escapes decoded text so it re-parses to the same value: backslashes and
/// backticks always; `*` and `_` when they could open or close emphasis at
/// their position; brackets always; `<` as `\<`; ampersands that could
/// start an entity; `!` before a bracket. Embedded line breaks and leading
/// whitespace become numeric references, and the first printable character
/// of a line is escaped when it could start a block construct.
fn escape_text(
    value: &str,
    escapes: Escapes,
    prev_bound: Option<char>,
    prev0: Class,
    next_bound: Option<char>,
    next_eats_space: bool,
    prev_after_delim: bool,
    at_start: &mut bool,
    line_empty: &mut bool,
    digits: &mut u8,
    out: &mut String,
) {
    let chars: Vec<char> = value.chars().collect();
    let mut prev = prev0;
    let mut prev_is_delim = prev_after_delim;
    // Past the last character that is not a space or a tab, the rest of
    // the text is whitespace.
    let last_solid = chars.iter().rposition(|w| *w != ' ' && *w != '\t');
    for (index, &c) in chars.iter().enumerate() {
        // The character just before, inside this text; `None` at the
        // text's start, where the neighbor is another node.
        let prev_char: Option<char> = match index.checked_sub(1) {
            Some(at) => Some(chars[at]),
            None => prev_bound,
        };
        let next: Option<char> = chars.get(index + 1).copied().or(next_bound);
        let next2: Option<char> = chars.get(index + 2).copied();
        // A space the parser would not keep before what follows it, or
        // would strip at the block's edge, travels as a reference.
        let eaten = |at: usize| {
            let after = chars.get(at + 1).copied().or(next_bound);
            matches!(after, Some('\n' | '\r'))
                || (next_eats_space && last_solid.is_none_or(|last| last <= at))
        };
        // Whitespace written as a reference is punctuation to its
        // neighbors.
        let next_class = match chars.get(index + 1) {
            Some('\n' | '\r') => Class::Punct,
            Some(' ' | '\t') if eaten(index + 1) => Class::Punct,
            _ => next.map_or(Class::Edge, class_of),
        };
        if *at_start {
            *digits = 0;
        }
        if *digits > 0 {
            // The line holds nothing but digits so far: a period or a
            // parenthesis after them would complete a list marker, so it
            // is escaped. The digits may stand in earlier text nodes.
            if c.is_ascii_digit() && *digits < MARKER_DIGITS {
                *digits += 1;
                out.push(c);
                prev = class_of(c);
                continue;
            }
            *digits = 0;
            if matches!(c, '.' | ')') && matches!(chars.get(index + 1), None | Some(' ' | '\t')) {
                out.push('\\');
                out.push(c);
                prev = class_of(c);
                prev_is_delim = false;
                continue;
            }
        }
        if c == ' ' || c == '\t' {
            // A space the parser would not keep verbatim must travel as a
            // numeric reference: leading whitespace is stripped or
            // re-interpreted, trailing whitespace is stripped at the block
            // edge, a run before a hard break is swallowed by the break,
            // and a space next to an emphasis delimiter changes the
            // delimiter's flanking.
            if *at_start || prev_is_delim || eaten(index) {
                out.push_str(if c == ' ' { "&#32;" } else { "&#9;" });
                prev = Class::Punct;
                prev_is_delim = false;
                // The rendered line now carries content, even though the
                // logical leading-whitespace run continues.
                *line_empty = false;
                continue;
            }
            out.push(c);
            prev = Class::Ws;
            prev_is_delim = false;
            *at_start = false;
            *line_empty = false;
            continue;
        }
        if *at_start
            && (matches!(c, '-' | '+' | '*' | '_' | '=' | '#' | '>' | '~')
                || (c == ':' && escapes.colon))
        {
            out.push('\\');
            out.push(c);
            *at_start = false;
            *line_empty = false;
            prev = class_of(c);
            prev_is_delim = c == '*' || c == '_';
            continue;
        }
        if *at_start && c.is_ascii_digit() {
            *digits = 1;
        }
        *at_start = false;
        *line_empty = false;
        match c {
            '\\' => out.push_str("\\\\"),
            '`' => out.push_str("\\`"),
            '*' | '_' => {
                if could_flank(c, prev, next_class) {
                    out.push('\\');
                }
                out.push(c);
            }
            '[' | ']' => {
                out.push('\\');
                out.push(c);
            }
            '<' => out.push_str("\\<"),
            '&' => {
                let risky = matches!(next, Some(n) if n.is_ascii_alphanumeric() || n == '#');
                if risky {
                    out.push_str("&amp;");
                } else {
                    out.push('&');
                }
            }
            '\n' => {
                // Embedded newlines stay invisible in the output: a blank
                // line would split the paragraph, and even a single one
                // would change line-start context.
                out.push_str("&#10;");
                prev = Class::Punct;
                prev_is_delim = false;
                continue;
            }
            '\r' => {
                out.push_str("&#13;");
                prev = Class::Punct;
                prev_is_delim = false;
                continue;
            }
            '!' => {
                if next == Some('[') {
                    out.push_str("\\!");
                } else {
                    out.push('!');
                }
            }
            '~' | '$' | '=' if raw_trigger(&escapes, &chars, index) => out.push(c),
            '~' if escapes.tilde => out.push_str("\\~"),
            // Text the autolink extension left alone stays alone: a
            // `www.` or a `://` written as it was could start a link
            // where the original's context (an open bracket) kept it
            // from one.
            '.' if escapes.autolink
                && prev_char == Some('w')
                && index >= 3
                && chars[index - 3..index].iter().all(|w| *w == 'w') =>
            {
                out.push_str("\\.");
            }
            ':' if escapes.autolink && next == Some('/') && next2 == Some('/') => {
                out.push_str("\\:");
            }
            // `[^label]:` at a line's start opens a footnote definition;
            // after a reference, the colon stays text.
            ':' if escapes.footnote && prev_char == Some(']') => out.push_str("\\:"),
            '|' if escapes.pipe => out.push_str("\\|"),
            '$' if escapes.dollar => out.push_str("\\$"),
            '=' if escapes.equals => out.push_str("\\="),
            '"' | '\'' if escapes.smart => {
                out.push('\\');
                out.push(c);
            }
            '-' | '.' if escapes.smart && smart_run(c, prev_char, next) => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
        prev = class_of(c);
        // A literal `*` or `_` was written escaped, or raw because its
        // neighbors keep it from flanking; either way the whitespace
        // after it is written as it is.
        prev_is_delim = false;
    }
}

/// The most digits a list item's number can have.
const MARKER_DIGITS: u8 = 9;

/// Whether a `-` or `.` sits in a run of its own kind that smart
/// typography would turn into a dash or an ellipsis: next to another of
/// the same character.
fn smart_run(c: char, prev_char: Option<char>, next: Option<char>) -> bool {
    next == Some(c) || prev_char == Some(c)
}

/// Whether `written` parses, by the core alone, as a paragraph holding
/// one autolink to `url` whose text is `text`.
fn core_autolink(written: &str, url: &str, text: &str) -> bool {
    let document = zmark_core::parser::parse_document(written);
    let arena = &document.arena;
    let [paragraph] = arena.children(document.root) else {
        return false;
    };
    let [link] = non_empty(arena, *paragraph)[..] else {
        return false;
    };
    let Node::Link(data) = arena.kind(link) else {
        return false;
    };
    let [kid] = arena.children(link) else {
        return false;
    };
    data.url.as_ref() == url && matches!(arena.kind(*kid), Node::Text(t) if t.as_ref() == text)
}

/// The children of `id` without the empty texts some passes leave.
fn non_empty(arena: &Arena<'_>, id: NodeId) -> Vec<NodeId> {
    arena
        .children(id)
        .iter()
        .copied()
        .filter(|&kid| !matches!(arena.kind(kid), Node::Text(t) if t.is_empty()))
        .collect()
}

/// Whether a bare URL can go where `out` ends: after real whitespace or
/// at the edge of its inline content.
fn bare_fits(at_edge: bool, out: &str) -> bool {
    at_edge || out.is_empty() || out.ends_with([' ', '\t', '\n'])
}

/// Whether the trigger character at `index` is written raw: it sits on
/// the inner side of an emphasis delimiter run, no enclosing extension
/// span is closed by it, and the text's other inner edge is not the same
/// character (a raw pair could open a span of its own).
fn raw_trigger(escapes: &Escapes, chars: &[char], index: usize) -> bool {
    let c = chars[index];
    let on = match c {
        '~' => escapes.tilde,
        '$' => escapes.dollar,
        '=' => escapes.equals,
        _ => false,
    };
    if !on || escapes.enclosing.contains(c) {
        return false;
    }
    match escapes.trigger {
        Trigger::Escaped => return false,
        Trigger::Raw => return true,
        Trigger::Edges => {}
    }
    let last = index + 1 == chars.len();
    if index == 0 && escapes.inner_start {
        // A neighbor of the same character would run into it.
        return chars.get(1) != Some(&c);
    }
    if last && escapes.inner_end {
        let paired = escapes.inner_start && chars.first() == Some(&c);
        return !paired && index.checked_sub(1).map(|at| chars[at]) != Some(c);
    }
    false
}

/// Writes one link reference definition line into `out`.
fn push_def(out: &mut String, def: &SpannedDef<'_>, footnotes: bool) {
    // Label matching collapses whitespace, so a label that ran over
    // several lines is written on one: a continuation line would lose
    // its indentation the next time round.
    let label = def
        .def
        .label
        .trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r'));
    out.push('[');
    if footnotes && label.starts_with('^') {
        // `[^label]:` would open a footnote definition; a leading space,
        // which label matching ignores, keeps it a link reference
        // definition.
        out.push(' ');
    }
    let mut gap = false;
    for c in label.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            gap = true;
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(c);
    }
    out.push_str("]: ");
    out.push_str(&encode_destination(&def.def.destination));
    if let Some(title) = &def.def.title {
        out.push_str(" \"");
        out.push_str(&encode_title(title));
        out.push('"');
    }
    out.push('\n');
}

/// How text writes the characters that delimit extension spans (`~`,
/// `$`, `=`) when it does not escape them all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Trigger {
    /// Raw on the inner side of an emphasis run, escaped elsewhere.
    #[default]
    Edges,
    /// Raw everywhere except inside a span they would close.
    Raw,
    /// Escaped everywhere.
    Escaped,
}

/// One unit of inline content, as compared between a written body and
/// the tree it came from.
#[derive(Debug, PartialEq)]
enum Token {
    /// A node opening, by kind and payload.
    Open(String),
    /// A node closing.
    Close,
    /// Text, adjacent runs merged.
    Text(String),
}

/// A node and its subtree, flattened for comparison: kinds and the
/// payloads that reach the HTML, in order, with adjacent text merged and
/// line endings in code spans read as spaces. The walk keeps its own
/// stack, so a deep tree costs heap, not call stack.
fn push_tokens(arena: &Arena<'_>, id: NodeId, tokens: &mut Vec<Token>) {
    /// What is left to flatten: a node, or the close of one.
    enum Walk {
        Node(NodeId),
        Close,
    }
    let mut stack = vec![Walk::Node(id)];
    while let Some(walk) = stack.pop() {
        let Walk::Node(id) = walk else {
            tokens.push(Token::Close);
            continue;
        };
        let payload = match arena.kind(id) {
            Node::Text(text) => {
                if let Some(Token::Text(last)) = tokens.last_mut() {
                    last.push_str(text);
                } else if !text.is_empty() {
                    tokens.push(Token::Text(text.to_string()));
                }
                continue;
            }
            Node::CodeSpan(content) => {
                let content = content.replace("\r\n", " ").replace(['\r', '\n'], " ");
                format!("code {content}")
            }
            Node::InlineHtml(value) => format!("html {value}"),
            Node::SoftBreak => "soft".to_owned(),
            Node::HardBreak => "hard".to_owned(),
            Node::Emphasis => "em".to_owned(),
            Node::Strong => "strong".to_owned(),
            Node::Link(data) => format!("link {} {} {:?}", data.image, data.url, data.title),
            Node::Extension(ext) => {
                // Front matter is compared by its content alone: the writer
                // drops trailing blank lines from the copy.
                let attrs: Vec<_> = ext
                    .attrs
                    .iter()
                    .map(|(name, value)| match value {
                        AttrValue::Str(text) if name == "source" => {
                            (name.clone(), AttrValue::Str(text.trim_end().to_owned()))
                        }
                        _ => (name.clone(), value.clone()),
                    })
                    .collect();
                format!("{} {attrs:?}", ext.kind)
            }
            Node::List(data) => format!(
                "list {} {} {}",
                data.ordered,
                if data.ordered { data.start } else { 0 },
                data.tight
            ),
            Node::Heading(data) => format!("heading {}", data.level),
            Node::CodeBlock(data) => {
                let info = data.info.as_deref().filter(|info| !info.is_empty());
                format!("code_block {info:?} {}", data.literal)
            }
            Node::HtmlBlock(data) => format!("html_block {}", data.literal),
            other => other.kind_name().to_owned(),
        };
        tokens.push(Token::Open(payload));
        let attrs = arena.attrs(id);
        if !attrs.is_empty() {
            tokens.push(Token::Open(format!("attrs {attrs:?}")));
            tokens.push(Token::Close);
        }
        stack.push(Walk::Close);
        stack.extend(arena.children(id).iter().rev().map(|&kid| Walk::Node(kid)));
    }
}

#[cfg(test)]
mod tests {
    use super::{Chain, encode_code_span, mismatch};
    use zmark_core::extension::Options;
    use zmark_core::parser::{parse_document, parse_with};

    /// The blocks to write again are those between the ones that match
    /// from either end; where blocks came or went between two that match,
    /// those two.
    #[test]
    fn the_blocks_to_write_again_lie_between_the_ones_that_match() {
        let between = |blocks: &str, written: &str| {
            let source = |blocks: &str| blocks.split("").collect::<Vec<_>>().join("\n\n");
            let document = source(blocks);
            let range = mismatch(
                &parse_document(&document),
                &source(written),
                &Options::new(),
            );
            range.map(|range| (range.start, range.end))
        };
        assert_eq!(between("abc", "abc"), None);
        assert_eq!(between("abc", "axc"), Some((1, 2)));
        assert_eq!(between("abc", "xyz"), Some((0, 3)));
        assert_eq!(between("ab", "axb"), Some((0, 2)));
        assert_eq!(between("aa", "aaa"), Some((1, 2)));
        assert_eq!(between("aaa", "aa"), Some((2, 3)));
        assert_eq!(between("ab", "xab"), Some((0, 1)));
    }

    /// A code span's padding is there for a backtick at either edge, which
    /// no parsed span has: its text keeps the padding it was written with.
    #[test]
    fn a_code_span_is_padded_for_a_backtick_at_either_edge() {
        assert_eq!(encode_code_span("a`b"), "``a`b``");
        assert_eq!(encode_code_span("`a"), "`` `a ``");
        assert_eq!(encode_code_span("a`"), "`` a` ``");
    }

    /// A block that differs in any of its node's own values does not
    /// match, but for the blank lines after front matter, which
    /// the writer drops.
    #[test]
    fn blocks_match_only_when_their_values_do() {
        let mut options = Options::new();
        for extension in zmark_ext::by_name("all").expect("a built-in name") {
            options.extension(extension);
        }
        let matches = |source: &str, written| {
            mismatch(&parse_with(source, &options), written, &options).is_none()
        };
        assert!(matches("---\na\n---\n\n\nb", "---\na\n---\nb"));
        assert!(!matches("---\na\n---\n", "---\nb\n---\n"));
        assert!(matches("```a\n```\n", "~~~a\n~~~\n"));
        assert!(!matches("```a\n```\n", "```b\n```\n"));
        assert!(!matches("```a\n```\n", "```\n```\n"));
        assert!(matches("- [x] a\n", "* [X] a\n"));
        assert!(!matches("- [x] a\n", "- [ ] a\n"));
        assert!(!matches("[[a|b]]", "[[c|b]]"));
        assert!(!matches("$$a$$", "$$a $$"));
    }

    /// The canonical nesting a fully matched delimiter run of `total`
    /// characters splits into, outermost first: pairs of two close as
    /// strong from the inside out, and a leftover single character
    /// wraps them as emphasis.
    fn canonical_run(total: usize) -> Vec<u8> {
        let mut widths = vec![2; total / 2];
        if total % 2 == 1 {
            widths.insert(0, 1);
        }
        widths
    }

    /// The one flag a [`Chain`] keeps answers the canonical check the
    /// way comparing whole runs does, for every run up to eight deep.
    #[test]
    fn a_chain_is_canonical_exactly_when_its_run_is() {
        for len in 1..=8u32 {
            for bits in 0..(1u32 << len) {
                let widths: Vec<u8> = (0..len)
                    .map(|at| if bits >> at & 1 == 1 { 2 } else { 1 })
                    .collect();
                let chain = widths[1..]
                    .iter()
                    .fold(Chain::ONE, |chain, &width| chain.then(width));
                let total = widths.iter().map(|&width| usize::from(width)).sum();
                assert_eq!(
                    chain.canonical(),
                    canonical_run(total) == widths,
                    "for {widths:?}"
                );
            }
        }
    }
}
