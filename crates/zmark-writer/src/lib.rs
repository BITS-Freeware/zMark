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

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{AttrValue, ExtNode, Options};
use zmark_core::node::{CodeBlockData, ListData, Node, SpannedDef};
use zmark_core::parser::Document;
use zmark_core::unicode::{is_punct_or_symbol, is_space};

use syntax::{Builtin, Escapes, Syntax};

/// Serializes `document` back to normalized CommonMark source.
///
/// The output is deterministic: the same tree always serializes to the same
/// text. It ends with a single newline after the last block, and every link
/// reference definition the document carries is re-emitted at the end in
/// `[label]: destination "title"` form.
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
    let mut out = source.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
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
    let mut writer = Writer {
        arena: &document.arena,
        out: String::new(),
        last_list_marker: None,
        source,
        syntax,
        escapes,
        defs: &document.defs,
        def_written: vec![false; document.defs.len()],
        floor: 0,
        enclosing: Vec::new(),
        modes: modes.to_vec(),
    };
    let roots: Vec<NodeId> = document.arena.children(document.root).to_vec();
    writer.blocks(&roots, "", "", Sep::Blank);
    let rest: Vec<usize> = (0..document.defs.len())
        .filter(|&index| !writer.def_written[index])
        .collect();
    if !rest.is_empty() {
        if !writer.out.is_empty() {
            writer.out.push('\n');
        }
        for index in rest {
            writer.write_def(&document.defs[index], "");
        }
    }
    writer.out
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

/// A run of same-character emphasis delimiters at one boundary: the widths
/// (1 for emphasis, 2 for strong) of the nested emphasis nodes, outermost
/// first, and — for a closing run — the character that follows the
/// outermost closer, which decides whether a member may switch to the
/// other marker character.
struct Touch {
    ch: char,
    widths: Vec<u8>,
    after: Option<char>,
}

/// The canonical nesting a fully matched delimiter run of `total` characters
/// splits into, outermost first: pairs of two close as strong from the
/// inside out, and a leftover single character wraps as emphasis.
fn canonical_run(total: u8) -> Vec<u8> {
    let mut seq: Vec<u8> = Vec::new();
    let mut rest = total;
    while rest >= 2 {
        seq.push(2);
        rest -= 2;
    }
    if rest == 1 {
        seq.push(1);
    }
    seq.reverse();
    seq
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

struct Writer<'a, 's> {
    arena: &'a Arena<'a>,
    out: String,
    /// The marker the writer chose for the list it emitted last, so a
    /// following sibling list can pick a marker that keeps the two from
    /// re-parsing as one.
    last_list_marker: Option<(bool, char)>,
    /// The text the document was parsed from, when the caller gave it:
    /// the source of verbatim copies.
    source: Option<&'s str>,
    /// The registered extensions, by name and by kind.
    syntax: Syntax,
    /// The characters text must escape for the registered built-ins.
    escapes: Escapes,
    /// The document's link reference definitions.
    defs: &'a [SpannedDef<'a>],
    /// Which definitions were already written in place; the rest go
    /// at the end.
    def_written: Vec<bool>,
    /// The source offset where the block being written may start: the
    /// end of its previous sibling. Definitions after it belong to the
    /// gap before the block.
    floor: usize,
    /// The delimiter characters of the extension spans being written
    /// around the current inline content, which must stay escaped.
    enclosing: Vec<char>,
    /// How each top-level block is written; empty when every block is
    /// written in normalized form. Taken by the first, top-level call
    /// of [`Writer::blocks`].
    modes: Vec<Mode>,
}

impl<'a, 's> Writer<'a, 's> {
    /// Writes a run of sibling blocks into the current container.
    fn blocks(&mut self, ids: &[NodeId], lp: &str, flp: &str, sep: Sep) {
        let modes = std::mem::take(&mut self.modes);
        let mut prev_para = false;
        let mut prev_kind_list = false;
        let mut prev_list_marker: Option<(bool, char)> = None;
        for (index, &id) in ids.iter().enumerate() {
            if index > 0 && sep == Sep::Blank {
                self.separator(lp);
            }
            let first = if index == 0 { flp } else { lp };
            let adjacency = if index > 0 && prev_kind_list {
                prev_list_marker
            } else {
                None
            };
            if index > 0 {
                self.floor = self.arena.span(ids[index - 1]).end;
            }
            match modes.get(index) {
                Some(Mode::Copy) => self.copy_block(id),
                Some(&Mode::Write(trigger)) => {
                    self.escapes.trigger = trigger;
                    self.block(id, lp, first, prev_para && sep == Sep::Tight, adjacency);
                    self.escapes.trigger = Trigger::Edges;
                }
                None => self.block(id, lp, first, prev_para && sep == Sep::Tight, adjacency),
            }
            prev_kind_list = matches!(self.arena.kind(id), Node::List(_));
            prev_list_marker = if prev_kind_list {
                self.last_list_marker
            } else {
                None
            };
            prev_para = matches!(self.arena.kind(id), Node::Paragraph);
        }
    }

    /// Writes one blank separator line at the container's own level.
    fn separator(&mut self, lp: &str) {
        self.out.push_str(lp);
        self.out.push('\n');
    }

