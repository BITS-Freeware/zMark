//! The exporter: the zMark tree in, mdast nodes out.
//!
//! Positions come from the nodes' source spans plus small scans of the
//! source, replicating the reference's token extents: a paragraph extends
//! over its last line's trailing whitespace, a heading over its ATX line
//! or setext underline, a code block through its closing fence, and list
//! items and block quotes end with their last child.

mod ext;

use zmark_core::Document;
use zmark_core::arena::NodeId;
use zmark_core::node::{
    CodeBlockData, HeadingData, HtmlBlockData, LinkData, LinkRefKind, ListData, Node, SpannedDef,
};
use zmark_core::span::Span;

use std::cell::RefCell;

use crate::json_writer::JsonWriter;
use crate::nodes::{
    Break, COLLAPSED, Code, Deferred, Definition, Emphasis, FULL, Field, Html, Image,
    ImageReference, InlineCode, Link, LinkReference, List, ListItem, Mdast, Paragraph, Root,
    SHORTCUT, Strong, Text, ThematicBreak,
};
use crate::{Json, LineIndex, Position, position_for};

/// Exports a parsed document as an mdast tree.
///
/// `src` is the exact source the document was parsed from: positions
/// point back into it. The result is a pure tree; serialize it with
/// [`to_json`] for the reference implementation's exact byte shape.
///
/// The export builds one level of the tree at a time from a work list
/// and assembles the levels afterwards, so a document nested as deep as
/// its input allows exports without recursing; dropping the tree does
/// not recurse either. (Its derived `Clone`, `PartialEq` and `Debug`,
/// and serializing it through `serde` directly, do recurse.)
#[must_use]
pub fn to_mdast(src: &str, doc: &Document<'_>) -> Mdast {
    let lines = LineIndex::new(src);
    let cx = Cx {
        src,
        bytes: src.as_bytes(),
        lines: &lines,
        doc,
        deferred: RefCell::new(Vec::new()),
        slots: RefCell::new(0),
        marks: RefCell::new(None),
        homes: RefCell::new(None),
    };
    let mut children = cx.block_children(doc.root);
    // Build every deferred level. Building one can defer more, always
    // to a higher slot than its own.
    let mut built: Vec<Option<Vec<Mdast>>> = Vec::new();
    loop {
        let next = cx.deferred.borrow_mut().pop();
        let Some((slot, request)) = next else {
            break;
        };
        let content = match request {
            Request::Blocks(id) => cx.block_children(id),
            Request::Inlines(id) => cx.inlines(id),
            Request::Mixed(id) => cx.mixed_children(id),
        };
        if built.len() <= slot {
            built.resize_with(slot + 1, || None);
        }
        built[slot] = Some(content);
    }
    // Assemble from the highest slot down: a slot's placeholders all
    // name higher slots, which are complete by then.
    for slot in (0..built.len()).rev() {
        if let Some(mut content) = built[slot].take() {
            fill(&mut content, &mut built);
            built[slot] = Some(content);
        }
    }
    fill(&mut children, &mut built);
    Mdast::Root(Root {
        type_: "root",
        children,
        position: cx.position(0, src.len()),
    })
}

/// Replaces each placeholder in `nodes`, and in the children the same
/// builder call made, with its built slot. Spliced-in subtrees are
/// complete and not visited again, so the walk's depth is the depth of
/// one builder call's output, never the document's.
fn fill(nodes: &mut Vec<Mdast>, built: &mut [Option<Vec<Mdast>>]) {
    let old = std::mem::take(nodes);
    nodes.reserve(old.len());
    for mut node in old {
        if let Mdast::Deferred(Deferred(slot)) = &node {
            let slot = *slot;
            nodes.extend(built[slot].take().unwrap_or_default());
            continue;
        }
        if let Some(children) = node.children_mut() {
            fill(children, built);
        }
        nodes.push(node);
    }
}

/// A level of the tree still to build.
enum Request {
    /// A container's block children.
    Blocks(NodeId),
    /// A node's inline children.
    Inlines(NodeId),
    /// An unknown extension node carrying both block and inline children.
    Mixed(NodeId),
}

