//! The JSON tree format: a zMark document as one JSON object.
//!
//! The format serializes the tree exactly as the parser built it. Every
//! node carries its kind, its position in the source and its own
//! fields; extension nodes appear as the kinds their extensions
//! declared, with their attributes in declaration order; link reference
//! definitions and parse problems ride at the top level beside the
//! root. It exists so hosts that do not speak Rust can inspect the same
//! tree the renderers walk. The mdast export remains the compatibility
//! shape for tools that expect unist.
//!
//! The format is versioned by a `format` tag, `zmark/tree@1`, and
//! described by a JSON Schema published in the repository at
//! `docs/schema/zmark-tree-v1.json`. Tests validate every serialized
//! fixture and every cross-binding case against that schema.
//!
//! Positions use the same convention as the mdast export: 1-based
//! lines, 1-based columns and 0-based offsets, all counted in UTF-16
//! code units, so a JavaScript host can index the source string with
//! them directly.
//!
//! The format's node type names mirror the core tree's node kinds one
//! to one, in snake case: `document`, `block_quote`, `list`, `item`,
//! `heading`, `thematic_break`, `paragraph`, `code_block`, `html_block`,
//! `text`, `code_span`, `inline_html`, `soft_break`, `hard_break`,
//! `emphasis`, `strong`, `link` — plus extension kinds, whose type is
//! the name the extension declared. An extension node's attributes are
//! an array of `{name, value}` pairs rather than an object so that the
//! declaration order survives JSON's unordered objects.

use std::collections::BTreeMap;

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{AttrValue, Name};
use zmark_core::node::{LinkRef, LinkRefKind, Node};
use zmark_core::parser::Document;
use zmark_core::span::Span;
use zmark_mdast::{Json, LineIndex, Point};

/// The format tag every serialization carries.
pub const FORMAT: &str = "zmark/tree@1";

/// Serializes a parsed document to the JSON tree format.
///
/// `source` is the exact string the document was parsed from: positions
/// are mapped through it. The result is one JSON object with the format
/// tag, the root node, every link reference definition in document
/// order, and the problems the parse recorded.
///
/// Building and dropping a `serde_json::Value` recurses once per level
/// of nesting, so a document nested many thousands deep can exhaust the
/// stack here. [`to_json`] writes the same JSON without recursing; use
/// it for untrusted input. Needs the `serde` feature (on by default).
#[cfg(feature = "serde")]
#[must_use]
pub fn to_value(document: &Document<'_>, source: &str) -> serde_json::Value {
    let lines = LineIndex::new(source);
    let arena = &document.arena;
    let root = node_value(arena, document.root, source, &lines);
    let link_defs = link_defs_value(document, source, &lines);
    let problems = problems_value(document, source, &lines);
    serde_value(Json::object([
        ("format", Json::from(FORMAT)),
        ("root", root),
        ("linkDefs", link_defs),
        ("problems", problems),
    ]))
}

/// A [`Json`] as a `serde_json::Value`, recursing over it.
#[cfg(feature = "serde")]
fn serde_value(value: Json) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Json::Null => Value::Null,
        Json::Bool(flag) => Value::Bool(flag),
        Json::Number(number) => match number.as_i64() {
            Some(signed) => Value::from(signed),
            None => Value::from(number.as_u64().expect("a number above i64::MAX is a u64")),
        },
        Json::String(text) => Value::String(text),
        Json::Array(items) => Value::Array(items.into_iter().map(serde_value).collect()),
        Json::Object(members) => Value::Object(
            members
                .into_iter()
                .map(|(key, item)| (key, serde_value(item)))
                .collect(),
        ),
    }
}

/// The `linkDefs` array.
fn link_defs_value(document: &Document<'_>, source: &str, lines: &LineIndex) -> Json {
    let link_defs: Vec<Json> = document
        .defs
        .iter()
        .map(|def| {
            Json::object([
                ("label", Json::from(&*def.def.label)),
                ("url", Json::from(&*def.def.destination)),
                ("title", Json::from(def.def.title.as_deref())),
                ("titled", Json::from(def.titled)),
                ("position", position_value(source, lines, def.span)),
            ])
        })
        .collect();
    Json::Array(link_defs)
}

/// The `problems` array.
fn problems_value(document: &Document<'_>, source: &str, lines: &LineIndex) -> Json {
    let problems: Vec<Json> = document
        .problems
        .iter()
        .map(|problem| {
            Json::object([
                ("message", Json::from(&*problem.message)),
                ("position", position_value(source, lines, problem.span)),
            ])
        })
        .collect();
    Json::Array(problems)
}

