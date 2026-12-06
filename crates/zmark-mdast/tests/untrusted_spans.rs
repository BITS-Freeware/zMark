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
