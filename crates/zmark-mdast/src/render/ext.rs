//! Extension nodes as mdast.
//!
//! Each built-in extension's nodes map to the node remark's own extension
//! produces for the same construct, where remark has one: GFM tables,
//! strikethrough and footnotes (`mdast-util-gfm`), task list items
//! (`checked` on the list item), YAML front matter
//! (`mdast-util-frontmatter`) and math spans (`mdast-util-math`). The
//! built-ins remark has no extension for become nodes whose `data` names
//! the HTML element zMark renders (`hName`, `hProperties`), the
//! convention remark's own extensions use, so mdast-to-HTML tools render
//! what zMark does. Any other extension's node keeps its kind name as its
//! `type`, with its attributes and children.

use zmark_core::arena::NodeId;
use zmark_core::extension::{AttrValue, ExtNode};
use zmark_core::node::Node;

use super::Cx;
use crate::Json;
use crate::nodes::{
    Delete, Element, FootnoteDefinition, FootnoteReference, InlineMath, Math, MathBlockData,
    MathData, MathElement, MathProperties, MathText, Mdast, Table, TableCell, TableRow, Text,
    Unknown, WikiLink, Yaml,
};

/// The kind names of the built-in extensions' nodes.
pub(super) mod kind {
    pub const TABLE: &str = "table";
    pub const TABLE_ROW: &str = "table_row";
    pub const STRIKETHROUGH: &str = "strikethrough";
    pub const FOOTNOTE_REFERENCE: &str = "footnote_reference";
    pub const FOOTNOTE_DEFINITION: &str = "footnote_definition";
    pub const FRONT_MATTER: &str = "front_matter";
    pub const MATH_INLINE: &str = "math_inline";
    pub const MATH_DISPLAY: &str = "math_display";
    pub const MATH_BLOCK: &str = "math_block";
    pub const MARK: &str = "mark";
    pub const WIKI_LINK: &str = "wiki_link";
    pub const DESCRIPTION_LIST: &str = "description_list";
    pub const DESCRIPTION_ITEM: &str = "description_item";
    pub const DESCRIPTION_TERM: &str = "description_term";
    pub const DESCRIPTION_DETAILS: &str = "description_details";
}

/// A string attribute's value.
fn str_attr<'n>(node: &'n ExtNode, name: &str) -> Option<&'n str> {
    node.attrs.iter().find_map(|(key, value)| match value {
        AttrValue::Str(text) if key == name => Some(text.as_str()),
        _ => None,
    })
}

/// Whether `kind` is a known built-in inline extension kind.
fn is_known_inline_ext(kind: &str) -> bool {
    matches!(
        kind,
        kind::STRIKETHROUGH
            | kind::FOOTNOTE_REFERENCE
            | kind::MATH_INLINE
            | kind::MATH_DISPLAY
            | kind::MARK
            | kind::WIKI_LINK
    )
}

/// Whether `kind` is a known built-in block extension kind.
fn is_known_block_ext(kind: &str) -> bool {
    matches!(
        kind,
        kind::TABLE
            | kind::TABLE_ROW
            | kind::FOOTNOTE_DEFINITION
            | kind::FRONT_MATTER
            | kind::MATH_BLOCK
            | kind::DESCRIPTION_LIST
            | kind::DESCRIPTION_ITEM
            | kind::DESCRIPTION_TERM
            | kind::DESCRIPTION_DETAILS
    )
}

/// Whether `kind` is definitely a block-level node (core block or known
/// built-in block extension).
pub(super) fn is_block_kind(kind: &Node<'_>) -> bool {
    match kind {
        Node::Document
        | Node::BlockQuote
        | Node::List(_)
        | Node::Item(_)
        | Node::Paragraph
        | Node::Heading(_)
        | Node::CodeBlock(_)
        | Node::HtmlBlock(_)
        | Node::ThematicBreak => true,
        Node::Extension(ext) => is_known_block_ext(&ext.kind),
        _ => false,
    }
}

/// Whether `kind` is definitely an inline-level node (core inline or
/// known built-in inline extension).
fn is_definite_inline(kind: &Node<'_>) -> bool {
    match kind {
        Node::Extension(ext) => is_known_inline_ext(&ext.kind),
        other => super::is_inline_kind(other),
    }
}