/// Serializes a parsed document to the JSON tree format as JSON text.
///
/// The same JSON [`to_value`] builds, byte for byte, compact or pretty,
/// with object keys in sorted order. This is what `zmark render
/// --format json` prints. The tree is written from a work stack rather
/// than through a whole-tree value, so nesting of any depth
/// serializes without growing the call stack.
#[must_use]
pub fn to_json(document: &Document<'_>, source: &str, pretty: bool) -> String {
    let lines = LineIndex::new(source);
    let mut out = zmark_mdast::json_writer::JsonWriter::new(pretty);
    out.begin_object();
    out.field("format", &Json::from(FORMAT));
    out.field("linkDefs", &link_defs_value(document, source, &lines));
    out.field("problems", &problems_value(document, source, &lines));
    out.key("root");
    write_tree(&mut out, &document.arena, document.root, source, &lines);
    out.end_object();
    out.finish()
}

/// One pending piece of the tree's serialization.
enum Step {
    /// Writes a node as the next value.
    Node(NodeId),
    /// Closes a node's `children` array.
    EndChildren,
    /// Writes a node's fields after `children` and closes it.
    Close(NodeId),
}

/// Writes the subtree at `root`, keys in sorted order, from a work
/// stack.
fn write_tree(
    out: &mut zmark_mdast::json_writer::JsonWriter,
    arena: &Arena<'_>,
    root: NodeId,
    source: &str,
    lines: &LineIndex,
) {
    let mut stack = vec![Step::Node(root)];
    while let Some(step) = stack.pop() {
        match step {
            Step::Node(id) => {
                out.begin_object();
                if has_children_field(arena.kind(id)) {
                    write_fields_before_children(out, arena.kind(id));
                    out.key("children");
                    out.begin_array();
                    stack.push(Step::Close(id));
                    stack.push(Step::EndChildren);
                    for child in arena.children(id).iter().rev() {
                        stack.push(Step::Node(*child));
                    }
                } else {
                    write_fields_after_children(out, arena, id, source, lines);
                    out.end_object();
                }
            }
            Step::EndChildren => out.end_array(),
            Step::Close(id) => {
                write_fields_after_children(out, arena, id, source, lines);
                out.end_object();
            }
        }
        if let Some(Step::Node(_)) = stack.last() {
            // The next node is an element of the children array that
            // is open; a node popped from an empty stack is the root,
            // whose key is already written.
            out.element();
        }
    }
}

/// Whether nodes of this kind carry a `children` array.
fn has_children_field(kind: &Node<'_>) -> bool {
    matches!(
        kind,
        Node::Document
            | Node::BlockQuote
            | Node::List(_)
            | Node::Item(_)
            | Node::Heading(_)
            | Node::Paragraph
            | Node::Emphasis
            | Node::Strong
            | Node::Link(_)
            | Node::Extension(_)
    )
}

/// The fields that sort before `children`: only an extension node's
/// `attrs`.
fn write_fields_before_children(out: &mut zmark_mdast::json_writer::JsonWriter, kind: &Node<'_>) {
    if let Node::Extension(ext) = kind {
        out.field("attrs", &attrs_value(&ext.attrs));
    }
}

/// The fields that sort after `children` (every field, for a node
/// without children), in sorted key order, as [`node_value`] builds
/// them.
fn write_fields_after_children(
    out: &mut zmark_mdast::json_writer::JsonWriter,
    arena: &Arena<'_>,
    id: NodeId,
    source: &str,
    lines: &LineIndex,
) {
    let mut fields = node_fields(arena.kind(id));
    fields.remove("children");
    fields.insert(
        "position".into(),
        position_value(source, lines, arena.span(id)),
    );
    for (key, value) in &fields {
        if key == "attrs" {
            continue;
        }
        out.field(key, value);
    }
}

/// The `position` object for the byte span `[start, end)`.
fn position_value(source: &str, lines: &LineIndex, span: Span) -> Json {
    let point = |at: usize| -> Json {
        let Point {
            line,
            column,
            offset,
        } = lines.point(source, at);
        Json::object([
            ("line", Json::from(line)),
            ("column", Json::from(column)),
            ("offset", Json::from(offset)),
        ])
    };
    Json::object([("start", point(span.start)), ("end", point(span.end))])
}

/// The node for one arena node: its type, position, own fields and
/// children.
#[cfg(feature = "serde")]
fn node_value(arena: &Arena<'_>, id: NodeId, source: &str, lines: &LineIndex) -> Json {
    let mut node = node_fields(arena.kind(id));
    if node.contains_key("children") {
        node.insert("children".into(), children_value(arena, id, source, lines));
    }
    node.insert(
        "position".into(),
        position_value(source, lines, arena.span(id)),
    );
    Json::Object(node)
}