    /// Writes one block. `lp` prefixes every line, `flp` the block's first
    /// line (a list item's marker line); `after_para` reports that a
    /// paragraph immediately precedes with no blank line between, which
    /// makes a `---` rule read as a setext underline; `adjacency` carries
    /// the previous sibling list's marker so this list can pick a different
    /// one.
    fn block(
        &mut self,
        id: NodeId,
        lp: &str,
        flp: &str,
        after_para: bool,
        adjacency: Option<(bool, char)>,
    ) {
        if self.claimed_by_other(id) {
            // An extension claimed this core node and renders it its own
            // way: the node's source is the only faithful form.
            let lines = self.verbatim_lines(id);
            self.emit_lines(&lines, lp, flp);
            return;
        }
        match self.arena.kind(id).clone() {
            Node::Document => {}
            Node::BlockQuote => {
                let kids: Vec<NodeId> = self.arena.children(id).to_vec();
                if kids.is_empty() {
                    // An empty quote still has to exist after re-parsing.
                    self.out.push_str(flp);
                    self.out.push('>');
                    self.out.push('\n');
                } else {
                    let inner_lp = format!("{lp}> ");
                    let inner_flp = format!("{flp}> ");
                    self.blocks(&kids, &inner_lp, &inner_flp, Sep::Blank);
                }
            }
            Node::List(data) => self.list(id, &data, lp, flp, adjacency),
            Node::Heading(data) => {
                if self.heading_has_hard_break(id) {
                    // A hard break renders as <br />, which cannot be
                    // encoded inside a single ATX line; a setext underline
                    // can cover several paragraph lines, so keep that
                    // shape.
                    let body = self.inline_body(id, false);
                    self.emit_multiline(&body, lp, flp);
                    self.out.push_str(lp);
                    self.out
                        .push_str(if data.level <= 1 { "===" } else { "---" });
                    self.out.push('\n');
                } else {
                    let body = self.inline_body(id, true);
                    let body = guard_heading_hashes(body);
                    let hashes = "#".repeat(usize::from(data.level));
                    self.out.push_str(flp);
                    self.out.push_str(&hashes);
                    self.out.push(' ');
                    self.out.push_str(&body);
                    self.out.push('\n');
                }
            }
            Node::ThematicBreak => {
                self.out.push_str(flp);
                // With front matter registered, a `---` that starts the
                // document would open a prologue.
                let at_document_start = self.out.is_empty() && self.syntax.has("front_matter");
                self.out
                    .push_str(thematic_rule(flp, after_para || at_document_start));
                self.out.push('\n');
            }
            Node::Paragraph => {
                let body = self.inline_body(id, false);
                self.emit_multiline(&body, lp, flp);
            }
            Node::CodeBlock(data) => self.code_block(&data, lp, flp),
            Node::HtmlBlock(data) => {
                let lines: Vec<&str> = data.literal.split('\n').collect();
                let body = if lines.last().is_some_and(|last| last.is_empty()) {
                    &lines[..lines.len() - 1]
                } else {
                    &lines[..]
                };
                for (index, line) in body.iter().enumerate() {
                    if index == 0 {
                        self.out.push_str(flp);
                    } else {
                        self.out.push_str(lp);
                    }
                    self.out.push_str(line);
                    self.out.push('\n');
                }
            }
            Node::Extension(ext) => match self.syntax.builtin(&ext.kind) {
                Some(Builtin::FrontMatter) => self.front_matter(&ext),
                Some(Builtin::Table) => self.table(id, &ext, lp, flp),
                Some(Builtin::FootnoteDefinition) => self.footnote_definition(id, &ext, lp, flp),
                Some(Builtin::DescriptionList) => self.description_list(id, lp, flp),
                _ if self.verbatim_ok(id, &ext) => {
                    let lines = self.verbatim_lines(id);
                    self.emit_lines(&lines, lp, flp);
                }
                _ => {
                    let kids: Vec<NodeId> = self.arena.children(id).to_vec();
                    if !kids.is_empty() {
                        self.blocks(&kids, lp, flp, Sep::Blank);
                    }
                }
            },
            // Leaf inline kinds never appear at block level; render them as
            // a one-line paragraph so nothing is silently dropped.
            _ => {
                let holder = [id];
                let mut body = String::new();
                self.inlines(
                    &holder,
                    Class::Edge,
                    false,
                    None,
                    None,
                    None,
                    true,
                    false,
                    &mut body,
                );
                self.emit_multiline(&body, lp, flp);
            }
        }
    }

