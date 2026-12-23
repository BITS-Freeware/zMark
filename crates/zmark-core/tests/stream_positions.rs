//! A streamed node knows its place among its siblings, whether its
//! parent streams, renders its children itself, or is a core node, and
//! in its closing hook as in its opening one.

use std::sync::Arc;

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    BlockContinueCtx, BlockStartCtx, ContinueOutcome, Extension, InlineTriggerCtx, KindDecl,
    LookCtx, Name, Options, RenderedChild, StreamNode,
};
use zmark_core::parser::parse_with;
use zmark_core::to_html;

/// `^[...]` is a streamed node, and `~[...]` one that is not.
struct Places;

impl Extension for Places {
    fn name(&self) -> &str {
        "places"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        let kind = |kind: &str| KindDecl {
            kind: kind.to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        };
        vec![kind("streamed"), kind("whole")]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^~"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let kind = match ctx.byte() {
            b'^' => "streamed",
            _ => "whole",
        };
        ctx.open_bracket(2, Name::from_static(kind), Vec::new());
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec!["streamed".to_owned()]
    }

    fn render(
        &self,
        _: &zmark_core::extension::ExtNode,
        children: &[RenderedChild<'_>],
        out: &mut String,
    ) {
        for child in children {
            out.push_str(&child.html);
        }
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        let previous = node.previous().map(|id| node.arena().kind(id).kind_name());
        let index = node.index().expect("the node has a parent");
        out.push_str(&format!("({index} {}:", previous.unwrap_or("first")));
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        out.push_str(&format!(":{})", node.index().expect("a parent")));
    }
}

#[test]
fn a_streamed_node_knows_its_place() {
    let mut options = Options::new();
    options.extension(Arc::new(Places));
    for (source, expected) in [
        ("^[a]", "<p>(0 first:a:0)</p>\n"),
        // Among a core node's children, after a nested streamed node.
        (
            "a ^[b ^[c] ^[d]] ^[e]",
            "<p>a (1 text:b (1 text:c:1) (3 text:d:3):1) (3 text:e:3)</p>\n",
        ),
        (
            "*^[a]*^[b]",
            "<p><em>(0 first:a:0)</em>(1 emphasis:b:1)</p>\n",
        ),
        // Under a node that takes its children rendered.
        (
            "a ~[b ^[c ^[d]]^[e]] ^[f]",
            "<p>a b (1 text:c (1 text:d:1):1)(2 extension:e:2) (3 text:f:3)</p>\n",
        ),
    ] {
        let html = render_with(&parse_with(source, &options), &options);
        assert_eq!(html, expected, "{source}");
        assert_eq!(to_html(source, &options).unwrap(), expected, "{source}");
    }
}

/// `:::` holds blocks and streams, and `;;;` holds blocks and does not.
/// The streamed one opens with as many bytes as it is told.
struct Boxes(usize);

impl Extension for Boxes {
    fn name(&self) -> &str {
        "boxes"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        let kind = |kind: &str| KindDecl {
            kind: kind.to_owned(),
            container: true,
            inline_text: false,
            attrs: Vec::new(),
        };
        vec![kind("streamed"), kind("whole")]
    }

    fn contains_blocks(&self) -> bool {
        true
    }

    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        ctx.line.starts_with(b":::") || ctx.line.starts_with(b";;;")
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.line().starts_with(b":::") {
            ctx.open_extension("streamed", Box::new(()));
        } else if ctx.line().starts_with(b";;;") {
            ctx.open_extension("whole", Box::new(()));
        }
    }

    fn try_continue(&self, _: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        ContinueOutcome::Continue
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec!["streamed".to_owned()]
    }

    fn render(
        &self,
        _: &zmark_core::extension::ExtNode,
        children: &[RenderedChild<'_>],
        out: &mut String,
    ) {
        for child in children {
            out.push_str(&child.html);
        }
    }

    fn render_open(&self, _: StreamNode<'_>, out: &mut String) {
        out.push_str(&"(".repeat(self.0));
    }
}

/// A streamed node's child begins without a line break of its own, by
/// the length the output has there. A child that renders apart, in a
/// buffer of its own, can reach the same length, and breaks its lines
/// as ever.
#[test]
fn a_buffer_of_its_own_breaks_its_lines_whatever_its_length() {
    for opening in 0..60 {
        let mut options = Options::new();
        options.extension(Arc::new(Boxes(opening)));
        let source = ":::\n;;;\n> - a\n>\n>   b\n";
        let inside = "<blockquote>\n<ul>\n<li>\n<p>a</p>\n<p>b</p>\n</li>\n</ul>\n</blockquote>\n";
        assert_eq!(
            render_with(&parse_with(source, &options), &options),
            format!("{}{inside}", "(".repeat(opening)),
            "an opening of {opening} bytes"
        );
    }
}
