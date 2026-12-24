//! The mdast export of the node kinds remark has no utility for: the
//! highlight mark, wiki links, description lists, heading
//! identifiers, display math, and a host extension's own nodes. Each
//! carries `data.hName` (and `hProperties`) so mdast-to-HTML tools
//! render the HTML zMark renders (decision 0055). remark's GFM
//! extensions are compared in `mdast_fixtures.rs` instead.

use serde_json::{Value, json};
use std::sync::Arc;
use zmark_core::arena::NodeId;
use zmark_core::extension::{AttrValue, ExtNode, Extension, KindDecl, Options, TreeCtx};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;

/// The tree for `src` under the named built-ins, as JSON.
fn tree(src: &str, names: &[&str]) -> Value {
    let mut options = Options::new();
    for name in names {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    export(src, &options)
}

fn export(src: &str, options: &Options) -> Value {
    let document = parse_with(src, options);
    let json = zmark_mdast::to_json(&zmark_mdast::to_mdast(src, &document), false);
    serde_json::from_str(&json).expect("the export is JSON")
}

/// The tree without positions, which these tests do not pin.
fn shape(mut value: Value) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("position");
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    value
}

/// The first paragraph's children.
fn inlines(value: &Value) -> Value {
    shape(value["children"][0]["children"].clone())
}

/// The `[start, end]` offsets of a node's position.
fn offsets(node: &Value) -> [u64; 2] {
    [
        node["position"]["start"]["offset"].as_u64().unwrap(),
        node["position"]["end"]["offset"].as_u64().unwrap(),
    ]
}

#[test]
fn highlight_is_a_mark_element() {
    let value = tree("a ==b== c\n", &["highlight"]);
    assert_eq!(
        inlines(&value),
        json!([
            {"type": "text", "value": "a "},
            {"type": "mark", "children": [{"type": "text", "value": "b"}], "data": {"hName": "mark"}},
            {"type": "text", "value": " c"}
        ])
    );
    assert_eq!(offsets(&value["children"][0]["children"][1]), [2, 7]);
}

#[test]
fn wiki_links_carry_their_target_and_href() {
    let value = tree("see [[Page#Top|the page]] and [[Other]]\n", &["wiki_links"]);
    assert_eq!(
        inlines(&value),
        json!([
            {"type": "text", "value": "see "},
            {
                "type": "wikiLink",
                "target": "Page#Top",
                "children": [{"type": "text", "value": "the page"}],
                "data": {"hName": "a", "hProperties": {"className": ["wikilink"], "href": "Page%23Top"}}
            },
            {"type": "text", "value": " and "},
            {
                "type": "wikiLink",
                "target": "Other",
                "children": [{"type": "text", "value": "Other"}],
                "data": {"hName": "a", "hProperties": {"className": ["wikilink"], "href": "Other"}}
            }
        ])
    );
    let link = &value["children"][0]["children"][1];
    assert_eq!(offsets(link), [4, 25]);
    assert_eq!(offsets(&link["children"][0]), [15, 23]);
}

#[test]
fn a_dangerous_wiki_target_gets_an_empty_href() {
    let value = tree("[[javascript:alert(1)]]\n", &["wiki_links"]);
    let link = &value["children"][0]["children"][0];
    assert_eq!(link["target"], "javascript:alert(1)");
    assert_eq!(link["data"]["hProperties"]["href"], "");
}

#[test]
fn description_lists_are_dl_dt_dd_elements() {
    let value = tree(
        "Term\n: Details\n\nNext\n: One\n: Two\n",
        &["description_lists"],
    );
    let list = shape(value["children"][0].clone());
    let term = |text: &str| json!({"type": "descriptionTerm", "children": [{"type": "text", "value": text}], "data": {"hName": "dt"}});
    let details = |text: &str| {
        json!({
            "type": "descriptionDetails",
            "children": [{"type": "paragraph", "children": [{"type": "text", "value": text}]}],
            "data": {"hName": "dd"}
        })
    };
    // The items between them splice away, as in zMark's HTML.
    assert_eq!(
        list,
        json!({
            "type": "descriptionList",
            "children": [term("Term"), details("Details"), term("Next"), details("One"), details("Two")],
            "data": {"hName": "dl"}
        })
    );
}