/// The source context of one export.
struct Cx<'a> {
    src: &'a str,
    bytes: &'a [u8],
    lines: &'a LineIndex,
    doc: &'a Document<'a>,
    /// Levels deferred and not yet built, with their slots.
    deferred: RefCell<Vec<(usize, Request)>>,
    /// The number of slots handed out.
    slots: RefCell<usize>,
    /// What [`Cx::list_end`] needs; computed on first use.
    marks: RefCell<Option<QuoteMarks>>,
    /// Every link reference definition paired with its home container
    /// and document-order index, sorted by `(home, index)`; computed on
    /// first use.
    homes: RefCell<Option<Vec<(NodeId, usize)>>>,
}

/// Which lines hold only block quote marks, and which of them each list
/// may take in.
struct QuoteMarks {
    /// Per line, the first line from it on that holds anything but
    /// block quote marks and whitespace, or holds no mark.
    run_end: Vec<usize>,
    /// Per line, where its content ends.
    content_end: Vec<usize>,
    /// Per container, the last source offset a list there may end at.
    limits: Vec<usize>,
}

impl<'a> Cx<'a> {
    /// A placeholder for a container's block children, built later.
    fn deferred_blocks(&self, id: NodeId) -> Vec<Mdast> {
        self.defer(Request::Blocks(id))
    }

    /// A placeholder for a node's inline children, built later.
    fn deferred_inlines(&self, id: NodeId) -> Vec<Mdast> {
        self.defer(Request::Inlines(id))
    }

    /// A placeholder for an unknown extension node's mixed block and
    /// inline children, built later.
    fn deferred_mixed(&self, id: NodeId) -> Vec<Mdast> {
        self.defer(Request::Mixed(id))
    }

    fn defer(&self, request: Request) -> Vec<Mdast> {
        let mut slots = self.slots.borrow_mut();
        let slot = *slots;
        *slots += 1;
        self.deferred.borrow_mut().push((slot, request));
        vec![Mdast::Deferred(Deferred(slot))]
    }

    /// The `position` for the byte span `[start, end)`.
    fn position(&self, start: usize, end: usize) -> Position {
        position_for(self.src, self.lines, start, end)
    }

    /// The node's span, on the source's character boundaries. The
    /// parser keeps every span there, but an extension can set any span
    /// it likes; one past the end or inside a character is taken back
    /// to the nearest boundary before it, so the export never slices
    /// the source inside a character.
    fn span(&self, id: NodeId) -> Span {
        let span = self.doc.arena.span(id);
        let start = crate::clamp_to_boundary(self.src, span.start);
        let end = crate::clamp_to_boundary(self.src, span.end).max(start);
        Span::new(start, end)
    }

