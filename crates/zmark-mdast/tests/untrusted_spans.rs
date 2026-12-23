//! An extension can give a node any span. The parser keeps its own on
//! character boundaries, but the export must not panic on a span past
//! the end of the source or inside a character (found by fuzzing the
//! C host boundary): it takes such an offset back to the nearest
//! boundary before it.

use std::sync::Arc;
use zmark_core::arena::NodeId;
use zmark_core::extension::{Extension, Options, TreeCtx};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::span::Span;

/// Moves every text node's span one byte in at the start and far past
/// the end of the source.
struct Skew;

impl Extension for Skew {
    fn name(&self) -> &str {
        "skew"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let mut stack: Vec<NodeId> = vec![ctx.root];
        while let Some(id) = stack.pop() {
            if matches!(ctx.arena.kind(id), Node::Text(_)) {
                let span = ctx.arena.span(id);
                ctx.arena
                    .set_span(id, Span::new(span.start + 1, span.end + 1_000));
            }
            stack.extend(ctx.arena.children(id).iter().copied());
        }
    }
}

#[test]
fn spans_off_the_boundaries_export() {
    let mut options = Options::new();
    options.extension(Arc::new(Skew));
    for source in [
        "\u{e9}t\u{e9} *\u{e9}* [\u{1f600}](u)\n",
        "- \u{4e2d}\u{6587}\n\n> \u{e9}\n",
    ] {
        let document = parse_with(source, &options);
        let mdast = zmark_mdast::to_mdast(source, &document);
        let json = zmark_mdast::to_json(&mdast, false);
        let value: serde_json::Value = serde_json::from_str(&json).expect("the export is JSON");
        // The text past the end ends at the source's last point.
        assert!(json.contains("\"end\""), "{value}");
    }
}

#[test]
fn a_wiki_link_in_text_kept_in_front_of_a_table_exports() {
    // Regression (found by fuzzing the exporters): the text a table
    // keeps in front of its header had spans counted in its NUL-replaced
    // text, and the wiki link mapping sliced the source inside a
    // character. Five NULs put the link's inner text, counted in the
    // replaced text, inside the U+FFFD after it.
    let source = "\0\0\0\0\0[[a *b*]] \u{fffd}c\n|x|\n|-|\n";
    let mut options = Options::new();
    for extension in zmark_ext::by_name("all").expect("the bundle exists") {
        options.extension(extension);
    }
    let document = parse_with(source, &options);
    let json = zmark_mdast::to_json(&zmark_mdast::to_mdast(source, &document), false);
    assert!(
        json.contains(r#""type":"wikiLink","target":"a *b*""#),
        "{json}"
    );
}

/// Puts every block quote inside a document node of its own.
struct Nested;

impl Extension for Nested {
    fn name(&self) -> &str {
        "nested"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let mut blocks = ctx.arena.take_children(ctx.root);
        for block in &mut blocks {
            if matches!(ctx.arena.kind(*block), Node::BlockQuote) {
                let inner = ctx.arena.alloc(Node::Document, ctx.arena.span(*block));
                ctx.arena.push_child(inner, *block);
                *block = inner;
            }
        }
        ctx.arena.set_children(ctx.root, blocks);
    }
}

#[test]
fn a_document_inside_the_document_exports_as_its_blocks() {
    let mut options = Options::new();
    options.extension(Arc::new(Nested));
    let source = "a\n\n> b\n\nc\n";
    let export = |options: &Options| {
        zmark_mdast::to_json(
            &zmark_mdast::to_mdast(source, &parse_with(source, options)),
            false,
        )
    };
    assert_eq!(export(&options), export(&Options::new()));
}

/// Takes the headings out of the tree and stretches every paragraph over
/// the whole source.
struct Trim {
    stretch: bool,
}

impl Extension for Trim {
    fn name(&self) -> &str {
        "trim"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let whole = ctx.arena.span(ctx.root);
        let mut stack = vec![ctx.root];
        while let Some(id) = stack.pop() {
            let mut blocks = ctx.arena.children(id).to_vec();
            stack.extend(&blocks);
            blocks.retain(|&kid| !matches!(ctx.arena.kind(kid), Node::Heading(_)));
            if blocks.len() < ctx.arena.children(id).len() {
                ctx.arena.set_children(id, blocks);
            }
            if self.stretch && matches!(ctx.arena.kind(id), Node::Paragraph) {
                ctx.arena.set_span(id, whole);
            }
        }
    }
}

fn export_trimmed(source: &str, stretch: bool) -> serde_json::Value {
    let mut options = Options::new();
    options.extension(Arc::new(Trim { stretch }));
    let document = parse_with(source, &options);
    let json = zmark_mdast::to_json(&zmark_mdast::to_mdast(source, &document), false);
    serde_json::from_str(&json).expect("the export is JSON")
}

#[test]
fn a_line_left_between_blocks_is_not_a_blank_one() {
    // Where a heading was, no blank line separates the paragraphs.
    let spread =
        |source| export_trimmed(source, false)["children"][0]["children"][0]["spread"].clone();
    assert_eq!(spread("- a\n  # x\n  b\n"), false);
    assert_eq!(spread("- a\n  # x\n\n  b\n"), true);
}

#[test]
fn a_definition_under_a_stretched_paragraph_is_still_exported() {
    let tree = export_trimmed("a\n\n[b]: /u\n", true);
    let kinds: Vec<_> = tree["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["paragraph", "definition"]);
}