#[test]
fn heading_identifiers_become_an_id_property() {
    let value = tree(
        "# Hello World\n\n## Hello World\n",
        &["heading_identifiers"],
    );
    let ids: Vec<_> = value["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|heading| heading["data"]["hProperties"]["id"].clone())
        .collect();
    assert_eq!(ids, [json!("hello-world"), json!("hello-world-1")]);
    // Without the extension a heading has no data at all.
    let plain = tree("# Hello World\n", &[]);
    assert!(plain["children"][0].get("data").is_none());
}

#[test]
fn display_math_is_inline_math_with_a_display_class() {
    let value = tree("a $x$ b $$y$$ c\n", &["math"]);
    let nodes = inlines(&value);
    assert_eq!(nodes[1]["type"], "inlineMath");
    assert_eq!(
        nodes[1]["data"]["hProperties"]["className"],
        json!(["language-math", "math-inline"])
    );
    assert_eq!(nodes[3]["value"], "y");
    assert_eq!(
        nodes[3]["data"]["hProperties"]["className"],
        json!(["language-math", "math-display"])
    );
    assert_eq!(offsets(&value["children"][0]["children"][3]), [8, 13]);
}

/// A host extension that wraps each paragraph's text in a `marked`
/// node with one attribute of each kind.
struct Marker;

impl Extension for Marker {
    fn name(&self) -> &str {
        "marker"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "marked".to_owned(),
            container: true,
            inline_text: true,
            attrs: vec!["label".to_owned(), "level".to_owned(), "seen".to_owned()],
        }]
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let paragraphs: Vec<NodeId> = ctx
            .arena
            .children(ctx.root)
            .iter()
            .copied()
            .filter(|&id| matches!(ctx.arena.kind(id), Node::Paragraph))
            .collect();
        for id in paragraphs {
            let span = ctx.arena.span(id);
            let children = ctx.arena.take_children(id);
            let marked = ctx.arena.alloc(
                Node::Extension(Box::new(ExtNode {
                    kind: "marked".into(),
                    attrs: vec![
                        ("label".into(), AttrValue::Str("alice".to_owned())),
                        ("level".into(), AttrValue::Int(2)),
                        ("seen".into(), AttrValue::Bool(true)),
                    ],
                })),
                span,
            );
            for child in children {
                ctx.arena.push_child(marked, child);
            }
            ctx.arena.push_child(id, marked);
        }
    }
}

#[test]
fn a_host_extension_node_keeps_its_kind_and_attributes() {
    let mut options = Options::new();
    options.extension(Arc::new(Marker));
    let value = export("hello *you*\n", &options);
    assert_eq!(
        inlines(&value),
        json!([{
            "type": "marked",
            "attributes": {"label": "alice", "level": 2, "seen": true},
            "children": [
                {"type": "text", "value": "hello "},
                {"type": "emphasis", "children": [{"type": "text", "value": "you"}]}
            ]
        }])
    );
    assert_eq!(offsets(&value["children"][0]["children"][0]), [0, 11]);
}

/// The same node around a block, or inside a paragraph, holds its
/// children as blocks or as inline content.
#[test]
fn a_host_node_around_blocks_holds_blocks() {
    struct Wrapper;
    impl Extension for Wrapper {
        fn name(&self) -> &str {
            "wrapper"
        }
        fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
            let blocks = ctx.arena.take_children(ctx.root);
            let span = ctx.arena.span(ctx.root);
            let node = |kind: &str| {
                Node::Extension(Box::new(ExtNode {
                    kind: kind.into(),
                    attrs: Vec::new(),
                }))
            };
            // One node holds the first paragraph's text, one the rest.
            let texts = ctx.arena.take_children(blocks[0]);
            let line = ctx.arena.alloc(node("line"), ctx.arena.span(blocks[0]));
            ctx.arena.set_children(line, texts);
            let wrapped = ctx.arena.alloc(node("panel"), span);
            ctx.arena.set_children(wrapped, blocks[1..].to_vec());
            ctx.arena.set_children(ctx.root, vec![line, wrapped]);
        }
    }
    let mut options = Options::new();
    options.extension(Arc::new(Wrapper));
    let value = shape(export("a *b*\n\nc\n\n- d\n", &options));
    let paragraph =
        |text: &str| json!({"type": "paragraph", "children": [{"type": "text", "value": text}]});
    assert_eq!(
        value["children"],
        json!([
            {
                "type": "line",
                "attributes": {},
                "children": [
                    {"type": "text", "value": "a "},
                    {"type": "emphasis", "children": [{"type": "text", "value": "b"}]}
                ]
            },
            {
                "type": "panel",
                "attributes": {},
                "children": [
                    paragraph("c"),
                    {
                        "type": "list",
                        "ordered": false,
                        "start": null,
                        "spread": false,
                        "children": [
                            {"type": "listItem", "spread": false, "checked": null, "children": [paragraph("d")]}
                        ]
                    }
                ]
            }
        ])
    );
}

#[test]
fn a_table_has_its_columns_and_its_cells_places() {
    // Escaped pipes stay in their cell, space around a row is no cell,
    // and a table of only its header still covers its delimiter row.
    let source = "  a \\| b | c |d| e  \n:-|-:|:-:|-\n| 1 | \\\\ |\n";
    let value = tree(source, &["tables"]);
    let table = &value["children"][0];
    assert_eq!(table["align"], json!(["left", "right", "center", null]));
    let cells = |row: &Value| -> Vec<&str> {
        row["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|cell| {
                let [start, end] = offsets(cell);
                &source[start as usize..end as usize]
            })
            .collect()
    };
    let rows = table["children"].as_array().unwrap();
    assert_eq!(cells(&rows[0]), ["a \\| b ", "| c ", "|d", "| e  "]);
    assert_eq!(cells(&rows[1]), ["| 1 ", "| \\\\ |"]);
    assert_eq!(offsets(table)[1] as usize, source.trim_end().len());

    let header = tree("> | a |\r\n> |---| \r\n\r\nb", &["tables"]);
    assert_eq!(offsets(&header["children"][0]["children"][0]), [2, 17]);
}