/// Whether the node is a footnote reference whose label matched no
/// definition: it holds its literal text instead.
pub(super) fn is_unresolved_reference(node: &Node<'_>) -> bool {
    matches!(node, Node::Extension(ext)
        if ext.kind == kind::FOOTNOTE_REFERENCE && str_attr(ext, "name").is_none())
}

/// An attribute value as JSON.
fn attr_json(value: &AttrValue) -> Json {
    match value {
        AttrValue::Str(text) => Json::String(text.clone()),
        AttrValue::Int(number) => Json::from(*number),
        AttrValue::Bool(flag) => Json::Bool(*flag),
    }
}

/// The `data` of a node with no remark counterpart: the HTML element and
/// its attributes.
fn element_data(name: &str, properties: Json) -> Json {
    match properties {
        Json::Object(map) if map.is_empty() => Json::object([("hName", Json::from(name))]),
        properties => Json::object([("hName", Json::from(name)), ("hProperties", properties)]),
    }
}

impl<'a> Cx<'a> {
    /// An extension node at block level as mdast: one node, or the
    /// node's children for a grouping node mdast has no level for.
    pub(super) fn ext_block(&self, id: NodeId, node: &ExtNode) -> Vec<Mdast> {
        let span = self.span(id);
        let position = self.position(span.start, span.end);
        match node.kind.as_str() {
            kind::TABLE => vec![self.table(id, node)],
            kind::TABLE_ROW => vec![self.table_row(id)],
            kind::FOOTNOTE_DEFINITION => vec![self.footnote_definition(id, node)],
            kind::FRONT_MATTER => vec![self.front_matter(id)],
            kind::MATH_BLOCK => {
                let value = str_attr(node, "value").unwrap_or_default().to_string();
                vec![Mdast::Math(Math {
                    type_: "math",
                    meta: None,
                    data: MathBlockData {
                        h_name: "pre",
                        h_children: vec![MathElement {
                            type_: "element",
                            tag_name: "code",
                            properties: MathProperties {
                                class_name: vec!["language-math", "math-display"],
                            },
                            children: vec![MathText {
                                type_: "text",
                                value: value.clone(),
                            }],
                        }],
                    },
                    value,
                    position,
                })]
            }
            kind::DESCRIPTION_LIST => vec![Mdast::Element(Element {
                type_: "descriptionList",
                children: self.ext_block_children(id),
                data: element_data("dl", Json::Object(Default::default())),
                position,
            })],
            kind::DESCRIPTION_ITEM => self.ext_block_children(id),
            kind::DESCRIPTION_TERM => vec![Mdast::Element(Element {
                type_: "descriptionTerm",
                children: self.deferred_inlines(id),
                data: element_data("dt", Json::Object(Default::default())),
                position,
            })],
            kind::DESCRIPTION_DETAILS => vec![Mdast::Element(Element {
                type_: "descriptionDetails",
                children: self.deferred_blocks(id),
                data: element_data("dd", Json::Object(Default::default())),
                position,
            })],
            _ => vec![self.unknown(id, node, false)],
        }
    }

    /// The block children of an extension container whose children are
    /// all extension nodes (a table's rows, a row's cells, a description
    /// list's items).
    fn ext_block_children(&self, id: NodeId) -> Vec<Mdast> {
        let mut out = Vec::new();
        for &kid in self.doc.arena.children(id) {
            match self.kind(kid) {
                Node::Extension(node) => out.extend(self.ext_block(kid, node)),
                _ => out.push(self.block_entry(kid)),
            }
        }
        out
    }