    /// The node's kind.
    fn kind(&self, id: NodeId) -> &Node<'a> {
        self.doc.arena.kind(id)
    }

    /// Whether the kind can hold block children, and so can be a link
    /// reference definition's home: the document root, block quotes,
    /// lists, items and transparent extension nodes.
    fn is_container(kind: &Node<'a>) -> bool {
        matches!(
            kind,
            Node::Document | Node::BlockQuote | Node::List(_) | Node::Item(_) | Node::Extension(_)
        )
    }

    /// Exports one container's children, interleaving the link reference
    /// definitions homed here among them in source order.
    fn block_children(&self, id: NodeId) -> Vec<Mdast> {
        let homed = self.defs_homed_at(id);
        let kids = self.doc.arena.children(id);
        let mut out = Vec::with_capacity(kids.len() + homed.len());
        let mut next = 0usize;
        for &kid in kids {
            let kid_start = self.span(kid).start;
            while next < homed.len() && homed[next].span.start <= kid_start {
                out.push(self.def_node(homed[next]));
                next += 1;
            }
            match self.kind(kid) {
                Node::Document => out.extend(self.deferred_blocks(kid)),
                Node::Extension(node) => out.extend(self.ext_block(kid, node)),
                _ => out.push(self.block_entry(kid)),
            }
        }
        for def in &homed[next..] {
            out.push(self.def_node(def));
        }
        out
    }

    /// The link reference definitions whose home is this container: the
    /// deepest one that encloses the definition's span. Every
    /// definition's home is found once, on the first call.
    fn defs_homed_at(&self, id: NodeId) -> Vec<&'a SpannedDef<'a>> {
        if self.doc.defs.is_empty() {
            return Vec::new();
        }
        let mut homes = self.homes.borrow_mut();
        let entries = homes.get_or_insert_with(|| {
            let mut pairs: Vec<(NodeId, usize)> = Vec::with_capacity(self.doc.defs.len());
            let mut home = self.doc.root;
            for (index, def) in self.doc.defs.iter().enumerate() {
                home = self.def_home(def, home);
                pairs.push((home, index));
            }
            // In-place O(n log n) heapsort by `(home.index(), def_index)`:
            // avoids pulling `HashMap` and `slice::sort` into wasm.
            let key = |pair: (NodeId, usize)| (pair.0.index(), pair.1);
            let sift = |slice: &mut [(NodeId, usize)], mut root: usize, len: usize| {
                loop {
                    let left = root * 2 + 1;
                    if left >= len {
                        break;
                    }
                    let mut best = left;
                    let right = left + 1;
                    if right < len && key(slice[right]) > key(slice[left]) {
                        best = right;
                    }
                    if key(slice[root]) >= key(slice[best]) {
                        break;
                    }
                    slice.swap(root, best);
                    root = best;
                }
            };
            let len = pairs.len();
            for start in (0..len / 2).rev() {
                sift(&mut pairs, start, len);
            }
            for end in (1..len).rev() {
                pairs.swap(0, end);
                sift(&mut pairs, 0, end);
            }
            pairs
        });
        let target = id.index();
        let start = entries.partition_point(|&(home, _)| home.index() < target);
        let mut out = Vec::new();
        for &(home, index) in &entries[start..] {
            if home.index() != target {
                break;
            }
            out.push(&self.doc.defs[index]);
        }
        out
    }

    /// The container a definition belongs under, walking down through the
    /// containers whose spans enclose the definition. Blocks do not
    /// overlap, so at each level only the last child that starts before
    /// the definition can hold it. The walk starts at the closest
    /// container around `near`, the home of the definition
    /// before, that encloses this one: definitions come in the order of
    /// the document, so a deep home is walked to once, not for each.
    fn def_home(&self, def: &SpannedDef<'a>, near: NodeId) -> NodeId {
        let target = def.span;
        let mut current = near;
        while let Some(parent) = self.doc.arena.parent(current) {
            let span = self.span(current);
            if span.start <= target.start && target.end <= span.end {
                break;
            }
            current = parent;
        }
        loop {
            let kids = self.doc.arena.children(current);
            let after = kids.partition_point(|&kid| self.span(kid).start <= target.start);
            match after.checked_sub(1).map(|last| kids[last]) {
                Some(kid)
                    if Self::is_container(self.kind(kid)) && target.end <= self.span(kid).end =>
                {
                    current = kid;
                }
                _ => return current,
            }
        }
    }

    /// One block child as mdast: a container's own node or a leaf's.
    fn block_entry(&self, id: NodeId) -> Mdast {
        match self.kind(id) {
            Node::BlockQuote => self.block_quote(id),
            Node::List(_) => self.list(id),
            Node::Item(_) => self.item(id),
            _ => self.block_node(id),
        }
    }

    /// One block leaf as mdast.
    fn block_node(&self, id: NodeId) -> Mdast {
        match self.kind(id) {
            Node::Paragraph => self.paragraph(id),
            Node::Heading(data) => self.heading(id, data),
            Node::CodeBlock(data) => self.code_block(id, data),
            Node::HtmlBlock(data) => self.html_block(id, data),
            Node::ThematicBreak => self.thematic_break(id),
            kind => unreachable!("unexpected block kind {kind:?}"),
        }
    }

    /// A block quote: its children, spanning the quote's own span — the
    /// `>` markers' lines through the last line its flow consumed.
    fn block_quote(&self, id: NodeId) -> Mdast {
        let span = self.span(id);
        Mdast::BlockQuote(crate::nodes::BlockQuote {
            type_: "blockquote",
            children: self.deferred_blocks(id),
            position: self.position(span.start, span.end),
        })
    }

    /// A list: `ordered` and `start` from the list data, `spread` when a
    /// blank line sits right before any item's marker, spanning to the
    /// last item.
    fn list(&self, id: NodeId) -> Mdast {
        let span = self.span(id);
        let ListData { ordered, start, .. } = match self.kind(id) {
            Node::List(data) => data,
            _ => unreachable!("list kind checked"),
        };
        let end = self.list_end(id, span.end);
        Mdast::List(List {
            type_: "list",
            ordered: *ordered,
            start: ordered.then(|| *start),
            spread: self.list_spread(id),
            children: self.deferred_blocks(id),
            position: self.position(span.start, end),
        })
    }

    /// Whether the list is spread: a blank line at the list's own level in
    /// the gap between two consecutive items' spans. Lines inside an item
    /// (a block quote's blank continuation, an extracted definition) do
    /// not spread the list; trailing blank lines after the last item do
    /// not either.
    fn list_spread(&self, id: NodeId) -> bool {
        self.doc.arena.children(id).windows(2).any(|pair| {
            self.has_container_blank_line(self.span(pair[0]).end, self.span(pair[1]).start)
        })
    }

    /// A list item: `spread` from the blank lines between its children,
    /// `checked` from a task list box, or `None` without one,
    /// spanning the item's own span: its marker through its last
    /// consumed content.
    fn item(&self, id: NodeId) -> Mdast {
        let span = self.span(id);
        let _ = match self.kind(id) {
            Node::Item(data) => data,
            _ => unreachable!("item kind checked"),
        };
        // A task list item carries its box's state as an attribute.
        let checked = match self.doc.arena.extension_of(id) {
            Some(_) => match self.doc.arena.attr(id, "checked") {
                Some(zmark_core::extension::AttrValue::Bool(checked)) => Some(*checked),
                _ => None,
            },
            None => None,
        };
        Mdast::ListItem(ListItem {
            type_: "listItem",
            spread: self.item_spread(id),
            checked,
            children: self.deferred_blocks(id),
            position: self.position(span.start, span.end),
        })
    }

    /// Whether a blank line separates any two of the item's children:
    /// the reference marks an item spread when a blank line falls between
    /// its own blocks, not when one separates it from its siblings. The
    /// children run in output order, with the item's homed reference
    /// definitions spliced in by span start, so a blank line before a
    /// definition spreads the item too. A line holding only container
    /// prefixes and whitespace (the `>`s of enclosing block quotes) is
    /// blank at the item's own level.
    fn item_spread(&self, id: NodeId) -> bool {
        self.ordered_extents(id)
            .windows(2)
            .any(|pair| self.has_container_blank_line(pair[0].1, pair[1].0))
    }

    /// The source extents of a container's mdast children in output
    /// order: its own children, with the definitions homed here spliced
    /// in by start, as `block_children` orders them.
    fn ordered_extents(&self, id: NodeId) -> Vec<(usize, usize)> {
        let homed: Vec<(usize, usize)> = self
            .defs_homed_at(id)
            .into_iter()
            .map(|def| (def.span.start, def.span.end))
            .collect();
        let mut out = Vec::new();
        let mut next = 0usize;
        for &kid in self.doc.arena.children(id) {
            let kid_start = self.span(kid).start;
            while next < homed.len() && homed[next].0 <= kid_start {
                out.push(homed[next]);
                next += 1;
            }
            out.push((kid_start, self.span(kid).end));
        }
        out.extend_from_slice(&homed[next..]);
        out
    }

    /// Whether a line that is blank at this container level, only
    /// whitespace and container prefixes, lies whole between the end of
    /// one block and the start of the next. The line the next block
    /// starts on is not blank, whatever its bytes are.
    fn has_container_blank_line(&self, from: usize, to: usize) -> bool {
        let mut first = self.lines.line_containing(from);
        if self.lines.line_start(first) != from {
            first += 1;
        }
        (first..self.lines.line_count())
            .map(|line| {
                let start = self.lines.line_start(line);
                (start, self.line_content_end(start))
            })
            .take_while(|&(_, end)| end < to)
            .any(|(start, end)| {
                self.bytes[start..end]
                    .iter()
                    .all(|byte| is_blank_byte(*byte) || *byte == b'>')
            })
    }

    /// A paragraph: its merged inline children, spanning the
    /// paragraph's own span.
    fn paragraph(&self, id: NodeId) -> Mdast {
        let span = self.span(id);
        let children = self.inlines(id);
        let mut start = span.start;
        // A task list item's first paragraph starts after its box when its
        // first child is text and at the box otherwise: the reference
        // takes the box out of a leading text node and moves the
        // paragraph's start with it, and leaves the start alone when
        // there is no text to take it from.
        if let Some(parent) = self.doc.arena.parent(id) {
            if !matches!(children.first(), Some(Mdast::Text(_)))
                && self.doc.arena.children(parent).first() == Some(&id)
                && self.doc.arena.extension_of(parent).is_some()
                && self.doc.arena.attr(parent, "checked").is_some()
            {
                let item_start = self.span(parent).start;
                let line_end = self.line_content_end(item_start);
                if let Some(at) = self.src[item_start..line_end].find('[') {
                    start = start.min(item_start + at);
                }
            }
        }
        Mdast::Paragraph(Paragraph {
            type_: "paragraph",
            children,
            position: self.position(start, span.end),
        })
    }

    /// A heading: `depth` from the level, spanning the heading's own span:
    /// an ATX line from its `#` to the line's char end, or, for setext,
    /// the paragraph's content start through the underline's char end.
    fn heading(&self, id: NodeId, data: &HeadingData) -> Mdast {
        let span = self.span(id);
        let children = self.inlines(id);
        // The heading identifiers extension sets the heading's `id`.
        let ids = match self.doc.arena.extension_of(id) {
            Some(_) => match self.doc.arena.attr(id, "id") {
                Some(zmark_core::extension::AttrValue::Str(heading_id)) => Some(Json::object([(
                    "hProperties",
                    Json::object([("id", Json::from(heading_id.as_str()))]),
                )])),
                _ => None,
            },
            None => None,
        };
        Mdast::Heading(crate::nodes::Heading {
            type_: "heading",
            depth: data.level,
            children,
            data: ids,
            position: self.position(span.start, span.end),
        })
    }

    /// A code block: the literal without its final newline, spanning the
    /// block's own span — its first byte through its last consumed line's
    /// char end (a closing fence's, or past the final newline at the
    /// source's end for an unclosed fence).
    fn code_block(&self, id: NodeId, data: &CodeBlockData<'a>) -> Mdast {
        let span = self.span(id);
        let value = data.literal.strip_suffix('\n').unwrap_or(&data.literal);
        let (lang, meta) = split_info(data.info.as_deref());
        Mdast::Code(Code {
            type_: "code",
            lang,
            meta,
            value: value.to_string(),
            position: self.position(span.start, span.end),
        })
    }

    /// A raw HTML block: the literal without its final newline, spanning
    /// the block's own span — its first byte through its last line's char
    /// end.
    fn html_block(&self, id: NodeId, data: &HtmlBlockData<'a>) -> Mdast {
        let span = self.span(id);
        let value = data.literal.strip_suffix('\n').unwrap_or(&data.literal);
        Mdast::Html(Html {
            type_: "html",
            value: value.to_string(),
            position: self.position(span.start, span.end),
        })
    }

    /// A thematic break: the marker character through the line's char end.
    fn thematic_break(&self, id: NodeId) -> Mdast {
        let span = self.span(id);
        Mdast::ThematicBreak(ThematicBreak {
            type_: "thematicBreak",
            position: self.position(span.start, span.end),
        })
    }

    /// One link reference definition as mdast. The label is the source
    /// text between the brackets, untrimmed across its lines, with
    /// escapes and character references resolved; the identifier is the
    /// normalized form of the raw label.
    fn def_node(&self, def: &SpannedDef<'a>) -> Mdast {
        Mdast::Definition(Definition {
            type_: "definition",
            identifier: zmark_core::parser::normalize_label(&def.def.label),
            label: zmark_core::parser::decode_label(&self.raw_def_label(def)),
            title: def
                .titled
                .then(|| def.def.title.as_deref().map(str::to_string))
                .flatten(),
            url: def.def.destination.to_string(),
            position: self.position(def.span.start, def.span.end),
        })
    }

    /// The definition's label as the source has it, between the brackets:
    /// to the first unescaped `]`, untrimmed.
    fn raw_def_label(&self, def: &SpannedDef<'a>) -> String {
        let after = &self.src[def.span.start + 1..def.span.end];
        let mut escaped = false;
        let close = after.bytes().position(|byte| {
            let closes = byte == b']' && !escaped;
            escaped = byte == b'\\' && !escaped;
            closes
        });
        close.map_or(&*def.def.label, |at| &after[..at]).to_string()
    }

    /// Where a list ends whose items end at `end`: lines after them that
    /// hold nothing but the marks of the block quotes around the list
    /// belong to it, as the reference has it. A line past the list's
    /// limit is not one of those: its `>` opens the next block, or no
    /// quote around the list reaches it. True blank lines never extend
    /// a list.
    fn list_end(&self, id: NodeId, end: usize) -> usize {
        let line = self.lines.line_containing(end) + 1;
        let mut marks = self.marks.borrow_mut();
        let marks = marks.get_or_insert_with(|| self.quote_marks());
        let run = marks.run_end.get(line).copied().unwrap_or(line);
        if run == line {
            return end;
        }
        // The run's lines whose content the limit covers.
        let limit = marks.limits[id.index()];
        let mut past = self.lines.line_containing(limit);
        if marks.content_end[past] <= limit {
            past += 1;
        }
        match run.min(past) {
            to if to > line => marks.content_end[to - 1],
            _ => end,
        }
    }

    /// The lines [`Cx::list_end`] asks about, and each list's limit,
    /// worked out once for the document.
    fn quote_marks(&self) -> QuoteMarks {
        let count = self.lines.line_count();
        let mut run_end = vec![count; count];
        let mut content_end = vec![0; count];
        let mut next = count;
        for line in (0..count).rev() {
            let start = self.lines.line_start(line);
            content_end[line] = self.line_content_end(start);
            let bytes = &self.bytes[start..content_end[line]];
            if !bytes.contains(&b'>')
                || !bytes.iter().all(|byte| matches!(byte, b'>' | b' ' | b'\t'))
            {
                next = line;
            }
            run_end[line] = next;
        }
        // Top down: a block's limit is its parent's, or the byte before
        // the block after it. A block of the document has the document's,
        // which claims no line; the blocks in it have its own end.
        let mut limits = vec![0; self.doc.arena.len()];
        let mut pending = vec![self.doc.root];
        while let Some(id) = pending.pop() {
            let kids = self.doc.arena.children(id);
            for (index, &kid) in kids.iter().enumerate() {
                if !Self::is_container(self.kind(kid)) {
                    continue;
                }
                let mut limit = match id == self.doc.root {
                    true => self.span(kid).end,
                    false => limits[id.index()],
                };
                if let Some(&after) = kids.get(index + 1) {
                    limit = limit.min(self.span(after).start.saturating_sub(1));
                }
                limits[kid.index()] = limit;
                pending.push(kid);
            }
        }
        QuoteMarks {
            run_end,
            content_end,
            limits,
        }
    }

    /// A node's inline children, with each unresolved footnote
    /// reference replaced by the literal text it holds: the reference
    /// parses no reference there, so its text merges with the text
    /// around it.
    fn inline_kids(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut pending: Vec<NodeId> = self.doc.arena.children(id).iter().rev().copied().collect();
        while let Some(kid) = pending.pop() {
            if ext::is_unresolved_reference(self.kind(kid)) {
                pending.extend(self.doc.arena.children(kid).iter().rev());
            } else {
                out.push(kid);
            }
        }
        out
    }

    /// Exports one leaf's inline children: adjacent text and soft breaks
    /// merge into one `text` node, as the reference emits no soft-break
    /// node.
    fn inlines(&self, id: NodeId) -> Vec<Mdast> {
        let kids = self.inline_kids(id);
        self.inlines_from(&kids)
    }

    /// Exports an unknown extension node whose children mix block and
    /// inline nodes, grouping contiguous inline runs and dispatching
    /// block children individually so no valid tree can panic.
    fn mixed_children(&self, id: NodeId) -> Vec<Mdast> {
        let kids = self.doc.arena.children(id);
        let mut out = Vec::with_capacity(kids.len());
        let mut run = Vec::new();
        let flush = |run: &mut Vec<NodeId>, out: &mut Vec<Mdast>| {
            if !run.is_empty() {
                out.extend(self.inlines_from(run));
                run.clear();
            }
        };
        for &kid in kids {
            let kind = self.kind(kid);
            if ext::is_block_kind(kind) {
                flush(&mut run, &mut out);
                match kind {
                    Node::Document => out.extend(self.deferred_blocks(kid)),
                    Node::Extension(node) => out.extend(self.ext_block(kid, node)),
                    _ => out.push(self.block_entry(kid)),
                }
            } else if ext::is_unresolved_reference(kind) {
                run.extend_from_slice(self.doc.arena.children(kid));
            } else {
                run.push(kid);
            }
        }
        flush(&mut run, &mut out);
        out
    }

    fn inlines_from(&self, kids: &[NodeId]) -> Vec<Mdast> {
        let mut nodes = Vec::new();
        let mut i = 0usize;
        while i < kids.len() {
            let kid = kids[i];
            match self.kind(kid) {
                Node::Text(_) | Node::SoftBreak => {
                    let start = self.span(kid).start;
                    let mut value = String::new();
                    let mut end = start;
                    while i < kids.len() {
                        match self.kind(kids[i]) {
                            Node::Text(text) => {
                                value.push_str(text);
                                end = self.span(kids[i]).end;
                            }
                            Node::SoftBreak => {
                                // The break contributes the source's own
                                // line ending bytes: `\r` and `\r\n` stay
                                // themselves in the value.
                                let span = self.span(kids[i]);
                                value.push_str(self.line_ending_text(span.end));
                                end = span.end;
                            }
                            _ => break,
                        }
                        i += 1;
                    }
                    // An extension can leave an empty text node behind
                    // (an autolink's rewind empties the text before it);
                    // mdast has no empty text.
                    if value.is_empty() {
                        continue;
                    }
                    nodes.push(Mdast::Text(Text {
                        type_: "text",
                        value,
                        position: self.position(start, end),
                    }));
                }
                Node::HardBreak => {
                    let span = self.span(kid);
                    nodes.push(Mdast::Break(Break {
                        type_: "break",
                        position: self.position(span.start, span.end),
                    }));
                    i += 1;
                }
                Node::CodeSpan(value) => {
                    let span = self.span(kid);
                    nodes.push(Mdast::InlineCode(InlineCode {
                        type_: "inlineCode",
                        // The reference's value: the raw content with one
                        // leading and trailing whitespace byte removed.
                        value: zmark_core::code_span_value(value),
                        position: self.position(span.start, span.end),
                    }));
                    i += 1;
                }
                Node::InlineHtml(value) => {
                    let span = self.span(kid);
                    nodes.push(Mdast::Html(Html {
                        type_: "html",
                        value: value.to_string(),
                        position: self.position(span.start, span.end),
                    }));
                    i += 1;
                }
                Node::Emphasis => {
                    let span = self.span(kid);
                    nodes.push(Mdast::Emphasis(Emphasis {
                        type_: "emphasis",
                        children: self.deferred_inlines(kid),
                        position: self.position(span.start, span.end),
                    }));
                    i += 1;
                }
                Node::Strong => {
                    let span = self.span(kid);
                    nodes.push(Mdast::Strong(Strong {
                        type_: "strong",
                        children: self.deferred_inlines(kid),
                        position: self.position(span.start, span.end),
                    }));
                    i += 1;
                }
                Node::Link(data) => {
                    let span = self.span(kid);
                    nodes.push(self.link_node(kid, data, span));
                    i += 1;
                }
                Node::Extension(node) => {
                    let _span = self.span(kid);
                    nodes.push(self.ext_inline(kid, node));
                    i += 1;
                }
                kind => unreachable!("unexpected inline kind {kind:?}"),
            }
        }
        nodes
    }

    /// One link or image as mdast: reference forms become
    /// `linkReference`/`imageReference`, images flatten their label to
    /// `alt`, and links keep their children.
    fn link_node(&self, id: NodeId, data: &LinkData<'a>, span: Span) -> Mdast {
        let position = self.position(span.start, span.end);
        let url = data.url.to_string();
        let title = data.title.as_deref().map(str::to_string);
        if data.image {
            let alt = self.alt_children(id);
            return match &data.reference {
                Some(reference) => Mdast::ImageReference(ImageReference {
                    type_: "imageReference",
                    alt,
                    position,
                    label: zmark_core::parser::decode_label(&reference.label),
                    identifier: zmark_core::parser::normalize_label(&reference.label),
                    reference_type: ref_type(reference.kind).to_string(),
                }),
                None => Mdast::Image(Image {
                    type_: "image",
                    title,
                    url,
                    alt,
                    position,
                }),
            };
        }
        let children = self.deferred_inlines(id);
        match &data.reference {
            Some(reference) => Mdast::LinkReference(LinkReference {
                type_: "linkReference",
                children,
                position,
                label: zmark_core::parser::decode_label(&reference.label),
                identifier: zmark_core::parser::normalize_label(&reference.label),
                reference_type: ref_type(reference.kind).to_string(),
            }),
            None => Mdast::Link(Link {
                type_: "link",
                title,
                url,
                children,
                position,
            }),
        }
    }

    /// An image or image reference's `alt`: the label flattened, with
    /// soft breaks as newlines, hard breaks dropped, code spans and raw
    /// HTML verbatim, and nested constructs recursed.
    /// The walk keeps its own work list, so nesting of any depth
    /// flattens without recursing.
    fn alt_children(&self, id: NodeId) -> String {
        let mut out = String::new();
        let mut pending: Vec<NodeId> = self.doc.arena.children(id).iter().rev().copied().collect();
        while let Some(id) = pending.pop() {
            match self.kind(id) {
                Node::Text(text) => out.push_str(text),
                Node::SoftBreak => out.push_str(self.line_ending_text(self.span(id).end)),
                // A hard break contributes nothing to `alt`.
                Node::HardBreak => {}
                Node::CodeSpan(value) => out.push_str(value),
                Node::InlineHtml(value) => out.push_str(value),
                Node::Emphasis | Node::Strong | Node::Link(_) | Node::Extension(_) => {
                    pending.extend(self.doc.arena.children(id).iter().rev());
                }
                kind => unreachable!("unexpected alt kind {kind:?}"),
            }
        }
        out
    }

    /// The line ending that ends at `at`: the bytes of a `\n`, a `\r` or
    /// a `\r\n` pair, whichever the source wrote there.
    fn line_ending_text(&self, at: usize) -> &'static str {
        match (self.bytes.get(at - 1), self.bytes.get(at.wrapping_sub(2))) {
            (Some(b'\n'), Some(b'\r')) => "\r\n",
            (Some(b'\r'), _) => "\r",
            _ => "\n",
        }
    }

    /// The end of the line's content at or after `at`: the offset of the
    /// line's ending, or the source's end.
    fn line_content_end(&self, at: usize) -> usize {
        let mut i = at;
        while i < self.bytes.len() && !matches!(self.bytes[i], b'\n' | b'\r') {
            i += 1;
        }
        i
    }
}

