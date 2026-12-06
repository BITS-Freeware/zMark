//! Footnote definitions nested in other definitions, byte for byte as
//! comrak 0.51.0 renders them (decision 0018). The reference numbers a
//! definition when its renderer enters it and writes each number's
//! backrefs once, so a definition holding a nested one has its section
//! opened before it and writes no backrefs after the nested one did.
//! zMark used to number definitions on leaving them, which put the
//! section inside the first one and gave the outer one backrefs.
//!
//! One shape still differs: a nested definition as the first block of a
//! list item. The reference starts no line before a definition, and
//! zMark's renderer starts a line before every block extension node
//! that opens mid-line.

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

fn html(src: &str) -> String {
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    render_with(&parse_with(src, &options), &options)
}

/// Entering a definition numbers it, so the section opens before the
/// outer one; the nested definition's last paragraph takes the backref
/// slot (it has no references), and the outer one writes none after it.
#[test]
fn a_nested_definition_renders_inside_its_parent() {
    // kills: crates/zmark-ext/src/footnotes.rs:109:25: replace + with - in next_nested
    // kills: crates/zmark-ext/src/footnotes.rs:109:25: replace + with * in next_nested
    // kills: crates/zmark-ext/src/footnotes.rs:112:37: replace + with - in next_nested
    // kills: crates/zmark-ext/src/footnotes.rs:112:37: replace + with * in next_nested
    // kills: crates/zmark-ext/src/footnotes.rs:112:29: replace + with * in next_nested
    // kills: crates/zmark-ext/src/footnotes.rs:112:25: replace + with * in next_nested
    // kills: crates/zmark-ext/src/footnotes.rs:678:5: replace attr_bool -> bool with false
    assert_eq!(
        html("x[^1]\n\n[^1]: a\n\n    [^2]: b\n"),
        "<p>x<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-1\">\n<p>a</p>\n<li id=\"fn-2\">\n<p>b </p>\n</li>\n</li>\n</ol>\n</section>\n"
    );
}

/// Only the innermost definition's paragraph is a last child.
#[test]
fn definitions_nest_three_deep() {
    assert_eq!(
        html("x[^1]\n\n[^1]: a\n\n    [^2]: b\n\n        [^3]: c\n"),
        "<p>x<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-1\">\n<p>a</p>\n<li id=\"fn-2\">\n<p>b</p>\n<li id=\"fn-3\">\n<p>c </p>\n</li>\n</li>\n</li>\n</ol>\n</section>\n"
    );
}

/// A definition starts no new line before itself, unlike a block.
#[test]
fn a_nested_definition_follows_its_parents_tag_directly() {
    assert_eq!(
        html("x[^1]\n\n[^1]:\n    [^2]: b\n"),
        "<p>x<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-1\"><li id=\"fn-2\">\n<p>b </p>\n</li>\n</li>\n</ol>\n</section>\n"
    );
}

/// The outer definition's last paragraph keeps its space, but the
/// backrefs were written at this number already.
#[test]
fn a_paragraph_after_a_nested_definition_gets_no_second_backref() {
    assert_eq!(
        html("x[^1][^1]\n\n[^1]: a\n\n    [^2]: b\n\n    c\n"),
        "<p>x<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup><sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1-2\" data-footnote-ref>1</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-1\">\n<p>a</p>\n<li id=\"fn-2\">\n<p>b </p>\n</li>\n<p>c </p>\n</li>\n</ol>\n</section>\n"
    );
}

/// Each top-level definition carries its nested one along.
#[test]
fn definitions_with_nested_ones_render_in_reference_order() {
    assert_eq!(
        html("x[^3][^1]\n\n[^1]: a\n\n    [^2]: b\n\n[^3]: d\n\n    [^4]: e\n"),
        "<p>x<sup class=\"footnote-ref\"><a href=\"#fn-3\" id=\"fnref-3\" data-footnote-ref>1</a></sup><sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>2</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-3\">\n<p>d</p>\n<li id=\"fn-4\">\n<p>e </p>\n</li>\n</li>\n<li id=\"fn-1\">\n<p>a</p>\n<li id=\"fn-2\">\n<p>b </p>\n</li>\n</li>\n</ol>\n</section>\n"
    );
}

/// A nested definition after other blocks of a container in its
/// parent renders where it stands, as comrak 0.51.0 renders it.
#[test]
fn a_nested_definition_after_a_containers_first_block_renders_in_place() {
    // kills: footnotes.rs `search + offset` with `-` or `*` in next_nested
    assert_eq!(
        html("x[^1]\n\n[^1]: a\n\n    > q\n    >\n    > [^2]: b\n"),
        "<p>x<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-1\">\n<p>a</p>\n<blockquote>\n<p>q</p>\n<li id=\"fn-2\">\n<p>b </p>\n</li>\n</blockquote>\n</li>\n</ol>\n</section>\n"
    );
}

/// An extension block that writes its children's HTML twice.
struct Twice;

impl zmark_core::extension::Extension for Twice {
    fn name(&self) -> &str {
        "twice"
    }

    fn kinds(&self) -> Vec<zmark_core::extension::KindDecl> {
        vec![zmark_core::extension::KindDecl {
            kind: "twice".to_owned(),
            container: true,
            inline_text: false,
            attrs: Vec::new(),
        }]
    }

    fn contains_blocks(&self) -> bool {
        true
    }

    fn try_start(&self, ctx: &mut zmark_core::extension::BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.line().starts_with(b"!! ") {
            ctx.seek_content(3);
            ctx.open_extension_keep_rest("twice".to_owned(), Box::new(()));
        }
    }

    fn try_continue(
        &self,
        ctx: &mut zmark_core::extension::BlockContinueCtx<'_, '_, '_>,
    ) -> zmark_core::extension::ContinueOutcome {
        if ctx.line().starts_with(b"!! ") {
            ctx.consume_cols(3);
            zmark_core::extension::ContinueOutcome::Continue
        } else {
            zmark_core::extension::ContinueOutcome::Close
        }
    }

    fn render(
        &self,
        node: &zmark_core::extension::ExtNode,
        children: &[zmark_core::extension::RenderedChild<'_>],
        out: &mut String,
    ) {
        if node.kind != "twice" {
            return;
        }
        for _ in 0..2 {
            out.push_str("<div>\n");
            for child in children {
                out.push_str(&child.html);
            }
            out.push_str("</div>\n");
        }
    }
}

/// A nested definition's place is written once: an extension that
/// writes its children twice leaves a second copy of the place, and it
/// goes, so the output never holds the NUL bytes that mark it.
#[test]
fn a_nested_definitions_place_written_twice_renders_it_once() {
    // kills: footnotes.rs `!html.contains('\u{0}')` with the `!` deleted,
    // and `at + 1` and `close + 1` with `-` or `*`, in strip_placeholders
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    options.extension(std::sync::Arc::new(Twice));
    let source = "x[^1]\n\n[^1]: a\n\n    !! [^2]: b\n";
    let out = render_with(&parse_with(source, &options), &options);
    assert!(!out.contains('\u{0}'), "{out:?}");
    assert_eq!(
        out,
        "<p>x<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-1\">\n<p>a</p>\n<div>\n<li id=\"fn-2\">\n<p>b </p>\n</li>\n</div>\n<div>\n</div>\n</li>\n</ol>\n</section>\n"
    );
}
