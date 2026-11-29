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
            let children = std::mem::take(&mut ctx.arena.entry_mut(id).children);
            let marked = ctx.arena.alloc(
                Node::Extension(ExtNode {
                    kind: "marked".to_owned(),
                    attrs: vec![
                        ("label".to_owned(), AttrValue::Str("alice".to_owned())),
                        ("level".to_owned(), AttrValue::Int(2)),
                        ("seen".to_owned(), AttrValue::Bool(true)),
                    ],
                }),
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