    /// Writes one fenced code block (indented code blocks are normalized to
    /// fenced form, which renders identically).
    fn code_block(&mut self, data: &CodeBlockData<'_>, lp: &str, flp: &str) {
        let info = data.info.as_deref().unwrap_or("");
        let ch: char = if info.contains('`') { '~' } else { '`' };
        let longest = longest_run(&data.literal, ch);
        let fence_len = 3.max(longest + 1);
        let fence: String = ch.to_string().repeat(fence_len);
        self.out.push_str(flp);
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
            self.out.push_str(lp);
            self.out.push_str(line);
            self.out.push('\n');
        }
        self.out.push_str(lp);
        self.out.push_str(&fence);
        self.out.push('\n');
    }

    /// Writes one list with its items, preserving tightness and `start`.
    /// When the previous sibling is a list, the marker rotates so the two
    /// do not re-parse as one list.
    fn list(
        &mut self,
        id: NodeId,
        data: &ListData,
        lp: &str,
        flp: &str,
        adjacency: Option<(bool, char)>,
    ) {
        let marker_char = if data.ordered {
            match adjacency {
                Some((true, '.')) => ')',
                Some((true, ')')) | Some((true, _)) | Some((false, _)) | None => '.',
            }
        } else {
            match adjacency {
                Some((false, '-')) => '+',
                Some((false, '+')) => '*',
                Some((false, '*')) | Some((false, _)) | Some((true, _)) | None => '-',
            }
        };
        self.last_list_marker = Some((data.ordered, marker_char));
        let items: Vec<NodeId> = self.arena.children(id).to_vec();
        for (index, &item) in items.iter().enumerate() {
            if index > 0 && !data.tight {
                self.separator(lp);
            }
            let marker = if data.ordered {
                format!("{}{marker_char} ", data.start + index as u64)
            } else {
                format!("{marker_char} ")
            };
            let pad = " ".repeat(marker.len());
            let item_lp = format!("{lp}{pad}");
            let mut item_flp = format!("{flp}{marker}");
            if let Some(checked) = self.task_box(item) {
                // The task list claims the item and its `[ ]` or `[x]`:
                // the box follows the marker on the item's first line.
                item_flp.push_str(if checked { "[x] " } else { "[ ] " });
            } else if self.claimed_by_other(item) {
                let lines = self.verbatim_item_lines(item);
                self.emit_lines(&lines, &item_lp, &item_flp);
                continue;
            }
            let kids: Vec<NodeId> = self.arena.children(item).to_vec();
            if kids.is_empty() {
                // An empty item is still an item: emit the bare marker.
                self.out.push_str(&item_flp);
                self.out.push('\n');
            } else {
                self.item_blocks(&kids, &item_lp, &item_flp, data.tight);
            }
        }
    }

    /// Writes the blocks of one list item; `tight` suppresses the blank
    /// lines that would loosen the list.
    fn item_blocks(&mut self, ids: &[NodeId], lp: &str, flp: &str, tight: bool) {
        let mut prev_para = false;
        let mut prev_kind_list = false;
        let mut prev_list_marker: Option<(bool, char)> = None;
        for (index, &id) in ids.iter().enumerate() {
            if index > 0 && !tight {
                self.separator(lp);
            }
            let first = if index == 0 { flp } else { lp };
            let adjacency = if index > 0 && prev_kind_list {
                prev_list_marker
            } else {
                None
            };
            if index > 0 {
                self.floor = self.arena.span(ids[index - 1]).end;
            }
            self.block(id, lp, first, prev_para && tight, adjacency);
            prev_kind_list = matches!(self.arena.kind(id), Node::List(_));
            prev_list_marker = if prev_kind_list {
                self.last_list_marker
            } else {
                None
            };
            prev_para = matches!(self.arena.kind(id), Node::Paragraph);
        }
    }

    /// Writes one link reference definition at the end of the document.
    fn write_def(&mut self, def: &SpannedDef<'_>, prefix: &str) {
        self.out.push_str(prefix);
        let mut line = String::new();
        push_def(&mut line, def, self.syntax.has("footnotes"));
        self.out.push_str(&line);
    }

    /// Renders a leaf block's inline content into a prefix-free string.
    /// `single_line` forces breaks into numeric references so the content
    /// stays on one line (ATX headings).
    fn inline_body(&mut self, id: NodeId, single_line: bool) -> String {
        let kids: Vec<NodeId> = self.arena.children(id).to_vec();
        let mut out = String::new();
        self.inlines(
            &kids,
            Class::Edge,
            false,
            None,
            None,
            None,
            true,
            single_line,
            &mut out,
        );
        out
    }

    /// Emits a rendered inline body line by line under the container's
    /// prefixes.
    fn emit_multiline(&mut self, body: &str, lp: &str, flp: &str) {
        let mut lines = body.split('\n');
        if let Some(first) = lines.next() {
            self.out.push_str(flp);
            self.out.push_str(first);
            self.out.push('\n');
        }
        for line in lines {
            self.out.push_str(lp);
            self.out.push_str(line);
            self.out.push('\n');
        }
    }

    /// Whether a hard break node sits anywhere inside a heading's content.
    fn heading_has_hard_break(&self, id: NodeId) -> bool {
        for &kid in self.arena.children(id) {
            match self.arena.kind(kid) {
                Node::HardBreak => return true,
                Node::Emphasis | Node::Strong | Node::Link(_) | Node::Extension(_)
                    if self.heading_has_hard_break(kid) =>
                {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// Whether any emphasis node nested inside `id` opens right after a
    /// non-whitespace character. Such an opener could close an enclosing
    /// emphasis of the same character early, so the enclosure must not
    /// share that character.
    fn descendant_opener_after_content(&self, id: NodeId) -> bool {
        for &kid in self.arena.children(id) {
            if !matches!(
                self.arena.kind(kid),
                Node::Emphasis | Node::Strong | Node::Link(_) | Node::Extension(_)
            ) {
                continue;
            }
            if self.descendant_opener_after_content(kid) {
                return true;
            }
            if !matches!(self.arena.kind(kid), Node::Emphasis | Node::Strong) {
                continue;
            }
            // Only an opener that follows content inside `kid` can close
            // `kid`'s opener early. An opener that touches `kid`'s own
            // opener is handled by the canonical run logic instead.
            let grandkids = self.arena.children(kid);
            for position in 1..grandkids.len() {
                let &d = &grandkids[position];
                if matches!(self.arena.kind(d), Node::Emphasis | Node::Strong) {
                    // The character right before the opener: the last one
                    // of the nearest earlier sibling that renders any.
                    let last = grandkids[..position]
                        .iter()
                        .rev()
                        .find_map(|&before| self.boundary(before).1);
                    if let Some(last) = last {
                        if class_of(last) != Class::Ws && class_of(last) != Class::Edge {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Whether everything rendered from sibling `from` onwards, up to the
    /// next line break or the end of the inline content, is whitespace:
    /// a space there would be swallowed with it.
    fn trailing_eats_space(&self, ids: &[NodeId], from: usize, close: Option<char>) -> bool {
        let mut index = from;
        loop {
            if index >= ids.len() {
                return matches!(close, None | Some('*' | '_' | '~' | '=' | '$'));
            }
            match self.arena.kind(ids[index]) {
                Node::Text(value) if value.chars().all(|c| c == ' ' || c == '\t') => index += 1,
                Node::SoftBreak | Node::HardBreak => return true,
                _ => return false,
            }
        }
    }

    /// Whether a node's rendered form ends with a line break.
    fn ends_line(&self, id: NodeId) -> bool {
        match self.arena.kind(id) {
            Node::SoftBreak | Node::HardBreak => true,
            Node::Emphasis | Node::Strong | Node::Link(_) | Node::Extension(_) => self
                .arena
                .children(id)
                .last()
                .is_some_and(|&last| self.ends_line(last)),
            _ => false,
        }
    }

    /// The `(first, last)` characters a node renders with, computed
    /// structurally. Escaping preserves character classes at boundaries, so
    /// these logical characters stand in for the rendered ones everywhere
    /// the flanking and entity rules look at a neighbor.
    fn boundary(&self, id: NodeId) -> (Option<char>, Option<char>) {
        match self.arena.kind(id) {
            Node::Text(value) => (value.chars().next(), value.chars().last()),
            Node::CodeSpan(_) => (Some('`'), Some('`')),
            Node::InlineHtml(value) => (value.chars().next(), value.chars().last()),
            Node::SoftBreak => (Some('\n'), Some('\n')),
            Node::HardBreak => (Some(' '), Some('\n')),
            Node::Emphasis | Node::Strong => (Some('*'), Some('*')),
            Node::Link(_) if self.source_angle(id).is_some() => (Some('<'), Some('>')),
            Node::Link(_) => (Some('['), Some(']')),
            Node::Extension(ext) if self.syntax.builtin(&ext.kind).is_some() => {
                match self.syntax.builtin(&ext.kind) {
                    Some(Builtin::Strikethrough) => (Some('~'), Some('~')),
                    Some(Builtin::Mark) => (Some('='), Some('=')),
                    Some(Builtin::MathInline | Builtin::MathDisplay) => (Some('$'), Some('$')),
                    Some(Builtin::WikiLink) => (Some('['), Some(']')),
                    Some(Builtin::FootnoteReference) if self.inline_syntax(ext).is_some() => {
                        (Some('['), Some(']'))
                    }
                    _ => {
                        let kids = self.arena.children(id);
                        match (kids.first(), kids.last()) {
                            (Some(&first), Some(&last)) => {
                                (self.boundary(first).0, self.boundary(last).1)
                            }
                            _ => (None, None),
                        }
                    }
                }
            }
            Node::Extension(ext) if self.verbatim_ok(id, ext) => {
                let text = self.verbatim_lines(id).join("\n");
                (text.chars().next(), text.chars().last())
            }
            Node::Extension(_) => {
                let kids = self.arena.children(id);
                if kids.is_empty() {
                    (None, None)
                } else {
                    let first = self.boundary(kids[0]).0;
                    let last = self.boundary(kids[kids.len() - 1]).1;
                    (first, last)
                }
            }
            _ => (None, None),
        }
    }

    /// Walks back from `index` to the previous rendered boundary class.
    fn prev_class(bounds: &[(Option<char>, Option<char>)], index: usize, start: Class) -> Class {
        for prior in bounds[..index].iter().rev() {
            if let Some(c) = prior.1 {
                return class_of(c);
            }
        }
        start
    }

    /// Walks forward from `index` to the next rendered boundary character.
    fn next_char(
        bounds: &[(Option<char>, Option<char>)],
        index: usize,
        close: Option<char>,
    ) -> Option<char> {
        for later in &bounds[index + 1..] {
            if let Some(c) = later.0 {
                return Some(c);
            }
        }
        close
    }

    /// Renders inline nodes into `out`.
    ///
    /// `prev0` classifies the character before the first node and
    /// `prev_delim` reports that it is an emphasis delimiter character;
    /// `touch` carries the same-character delimiter run opening at the
    /// first node's position, `close_touch` the run closing at the last
    /// node's position; `close` is the enclosing delimiter that follows
    /// the last node; `at_start` reports that the position opens a line;
    /// and `single_line` forbids real line breaks (ATX heading content).
    #[allow(clippy::too_many_arguments)]
    fn inlines(
        &mut self,
        ids: &[NodeId],
        prev0: Class,
        prev_delim: bool,
        touch: Option<&Touch>,
        close_touch: Option<&Touch>,
        close: Option<char>,
        at_start: bool,
        single_line: bool,
        out: &mut String,
    ) {
        let forms: Vec<Option<(String, bool)>> = (0..ids.len())
            .map(|index| self.autolink_form(ids, index, single_line, close))
            .collect();
        let bounds: Vec<(Option<char>, Option<char>)> = ids
            .iter()
            .zip(&forms)
            .map(|(&id, form)| match form {
                Some((text, _)) => (text.chars().next(), text.chars().last()),
                None => self.boundary(id),
            })
            .collect();
        let mut line_start = at_start;
        let mut line_empty = at_start;
        let mut pending = false;
        let mut prev_close: Option<char> = None;
        let mut prev_was_delim = prev_delim;
        let is_text = |id: NodeId| matches!(self.arena.kind(id), Node::Text(_));
        for (index, &id) in ids.iter().enumerate() {
            if index > 0 && is_text(id) && is_text(ids[index - 1]) {
                // Written with the run of text it belongs to.
                continue;
            }
            let prev = Self::prev_class(&bounds, index, prev0);
            let next = Self::next_char(&bounds, index, close);
            let node_touch = if index == 0 { touch } else { None };
            let node_close_touch = if index + 1 == ids.len() {
                close_touch
            } else {
                None
            };
            match self.arena.kind(id).clone() {
                Node::Text(value) => {
                    // Adjacent text nodes are written as one, so how the
                    // source split its text (at escapes, at entities)
                    // does not change the output.
                    let mut value = value.into_owned();
                    let mut end = index;
                    while let Some(Node::Text(more)) = ids.get(end + 1).map(|&n| self.arena.kind(n))
                    {
                        value.push_str(more);
                        end += 1;
                    }
                    let next = Self::next_char(&bounds, end, close);
                    // A space directly before the next node would merge
                    // into a line break; a space directly before the
                    // enclosing emphasis closer would break its
                    // right-flanking rule. Both must be written as a
                    // numeric reference. A space before a sibling
                    // emphasis opener is fine: the opener only needs a
                    // non-whitespace character after it.
                    let next_eats_space = if end + 1 < ids.len() {
                        self.trailing_eats_space(ids, end + 1, close)
                    } else {
                        matches!(close, None | Some('*' | '_' | '~' | '=' | '$'))
                    };
                    let prev_char = index.checked_sub(1).and_then(|at| bounds[at].1);
                    let mut escapes = self.escapes.clone();
                    // Inside emphasis, a trigger character right after
                    // the opener or right before the closer is written
                    // raw: the reference reads a raw one there as a
                    // letter, an escaped one as punctuation, and the
                    // letter reading is the one every delimiter run
                    // accepts on its inner side.
                    let in_emphasis = matches!(close, Some('*' | '_'));
                    escapes.inner_start = in_emphasis && index == 0;
                    escapes.inner_end = in_emphasis && end + 1 == ids.len();
                    escapes.enclosing = self.enclosing.clone();
                    escape_text(
                        &value,
                        escapes,
                        prev_char,
                        prev,
                        next,
                        next_eats_space,
                        prev_was_delim,
                        &mut line_start,
                        &mut line_empty,
                        &mut pending,
                        out,
                    );
                }
                Node::CodeSpan(content) => out.push_str(&encode_code_span(&content)),
                Node::InlineHtml(value) => out.push_str(&value),
                Node::SoftBreak => {
                    let next_is_html = index + 1 < ids.len()
                        && matches!(self.arena.kind(ids[index + 1]), Node::InlineHtml(_));
                    if single_line || line_empty || next_is_html {
                        // A leading break would leave an empty first line
                        // that the parser drops, and a break before inline
                        // HTML would let the tag start an HTML block; an
                        // encoded newline keeps the rendered character.
                        out.push_str("&#10;");
                        line_start = false;
                        line_empty = false;
                    } else {
                        out.push('\n');
                        line_start = true;
                        line_empty = true;
                    }
                }
                Node::HardBreak => {
                    if single_line {
                        // Unreachable for well-formed headings; keep the
                        // content on one line regardless.
                        out.push_str("&#10;");
                        line_start = false;
                        line_empty = false;
                    } else if line_empty {
                        // `  ` alone would be a blank line; the backslash
                        // form still makes a hard break there.
                        out.push_str("\\\n");
                        line_start = true;
                        line_empty = true;
                    } else {
                        out.push_str("  \n");
                        line_start = true;
                        line_empty = true;
                    }
                }
                Node::Emphasis | Node::Strong => {
                    let width: u8 = if matches!(self.arena.kind(id), Node::Strong) {
                        2
                    } else {
                        1
                    };
                    let kids: Vec<NodeId> = self.arena.children(id).to_vec();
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
                            let mut widths = t.widths.clone();
                            widths.push(width);
                            if canonical_run(widths.iter().copied().sum()) == widths {
                                ('*', widths)
                            } else if opener_ok && closer_ok {
                                ('_', vec![width])
                            } else {
                                ('*', widths)
                            }
                        }
                        _ => ('*', vec![width]),
                    };
                    // If this node merged with its parent's opener run, its
                    // first emphasis child extends the run further. When
                    // that child could not switch markers itself (its
                    // closer would sit before a letter), switch this node
                    // instead so the runs separate here.
                    if ch == '*' && !chain.is_empty() {
                        if let Some(&first) = kids.first() {
                            let child_width = match self.arena.kind(first) {
                                Node::Emphasis => Some(1u8),
                                Node::Strong => Some(2u8),
                                _ => None,
                            };
                            if let Some(child_width) = child_width {
                                let mut extended = chain.clone();
                                extended.push(child_width);
                                if canonical_run(extended.iter().copied().sum()) != extended {
                                    // The child's closer is followed by the
                                    // next sibling's first character, or by
                                    // this node's own closer when it is the
                                    // last child.
                                    let child_next =
                                        kids.get(1).and_then(|&sibling| self.boundary(sibling).0);
                                    let child_viable = match child_next {
                                        Some(c) => class_of(c) != Class::Other,
                                        None => closer_ok,
                                    };
                                    let self_viable =
                                        opener_ok && closer_ok && prev != Class::Other;
                                    if !child_viable && self_viable {
                                        ch = '_';
                                        chain = vec![width];
                                    }
                                }
                            }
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
                            let mut widths = t.widths.clone();
                            widths.push(width);
                            if canonical_run(widths.iter().copied().sum()) == widths {
                                chain = widths;
                            } else if t.after.is_none_or(|c| class_of(c) != Class::Other)
                                && opener_ok
                            {
                                ch = if ch == '*' { '_' } else { '*' };
                                chain = vec![width];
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
                        && self.descendant_opener_after_content(id)
                        && opener_ok
                        && closer_ok
                    {
                        ch = '_';
                        chain = vec![width];
                    }
                    // Adjacent siblings must not run their delimiters
                    // together: `*a**b*` re-parses as one mangled
                    // emphasis, so one of the pair must switch. Prefer
                    // switching here when the next node's own switch would
                    // not survive (its closer would sit right before a
                    // letter).
                    if ch == '*' && opener_ok {
                        if let Some(&next_sibling) = ids.get(index + 1) {
                            if matches!(
                                self.arena.kind(next_sibling),
                                Node::Emphasis | Node::Strong
                            ) {
                                let after_next = ids
                                    .get(index + 2)
                                    .and_then(|&far| self.boundary(far).0)
                                    .or(close);
                                let next_viable =
                                    after_next.is_none_or(|c| class_of(c) != Class::Other);
                                if !next_viable {
                                    ch = '_';
                                    chain = vec![width];
                                }
                            }
                        }
                    }
                    if prev_close == Some(ch) && closer_ok {
                        ch = if ch == '*' { '_' } else { '*' };
                        chain = vec![width];
                    }
                    let markers = ch.to_string().repeat(usize::from(width));
                    out.push_str(&markers);
                    let after = next;
                    let child_touch = Touch {
                        ch,
                        widths: chain.clone(),
                        after: None,
                    };
                    let child_close = Touch {
                        ch,
                        widths: chain,
                        after,
                    };
                    self.inlines(
                        &kids,
                        Class::Punct,
                        true,
                        Some(&child_touch),
                        Some(&child_close),
                        Some(ch),
                        false,
                        single_line,
                        out,
                    );
                    out.push_str(&markers);
                    // A space after this node's closer is fine as-is; only
                    // the position right after an opener (passed to the
                    // children above) needs the encoded form.
                    prev_close = Some(ch);
                    prev_was_delim = false;
                }
                Node::Link(_)
                    if forms[index].as_ref().is_some_and(|(_, needs_space)| {
                        // A bare URL needs real whitespace (or an edge)
                        // before it, since an escaped space would hide
                        // it; the `<…>` form, when the link has one, is
                        // the fallback.
                        !needs_space
                            || bare_fits(self.at_edge(ids, index), out)
                            || self.angle_form(id).is_some()
                    }) =>
                {
                    let (form, needs_space) = forms[index].clone().unwrap_or_default();
                    if !needs_space || bare_fits(self.at_edge(ids, index), out) {
                        out.push_str(&form);
                    } else {
                        out.push_str(&self.angle_form(id).unwrap_or_default());
                    }
                    prev_close = None;
                    prev_was_delim = false;
                }
                Node::Link(data) => {
                    if data.image {
                        out.push('!');
                    }
                    out.push('[');
                    let kids: Vec<NodeId> = self.arena.children(id).to_vec();
                    self.inlines(
                        &kids,
                        Class::Punct,
                        false,
                        None,
                        None,
                        Some(']'),
                        false,
                        single_line,
                        out,
                    );
                    out.push_str("](");
                    out.push_str(&encode_destination(&data.url));
                    if let Some(title) = &data.title {
                        out.push_str(" \"");
                        out.push_str(&encode_title(title));
                        out.push('"');
                    }
                    out.push(')');
                    prev_close = None;
                    prev_was_delim = false;
                }
                Node::Extension(ext) => {
                    let delimiter = match self.syntax.builtin(&ext.kind) {
                        Some(Builtin::Strikethrough) => Some("~~"),
                        Some(Builtin::Mark) => Some("=="),
                        Some(Builtin::MathInline) => Some("$"),
                        Some(Builtin::MathDisplay) => Some("$$"),
                        _ => None,
                    };
                    let kids: Vec<NodeId> = self.arena.children(id).to_vec();
                    if let Some(delimiter) = delimiter {
                        out.push_str(delimiter);
                        self.enclosing.extend(delimiter.chars().next());
                        self.inlines(
                            &kids,
                            Class::Punct,
                            true,
                            None,
                            None,
                            delimiter.chars().next(),
                            false,
                            single_line,
                            out,
                        );
                        self.enclosing.pop();
                        out.push_str(delimiter);
                    } else if let Some(text) = self.inline_syntax(&ext) {
                        out.push_str(&text);
                    } else if self.verbatim_ok(id, &ext) {
                        out.push_str(&self.verbatim_lines(id).join("\n"));
                    } else if !kids.is_empty() {
                        self.inlines(
                            &kids,
                            prev,
                            prev_was_delim,
                            None,
                            None,
                            next,
                            line_start,
                            single_line,
                            out,
                        );
                    }
                    prev_close = None;
                    prev_was_delim = false;
                }
                // Block kinds never appear among inlines; skip them rather
                // than emit broken lines.
                _ => {
                    prev_close = None;
                    prev_was_delim = false;
                }
            }
            let was_emphasis = matches!(self.arena.kind(id), Node::Emphasis | Node::Strong);
            if !was_emphasis {
                prev_close = None;
                prev_was_delim = false;
            }
            if !matches!(
                self.arena.kind(id),
                Node::Text(_) | Node::SoftBreak | Node::HardBreak
            ) {
                line_empty = false;
            }
            line_start = if matches!(
                self.arena.kind(id),
                Node::Text(_) | Node::SoftBreak | Node::HardBreak
            ) {
                // A break set the flag itself: an encoded one does not
                // start a line.
                line_start
            } else {
                self.ends_line(id)
            };
        }
    }
}

/// The built-ins that claim core nodes the writer writes as usual: the
/// heading identifier only adds an attribute, and the task list's box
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

    /// Writes a table: the header row, the delimiter row from the
    /// columns' alignments, then the body rows, one line each.
    fn table(&mut self, id: NodeId, ext: &ExtNode, lp: &str, flp: &str) {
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
            self.out.push_str(if index == 0 { flp } else { lp });
            self.out.push_str(&line);
            self.out.push('\n');
            if index == 0 {
                self.out.push_str(lp);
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
    fn footnote_definition(&mut self, id: NodeId, ext: &ExtNode, lp: &str, flp: &str) {
        let label = str_attr(ext, "label").unwrap_or_default();
        let kids: Vec<NodeId> = self.arena.children(id).to_vec();
        if kids.is_empty() {
            self.out.push_str(flp);
            self.out.push_str("[^");
            self.out.push_str(label);
            self.out.push_str("]:\n");
            return;
        }
        let inner_lp = format!("{lp}    ");
        let inner_flp = format!("{flp}[^{label}]: ");
        self.blocks(&kids, &inner_lp, &inner_flp, Sep::Blank);
    }

    /// Writes a description list: each item's term lines, then each of
    /// its details after a `: ` marker, a loose one after a blank line.
    fn description_list(&mut self, id: NodeId, lp: &str, flp: &str) {
        let items: Vec<NodeId> = self.arena.children(id).to_vec();
        for (index, &item) in items.iter().enumerate() {
            let parts: Vec<NodeId> = self.arena.children(item).to_vec();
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
                (0..self.defs.len())
                    .filter(|&at| {
                        !self.def_written[at]
                            && self.defs[at].span.start >= floor
                            && self.defs[at].span.end <= start
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if index > 0 && gap.is_empty() {
                self.separator(lp);
            }
            let mut first = if index == 0 { flp } else { lp }.to_owned();
            for at in gap {
                self.def_written[at] = true;
                let def = &self.defs[at];
                self.write_def(def, &first);
                lp.clone_into(&mut first);
            }
            for part in parts {
                let Node::Extension(ext) = self.arena.kind(part).clone() else {
                    continue;
                };
                match ext.kind.as_str() {
                    "description_term" => {
                        let body = self.inline_body(part, false);
                        self.emit_multiline(&body, lp, &first);
                    }
                    "description_details" | "description_details_loose" => {
                        if ext.kind.ends_with("_loose") {
                            self.separator(lp);
                        }
                        let kids: Vec<NodeId> = self.arena.children(part).to_vec();
                        if kids.is_empty() {
                            // A bare colon is text; the marker needs the
                            // space after it even with nothing following.
                            self.out.push_str(&first);
                            self.out.push_str(": \n");
                        } else {
                            let inner_lp = format!("{lp}  ");
                            let inner_flp = format!("{first}: ");
                            self.blocks(&kids, &inner_lp, &inner_flp, Sep::Blank);
                        }
                    }
                    _ => {}
                }
                lp.clone_into(&mut first);
            }
        }
    }

    /// The text of a built-in inline node written whole, without
    /// inline children: a wiki link, or a footnote reference that
    /// resolved to a definition.
    fn inline_syntax(&self, ext: &ExtNode) -> Option<String> {
        match self.syntax.builtin(&ext.kind)? {
            Builtin::WikiLink => {
                let target = str_attr(ext, "target").unwrap_or_default();
                match str_attr(ext, "children") {
                    Some(label) if label != target => Some(format!("[[{target}|{label}]]")),
                    _ => Some(format!("[[{target}]]")),
                }
            }
            Builtin::FootnoteReference if str_attr(ext, "name").is_some() => {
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
    fn autolink_form(
        &self,
        ids: &[NodeId],
        index: usize,
        single_line: bool,
        close: Option<char>,
    ) -> Option<(String, bool)> {
        let id = ids[index];
        if let Some(slice) = self.source_angle(id) {
            return Some((slice.to_owned(), false));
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
        let [kid] = self.arena.children(id) else {
            return None;
        };
        let Node::Text(text) = self.arena.kind(*kid) else {
            return None;
        };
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
                return before || close.is_none();
            };
            match self.arena.kind(ids[at]) {
                Node::HardBreak => true,
                // A soft break is written as a line ending unless the
                // content must stay on one line or inline HTML follows.
                Node::SoftBreak => {
                    !single_line
                        && (before
                            || !ids.get(at + 1).is_some_and(|&n| {
                                matches!(self.arena.kind(n), Node::InlineHtml(_))
                            }))
                }
                Node::Text(near) => {
                    let edge = if before {
                        near.chars().last()
                    } else {
                        near.chars().next()
                    };
                    // Whitespace that ends its line is written as a
                    // character reference, which is not whitespace to
                    // the extension.
                    let kept = before
                        || near.chars().any(|c| c != ' ' && c != '\t')
                        || ids.get(at + 1).is_some_and(|&n| {
                            !matches!(self.arena.kind(n), Node::SoftBreak | Node::HardBreak)
                        });
                    kept && edge.is_some_and(|c| c == ' ' || c == '\t')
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
        let [kid] = self.arena.children(id) else {
            return None;
        };
        let Node::Text(text) = self.arena.kind(*kid) else {
            return None;
        };
        let (text, url): (&str, &str) = (text.as_ref(), data.url.as_ref());
        if url == text || url.strip_prefix("mailto:") == Some(text) {
            let written = format!("<{text}>");
            return core_autolink(&written, url, text).then_some(written);
        }
        None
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
        let Node::Link(data) = self.arena.kind(id) else {
            return None;
        };
        if data.image || data.title.is_some() {
            return None;
        }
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
        if self.source.is_none() || matches!(self.arena.kind(id), Node::Extension(_)) {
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
        let span = self.arena.span(id);
        // A span from an extension is not trusted to lie inside the
        // source or on character boundaries.
        let clamp = |at: usize| {
            let mut at = at.min(source.len());
            while !source.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let (from, to) = (clamp(span.start), clamp(span.end));
        let start = source[..from].rfind('\n').map_or(0, |at| at + 1);
        let end = source[to..].find('\n').map_or(source.len(), |at| to + at);
        let end = end.max(start);
        for (index, def) in self.defs.iter().enumerate() {
            if def.span.start >= start && def.span.end <= end {
                self.def_written[index] = true;
            }
        }
        let text = source[start..end].trim_end_matches(['\n', '\r']);
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// Whether an extension node is copied from the source: it belongs to
    /// no extension the writer has a rule for, and its span can be read.
    fn verbatim_ok(&self, id: NodeId, ext: &ExtNode) -> bool {
        !self.syntax.known_kind(&ext.kind) && self.source_slice(id).is_some()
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
    fn verbatim_lines(&self, id: NodeId) -> Vec<String> {
        let span = self.arena.span(id);
        self.source_lines(span.start, span.end)
    }

    /// The source lines of a list item an extension claimed, from just
    /// after its list marker: the writer writes its own marker.
    fn verbatim_item_lines(&self, item: NodeId) -> Vec<String> {
        let span = self.arena.span(item);
        let Some(source) = self.source else {
            return Vec::new();
        };
        let bytes = source.as_bytes();
        let mut at = span.start;
        while at < span.end && bytes[at].is_ascii_digit() {
            at += 1;
        }
        if at < span.end && matches!(bytes[at], b'-' | b'+' | b'*' | b'.' | b')') {
            at += 1;
        }
        let mut spaces = 0;
        while at < span.end && bytes[at] == b' ' && spaces < 4 {
            at += 1;
            spaces += 1;
        }
        self.source_lines(at, span.end)
    }

    /// The lines of `source[start..end]`, prefixes stripped as
    /// [`Writer::verbatim_lines`] describes.
    fn source_lines(&self, start: usize, end: usize) -> Vec<String> {
        let Some(source) = self.source else {
            return Vec::new();
        };
        let Some(text) = source.get(start..end) else {
            return Vec::new();
        };
        let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
        let column = start - line_start;
        let mut lines: Vec<String> = Vec::new();
        for (index, line) in text.split('\n').enumerate() {
            if index == 0 {
                lines.push(line.to_owned());
                continue;
            }
            let strip = line
                .bytes()
                .take(column)
                .take_while(|b| matches!(b, b' ' | b'\t' | b'>'))
                .count();
            lines.push(line[strip..].to_owned());
        }
        if lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }

    /// Emits lines under the container's prefixes, `flp` on the first.
    fn emit_lines(&mut self, lines: &[String], lp: &str, flp: &str) {
        if lines.is_empty() {
            self.out.push_str(flp);
            self.out.push('\n');
            return;
        }
        for (index, line) in lines.iter().enumerate() {
            self.out.push_str(if index == 0 { flp } else { lp });
            self.out.push_str(line);
            self.out.push('\n');
        }
    }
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
/// one same-character run that re-parses as a document-level rule (a line
/// like `- ---` is itself a thematic break), so the rule character must
/// differ from the marker character that starts the line.
fn thematic_rule(flp: &str, after_para: bool) -> &'static str {
    let marker = flp.chars().find(|c| *c == '-' || *c == '*');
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
/// it parses back to the same value: backslashes double, entity-starting
/// ampersands and edge whitespace become numeric references.
fn encode_info(info: &str) -> String {
    let mut out = String::with_capacity(info.len());
    for (index, c) in info.char_indices() {
        match c {
            '\\' => out.push_str("\\\\"),
            '&' => push_ampersand(info, index, &mut out),
            ' ' | '\t' if index == 0 || index + c.len_utf8() == info.len() => {
                out.push_str(if c == ' ' { "&#32;" } else { "&#9;" });
            }
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
    out
}

/// Re-encodes a cleaned link destination: the pointy `<...>` form when the
/// value holds whitespace, parentheses or angle brackets (with `<`, `>`,
/// `\` escaped and edge whitespace encoded), backslash-escaped parens
/// otherwise.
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
            '<' if needs_pointy => body.push_str("\\<"),
            '>' if needs_pointy => body.push_str("\\>"),
            '(' | ')' if !needs_pointy => {
                body.push('\\');
                body.push(c);
            }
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
    pending: &mut bool,
    out: &mut String,
) {
    let chars: Vec<char> = value.chars().collect();
    let mut prev = prev0;
    let mut prev_is_delim = prev_after_delim;
    let mut index = 0usize;
    while index < chars.len() {
        let c = chars[index];
        // The character just before, inside this text; `None` at the
        // text's start, where the neighbor is another node.
        let prev_char: Option<char> = match index.checked_sub(1) {
            Some(at) => Some(chars[at]),
            None => prev_bound,
        };
        let next: Option<char> = chars.get(index + 1).copied().or(next_bound);
        let next2: Option<char> = chars.get(index + 2).copied();
        let next_class = next.map_or(Class::Edge, class_of);
        let rest_ws = chars[index + 1..].iter().all(|w| *w == ' ' || *w == '\t');
        let mut skip = 1usize;
        if *pending {
            // A previous text node ended with a line-start digit; this
            // node's first character is the marker punctuation that must
            // not complete a list marker.
            *pending = false;
            *at_start = false;
            *line_empty = false;
            out.push('\\');
            out.push(c);
            prev = class_of(c);
            prev_is_delim = c == '*' || c == '_';
            index += skip;
            continue;
        }
        if c == ' ' || c == '\t' {
            // A space the parser would not keep verbatim must travel as a
            // numeric reference: leading whitespace is stripped or
            // re-interpreted, trailing whitespace is stripped at the block
            // edge, a run before a hard break is swallowed by the break,
            // and a space next to an emphasis delimiter changes the
            // delimiter's flanking.
            let eaten = (rest_ws && next_eats_space)
                || *at_start
                || prev_is_delim
                || matches!(next, Some('\n') | Some('\r'));
            if eaten {
                out.push_str(if c == ' ' { "&#32;" } else { "&#9;" });
                prev = Class::Punct;
                prev_is_delim = false;
                // The rendered line now carries content, even though the
                // logical leading-whitespace run continues.
                *line_empty = false;
                index += skip;
                continue;
            }
            out.push(c);
            prev = Class::Ws;
            prev_is_delim = false;
            *at_start = false;
            *line_empty = false;
            index += skip;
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
            index += skip;
            continue;
        }
        if *at_start
            && c.is_ascii_digit()
            && matches!(next, Some('.') | Some(')'))
            && next2.is_none_or(|n| n == ' ' || n == '\t')
        {
            // A leading `1.` style marker would re-open an ordered list;
            // escaping the punctuation breaks the marker match. When the
            // punctuation lives in the next text node, only flag it.
            *at_start = false;
            *line_empty = false;
            if index + 1 < chars.len() {
                let marker = next.unwrap_or_default();
                out.push(c);
                out.push('\\');
                out.push(marker);
                prev = class_of(marker);
                prev_is_delim = false;
                skip = 2usize;
            } else {
                out.push(c);
                *pending = true;
                prev = class_of(c);
                prev_is_delim = false;
            }
            index += skip;
            continue;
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
                index += skip;
                continue;
            }
            '\r' => {
                out.push_str("&#13;");
                prev = Class::Punct;
                prev_is_delim = false;
                index += skip;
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
        index += skip;
    }
}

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
    if !on || escapes.enclosing.contains(&c) {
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
/// line endings in code spans read as spaces.
fn push_tokens(arena: &Arena<'_>, id: NodeId, tokens: &mut Vec<Token>) {
    let open = |tokens: &mut Vec<Token>, payload: String| tokens.push(Token::Open(payload));
    match arena.kind(id) {
        Node::Text(text) => {
            if let Some(Token::Text(last)) = tokens.last_mut() {
                last.push_str(text);
            } else if !text.is_empty() {
                tokens.push(Token::Text(text.to_string()));
            }
            return;
        }
        Node::CodeSpan(content) => {
            let content = content.replace("\r\n", " ").replace(['\r', '\n'], " ");
            open(tokens, format!("code {content}"));
        }
        Node::InlineHtml(value) => open(tokens, format!("html {value}")),
        Node::SoftBreak => open(tokens, "soft".to_owned()),
        Node::HardBreak => open(tokens, "hard".to_owned()),
        Node::Emphasis => open(tokens, "em".to_owned()),
        Node::Strong => open(tokens, "strong".to_owned()),
        Node::Link(data) => open(
            tokens,
            format!("link {} {} {:?}", data.image, data.url, data.title),
        ),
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
            open(tokens, format!("{} {attrs:?}", ext.kind));
        }
        Node::List(data) => open(
            tokens,
            format!(
                "list {} {} {}",
                data.ordered,
                if data.ordered { data.start } else { 0 },
                data.tight
            ),
        ),
        Node::Heading(data) => open(tokens, format!("heading {}", data.level)),
        Node::CodeBlock(data) => {
            let info = data.info.as_deref().filter(|info| !info.is_empty());
            open(tokens, format!("code_block {info:?} {}", data.literal));
        }
        Node::HtmlBlock(data) => open(tokens, format!("html_block {}", data.literal)),
        other => open(tokens, other.kind_name().to_owned()),
    }
    let attrs = arena.attrs(id);
    if !attrs.is_empty() {
        tokens.push(Token::Open(format!("attrs {attrs:?}")));
        tokens.push(Token::Close);
    }
    for &kid in arena.children(id) {
        push_tokens(arena, kid, tokens);
    }
    tokens.push(Token::Close);
}