#[test]
fn front_matter_is_the_lines_between_its_fences() {
    // The node covers the blank lines after it; the yaml node does not.
    for (source, value, end) in [
        ("---\na: b\n---\n\n\nc\n", "a: b", 12),
        ("---\r\na: b\r\n\r\n---\r\n\r\nc\r\n", "a: b\r\n", 16),
        ("---\n\n---\nc\n", "", 8),
        ("---\r\n\r\n---\r\nc\r\n", "", 10),
        ("---\n\n\na\n\n---\n", "\n\na\n", 12),
    ] {
        let tree = tree(source, &["front_matter"]);
        let yaml = &tree["children"][0];
        assert_eq!(yaml["type"], "yaml", "{source:?}");
        assert_eq!(yaml["value"], value, "{source:?}");
        assert_eq!(offsets(yaml), [0, end], "{source:?}");
    }
}

#[test]
fn a_definitions_label_is_the_text_between_its_brackets() {
    let value = tree("[a\\]b&amp;\n c]: /u\n", &[]);
    let definition = &value["children"][0];
    assert_eq!(definition["label"], "a]b&\n c");
    assert_eq!(definition["identifier"], "a\\]b&amp; c");
}

#[test]
fn definitions_come_where_they_stand() {
    // Into the item that holds them, before the block after them, and
    // out of a list that ended.
    let kinds = |node: &Value| -> Vec<String> {
        node["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| node["type"].as_str().unwrap().to_owned())
            .collect()
    };
    let root = tree("- [a]: /u\n\n  b\n- [c]: /v\n\n[d]: /w\n[e]: /x\nf\n", &[]);
    assert_eq!(
        kinds(&root),
        ["list", "definition", "definition", "paragraph"]
    );
    let items = &root["children"][0]["children"];
    assert_eq!(kinds(&items[0]), ["definition", "paragraph"]);
    assert_eq!(items[0]["spread"], true);
    assert_eq!(kinds(&items[1]), ["definition"]);
}

#[test]
fn a_line_of_quote_marks_and_spaces_is_blank() {
    for (source, list, item) in [
        ("> - a\n>  \n>   b\n", false, true),
        ("> - a\n> \t\n> - b\n", true, false),
        ("> - a\n>   b\n> - c\n", false, false),
    ] {
        let root = tree(source, &[]);
        let found = &root["children"][0]["children"][0];
        assert_eq!(found["spread"], list, "{source:?}");
        assert_eq!(found["children"][0]["spread"], item, "{source:?}");
    }
}

#[test]
fn unknown_block_extension_starting_with_inline_extension_does_not_panic() {
    use zmark_core::extension::{BlockStartCtx, Extension, KindDecl, LookCtx};
    use zmark_core::node::Node;
    use zmark_core::span::Span;

    struct InlineTextBlock;
    impl Extension for InlineTextBlock {
        fn name(&self) -> &str {
            "inline_text_block"
        }

        fn kinds(&self) -> Vec<KindDecl> {
            vec![KindDecl {
                kind: "callout_line".to_owned(),
                container: false,
                inline_text: true,
                attrs: vec![],
            }]
        }

        fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
            !ctx.indented && ctx.line.starts_with(b"@@ ")
        }

        fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
            if ctx.indented() || !ctx.line().starts_with(b"@@ ") {
                return;
            }
            let text = String::from_utf8_lossy(&ctx.line()[3..]).into_owned();
            let offset = ctx.line_offset() + 3;
            let span = Span::new(offset, offset + text.len());
            let node = ctx.open_extension("callout_line", Box::new(()));
            let text_id = ctx.arena().alloc(Node::Text(text.into()), span);
            ctx.arena().push_child(node, text_id);
        }
    }

    let mut options = Options::new();
    options.extension(Arc::new(InlineTextBlock));
    for ext in zmark_ext::by_name("strikethrough").expect("strikethrough") {
        options.extension(ext);
    }

    // Starts with an inline extension child followed by plain text: must not
    // panic in `block_node`, and must export `strikethrough` as `delete`.
    let both = shape(export("@@ ~~strike~~ plain\n", &options));
    assert_eq!(
        both["children"],
        json!([{
            "type": "callout_line",
            "attributes": {},
            "children": [
                {"type": "delete", "children": [{"type": "text", "value": "strike"}]},
                {"type": "text", "value": " plain"}
            ]
        }])
    );

    // Only child is an inline extension: still exports as `delete`.
    let solo = shape(export("@@ ~~strike~~\n", &options));
    assert_eq!(
        solo["children"],
        json!([{
            "type": "callout_line",
            "attributes": {},
            "children": [
                {"type": "delete", "children": [{"type": "text", "value": "strike"}]}
            ]
        }])
    );
}