/// Whether the kind is inline content.
fn is_inline_kind(kind: &Node<'_>) -> bool {
    matches!(
        kind,
        Node::Text(_)
            | Node::SoftBreak
            | Node::HardBreak
            | Node::CodeSpan(_)
            | Node::InlineHtml(_)
            | Node::Emphasis
            | Node::Strong
            | Node::Link(_)
    )
}

/// A byte that makes a line blank: the spec's whitespace except the line
/// endings themselves.
fn is_blank_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\x0B' | b'\x0C')
}

/// Splits a code block's info string into `lang` and `meta` at the first
/// space or tab.
fn split_info(info: Option<&str>) -> (Option<String>, Option<String>) {
    match info {
        None => (None, None),
        Some(info) => match info.find([' ', '\t']) {
            Some(at) => (
                Some(info[..at].to_string()),
                Some(info[at + 1..].to_string()),
            ),
            None => (Some(info.to_string()), None),
        },
    }
}

/// The `referenceType` string for a reference form.
fn ref_type(kind: LinkRefKind) -> &'static str {
    match kind {
        LinkRefKind::Full => FULL,
        LinkRefKind::Collapsed => COLLAPSED,
        LinkRefKind::Shortcut => SHORTCUT,
    }
}

/// The mdast tree as JSON text, compact or pretty.
///
/// Byte for byte what `serde_json` writes for the tree, the serialization
/// the reference implementation's fixture comparisons use. This is what
/// `zmark render --format mdast` prints. It writes from a work stack, so
/// a tree of any depth serializes without recursing.
#[must_use]
pub fn to_json(mdast: &Mdast, pretty: bool) -> String {
    /// One pending piece of the serialization.
    enum Step<'t> {
        /// A node as the next value; `element` when it is an array
        /// element rather than the root.
        Node(&'t Mdast, bool),
        /// A node's fields from `next` on, then its closing brace.
        Rest(Vec<(&'static str, Field<'t>)>, usize),
        /// Closes a `children` array.
        EndChildren,
    }
    let mut out = JsonWriter::new(pretty);
    let mut stack = vec![Step::Node(mdast, false)];
    while let Some(step) = stack.pop() {
        let (fields, from) = match step {
            Step::Node(node, element) => {
                if element {
                    out.element();
                }
                out.begin_object();
                (node.fields(), 0)
            }
            Step::Rest(fields, from) => (fields, from),
            Step::EndChildren => {
                out.end_array();
                continue;
            }
        };
        let mut index = from;
        let mut descended = false;
        while index < fields.len() {
            let (key, field) = &fields[index];
            index += 1;
            match field {
                Field::Value(value) => {
                    out.key(key);
                    value.write_json(&mut out);
                }
                Field::Children(children) => {
                    out.key(key);
                    out.begin_array();
                    let children = *children;
                    stack.push(Step::Rest(fields, index));
                    stack.push(Step::EndChildren);
                    for child in children.iter().rev() {
                        stack.push(Step::Node(child, true));
                    }
                    descended = true;
                    break;
                }
            }
        }
        if !descended {
            out.end_object();
        }
    }
    out.finish()
}