    /// A table: `align` from the delimiter row, one entry per column.
    fn table(&self, id: NodeId, node: &ExtNode) -> Mdast {
        let span = self.span(id);
        let align = str_attr(node, "aligns")
            .map(|aligns| {
                aligns
                    .split(',')
                    .map(|align| match align {
                        "left" => Some("left"),
                        "right" => Some("right"),
                        "center" => Some("center"),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let children = self.ext_block_children(id);
        Mdast::Table(Table {
            type_: "table",
            align,
            children,
            position: self.position(span.start, span.end),
        })
    }

    /// A table row: one cell per cell the source line holds. A cell spans
    /// from its leading pipe (or the row's start) to the next cell's
    /// pipe, and the last cell to the row's end. Cells the parse added to
    /// fill a short row have no source and are left out.
    fn table_row(&self, id: NodeId) -> Mdast {
        let span = self.span(id);
        let bounds = self.cell_bounds(span.start, span.end);
        let mut children = Vec::new();
        for (index, &cell) in self.doc.arena.children(id).iter().enumerate() {
            let Some(&(start, stop)) = bounds.get(index) else {
                break;
            };
            children.push(Mdast::TableCell(TableCell {
                type_: "tableCell",
                children: self.deferred_inlines(cell),
                position: self.position(start, stop),
            }));
        }
        Mdast::TableRow(TableRow {
            type_: "tableRow",
            children,
            position: self.position(span.start, span.end),
        })
    }

    /// The source extent of each cell on a row's line `[start, end)`:
    /// cells split at pipes not escaped with a backslash.
    fn cell_bounds(&self, start: usize, end: usize) -> Vec<(usize, usize)> {
        let bytes = &self.bytes[start..end];
        let mut pipes = Vec::new();
        let mut escaped = false;
        for (at, byte) in bytes.iter().enumerate() {
            if *byte == b'|' && !escaped {
                pipes.push(start + at);
            }
            escaped = *byte == b'\\';
        }
        let content_end = start + bytes.len()
            - bytes
                .iter()
                .rev()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count();
        let mut starts = Vec::new();
        if pipes.first() != Some(&start) {
            starts.push(start);
        }
        for &pipe in &pipes {
            // A trailing pipe closes the last cell; it opens none.
            if pipe + 1 == content_end {
                continue;
            }
            starts.push(pipe);
        }
        let mut bounds = Vec::with_capacity(starts.len());
        for (index, &cell_start) in starts.iter().enumerate() {
            let cell_end = starts.get(index + 1).copied().unwrap_or(end);
            bounds.push((cell_start, cell_end));
        }
        bounds
    }

    /// Where a footnote's `[^` opens at or after `start`: a definition's
    /// span starts at its line, before indentation and container
    /// prefixes, and a reference's can start at a `!` before it.
    fn footnote_open(&self, start: usize, end: usize) -> usize {
        self.src[start..end]
            .find("[^")
            .map_or(start, |at| start + at)
    }

    /// A footnote definition: the label as written, the identifier
    /// normalized, and the definition's blocks.
    fn footnote_definition(&self, id: NodeId, node: &ExtNode) -> Mdast {
        let span = self.span(id);
        let label = str_attr(node, "label").unwrap_or_default();
        Mdast::FootnoteDefinition(FootnoteDefinition {
            type_: "footnoteDefinition",
            identifier: zmark_core::parser::normalize_label(label),
            label: label.to_string(),
            children: self.deferred_blocks(id),
            position: self.position(span.start, span.end),
        })
    }

    /// YAML front matter: the lines between the fences, without the
    /// blank lines after them that the node also covers.
    fn front_matter(&self, id: NodeId) -> Mdast {
        let span = self.span(id);
        let fenced = self.src[span.start..span.end].trim_end_matches(['\n', '\r']);
        // From the opening fence's line ending through the one before the
        // closing fence.
        let from = fenced.find(['\n', '\r']).unwrap_or(fenced.len());
        let to = fenced.rfind(['\n', '\r']).map_or(from, |at| at + 1);
        let between = &fenced[from..to];
        let value = between
            .strip_prefix("\r\n")
            .or_else(|| between.strip_prefix(['\n', '\r']))
            .unwrap_or(between);
        let value = value
            .strip_suffix("\r\n")
            .or_else(|| value.strip_suffix(['\n', '\r']))
            .unwrap_or(value);
        Mdast::Yaml(Yaml {
            type_: "yaml",
            value: value.to_string(),
            position: self.position(span.start, span.start + fenced.len()),
        })
    }

    /// An extension node at inline level as mdast.
    pub(super) fn ext_inline(&self, id: NodeId, node: &ExtNode) -> Mdast {
        let span = self.span(id);
        let position = self.position(span.start, span.end);
        match node.kind.as_str() {
            kind::STRIKETHROUGH => Mdast::Delete(Delete {
                type_: "delete",
                children: self.deferred_inlines(id),
                position,
            }),
            kind::FOOTNOTE_REFERENCE => {
                let label = str_attr(node, "label").unwrap_or_default();
                let start = self.footnote_open(span.start, span.end);
                Mdast::FootnoteReference(FootnoteReference {
                    type_: "footnoteReference",
                    identifier: zmark_core::parser::normalize_label(label),
                    label: label.to_string(),
                    position: self.position(start, span.end),
                })
            }
            kind::MATH_INLINE | kind::MATH_DISPLAY => {
                let style = if node.kind == kind::MATH_INLINE {
                    "math-inline"
                } else {
                    "math-display"
                };
                let value = self.math_value(id);
                Mdast::InlineMath(InlineMath {
                    type_: "inlineMath",
                    data: MathData {
                        h_name: "code",
                        h_properties: MathProperties {
                            class_name: vec!["language-math", style],
                        },
                        h_children: vec![MathText {
                            type_: "text",
                            value: value.clone(),
                        }],
                    },
                    value,
                    position,
                })
            }
            kind::MARK => Mdast::Element(Element {
                type_: "mark",
                children: self.deferred_inlines(id),
                data: element_data("mark", Json::Object(Default::default())),
                position,
            }),
            kind::WIKI_LINK => self.wiki_link(id, node),
            _ => self.unknown(id, node, true),
        }
    }

    /// A math span's value: the source between the dollar runs, with one
    /// space or line ending stripped from each side when both sides have
    /// one and the content is not all of them, as a code span's.
    fn math_value(&self, id: NodeId) -> String {
        let span = self.span(id);
        let raw = &self.bytes[span.start..span.end];
        let open = raw.iter().take_while(|&&byte| byte == b'$').count();
        let close = raw.iter().rev().take_while(|&&byte| byte == b'$').count();
        let start = span.start + open;
        let end = span.end.saturating_sub(close).max(start);
        zmark_core::code_span_value(&self.src[start..end])
    }

    /// A wiki link: its target, its label as a text child, and the link
    /// zMark renders. A dangerous target renders as an empty `href`.
    fn wiki_link(&self, id: NodeId, node: &ExtNode) -> Mdast {
        let span = self.span(id);
        let target = str_attr(node, "target").unwrap_or_default();
        let label = str_attr(node, "children").unwrap_or(target);
        let inner_start = span.start + 2;
        let inner_end = span.end.saturating_sub(2).max(inner_start);
        let inner = &self.src[inner_start..inner_end];
        let label_start = inner
            .find('|')
            .map_or(inner_start, |at| inner_start + at + 1);
        let href = if zmark_core::basic_html::is_dangerous_url(target) {
            String::new()
        } else {
            target.replace('#', "%23").replace('?', "%3F")
        };
        Mdast::WikiLink(WikiLink {
            type_: "wikiLink",
            target: target.to_string(),
            children: vec![Mdast::Text(Text {
                type_: "text",
                value: label.to_string(),
                position: self.position(label_start, inner_end),
            })],
            data: element_data(
                "a",
                Json::object([
                    ("href", Json::from(href)),
                    ("className", Json::Array(vec![Json::from("wikilink")])),
                ]),
            ),
            position: self.position(span.start, span.end),
        })
    }

    /// An extension node the export has no mapping for: its kind as the
    /// `type`, its attributes as an object, and its children as inline or
    /// block content, whichever they are.
    fn unknown(&self, id: NodeId, node: &ExtNode, inline: bool) -> Mdast {
        let span = self.span(id);
        let attributes = Json::object(
            node.attrs
                .iter()
                .map(|(name, value)| (name.as_str(), attr_json(value))),
        );
        let kids = self.doc.arena.children(id);
        let has_inline = kids.iter().any(|&kid| is_definite_inline(self.kind(kid)));
        let has_block = kids.iter().any(|&kid| is_block_kind(self.kind(kid)));
        let children = if has_block && (inline || has_inline) {
            self.deferred_mixed(id)
        } else if inline || has_inline {
            self.deferred_inlines(id)
        } else {
            self.deferred_blocks(id)
        };
        Mdast::Unknown(Unknown {
            type_: node.kind.to_string(),
            attributes,
            children,
            position: self.position(span.start, span.end),
        })
    }
}