/// A node's type and own fields, with an empty `children` array for
/// the kinds that carry one and no position: the part of a node that
/// does not depend on its subtree.
fn node_fields(kind: &Node<'_>) -> BTreeMap<String, Json> {
    let mut node = BTreeMap::new();
    match kind {
        Node::Document => {
            node.insert("type".into(), Json::from("document"));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::BlockQuote => {
            node.insert("type".into(), Json::from("block_quote"));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::List(data) => {
            node.insert("type".into(), Json::from("list"));
            node.insert("ordered".into(), Json::from(data.ordered));
            node.insert("start".into(), Json::from(data.start));
            node.insert("tight".into(), Json::from(data.tight));
            node.insert(
                "marker".into(),
                Json::from(char::from(data.marker).to_string()),
            );
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::Item(data) => {
            node.insert("type".into(), Json::from("item"));
            node.insert("padding".into(), Json::from(data.padding));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::Heading(data) => {
            node.insert("type".into(), Json::from("heading"));
            node.insert("level".into(), Json::from(data.level));
            node.insert("setext".into(), Json::from(data.setext));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::ThematicBreak => {
            node.insert("type".into(), Json::from("thematic_break"));
        }
        Node::Paragraph => {
            node.insert("type".into(), Json::from("paragraph"));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::CodeBlock(data) => {
            node.insert("type".into(), Json::from("code_block"));
            node.insert("fenced".into(), Json::from(data.fenced));
            node.insert(
                "fence_char".into(),
                Json::from(char::from(data.fence_char).to_string()),
            );
            node.insert("info".into(), Json::from(data.info.as_deref()));
            node.insert("literal".into(), Json::from(&*data.literal));
        }
        Node::HtmlBlock(data) => {
            node.insert("type".into(), Json::from("html_block"));
            node.insert("kind".into(), Json::from(data.kind));
            node.insert("literal".into(), Json::from(&*data.literal));
        }
        Node::Text(text) => {
            node.insert("type".into(), Json::from("text"));
            node.insert("value".into(), Json::from(&**text));
        }
        Node::CodeSpan(text) => {
            node.insert("type".into(), Json::from("code_span"));
            // The raw source between the fence markers, backslashes and
            // all; renderers strip the edges. Same rule as the tree.
            node.insert("value".into(), Json::from(&**text));
        }
        Node::InlineHtml(text) => {
            node.insert("type".into(), Json::from("inline_html"));
            node.insert("value".into(), Json::from(&**text));
        }
        Node::SoftBreak => {
            node.insert("type".into(), Json::from("soft_break"));
        }
        Node::HardBreak => {
            node.insert("type".into(), Json::from("hard_break"));
        }
        Node::Emphasis => {
            node.insert("type".into(), Json::from("emphasis"));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::Strong => {
            node.insert("type".into(), Json::from("strong"));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::Link(data) => {
            node.insert("type".into(), Json::from("link"));
            node.insert("url".into(), Json::from(&*data.url));
            node.insert("title".into(), Json::from(data.title.as_deref()));
            node.insert("image".into(), Json::from(data.image));
            node.insert("reference".into(), reference_value(&data.reference));
            node.insert("children".into(), Json::Array(Vec::new()));
        }
        Node::Extension(ext) => {
            node.insert("type".into(), Json::from(ext.kind.as_str()));
            node.insert("attrs".into(), attrs_value(&ext.attrs));
            // Extension nodes always carry children, even when empty,
            // so consumers can treat extension kinds uniformly.
            node.insert("children".into(), Json::Array(Vec::new()));
        }
    }
    node
}

/// The children of one node.
#[cfg(feature = "serde")]
fn children_value(arena: &Arena<'_>, id: NodeId, source: &str, lines: &LineIndex) -> Json {
    Json::Array(
        arena
            .children(id)
            .iter()
            .map(|child| node_value(arena, *child, source, lines))
            .collect(),
    )
}

/// The `reference` field of a link: `null` for an inline link, or the
/// reference label and how the reference was written.
fn reference_value(reference: &Option<LinkRef<'_>>) -> Json {
    match reference {
        None => Json::Null,
        Some(link_ref) => Json::object([
            ("label", Json::from(&*link_ref.label)),
            (
                "kind",
                Json::from(match link_ref.kind {
                    LinkRefKind::Full => "full",
                    LinkRefKind::Collapsed => "collapsed",
                    LinkRefKind::Shortcut => "shortcut",
                }),
            ),
        ]),
    }
}

/// Extension attributes as `{name, value}` pairs, in declaration order.
fn attrs_value(attrs: &[(Name, AttrValue)]) -> Json {
    Json::Array(
        attrs
            .iter()
            .map(|(name, value)| {
                let value = match value {
                    AttrValue::Str(text) => Json::from(text.as_str()),
                    AttrValue::Int(number) => Json::from(*number),
                    AttrValue::Bool(flag) => Json::Bool(*flag),
                };
                Json::object([("name", Json::from(name.as_str())), ("value", value)])
            })
            .collect(),
    )
}
