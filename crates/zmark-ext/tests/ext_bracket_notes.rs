//! An extension bracket (decision 0082) with the built-in extensions
//! inside it: a footnote reference resolves against the page's
//! definitions and a bare URL still becomes a link, as an inline note
//! `^[...]` needs.

use std::sync::Arc;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    ExtNode, Extension, InlineTriggerCtx, KindDecl, Options, RenderedChild,
};
use zmark_core::parser::parse_with;

struct Notes;

impl Extension for Notes {
    fn name(&self) -> &str {
        "notes"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "note".to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        if ctx.rest_of_line().get(1) == Some(&b'[') {
            ctx.open_bracket(2, "note", Vec::new());
        }
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        if node.kind == "note" {
            out.push_str("<aside>");
            for child in children {
                out.push_str(&child.html);
            }
            out.push_str("</aside>");
        }
    }
}

fn html(source: &str) -> String {
    let mut options = Options::new();
    options.extension(Arc::new(Notes));
    options.extension(zmark_ext::footnotes());
    options.extension(zmark_ext::autolink());
    render_with(&parse_with(source, &options), &options)
}

#[test]
fn a_footnote_reference_inside_a_note_resolves() {
    let out = html("a ^[see\nthe note[^1]] b\n\n[^1]: text\n");
    assert!(
        out.starts_with(
            "<p>a <aside>see\nthe note<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup></aside> b</p>\n"
        ),
        "{out}"
    );
    assert!(out.contains("<section class=\"footnotes\""), "{out}");
}

#[test]
fn a_bare_url_inside_a_note_is_a_link() {
    assert_eq!(
        html("^[see https://example.com]\n"),
        "<p><aside>see <a href=\"https://example.com\">https://example.com</a></aside></p>\n"
    );
}

#[test]
fn a_url_in_a_note_keeps_balanced_brackets() {
    assert_eq!(
        html("^[at http://example.com/a[1]/b]\n"),
        "<p><aside>at <a href=\"http://example.com/a%5B1%5D/b\">http://example.com/a[1]/b</a></aside></p>\n"
    );
    // Outside a note a `]` stays in the URL, as in cmark-gfm.
    assert_eq!(
        html("see https://example.com]\n"),
        "<p>see <a href=\"https://example.com%5D\">https://example.com]</a></p>\n"
    );
}
