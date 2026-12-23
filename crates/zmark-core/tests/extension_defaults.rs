//! What an extension that overrides nothing says and does: the defaults
//! are part of the trait's contract, and every hook a new version adds
//! must leave an extension that does not know it as it was.

use std::sync::Arc;

use zmark_core::basic_html::{render, render_with};
use zmark_core::extension::{CodeHighlighter, Extension, Incremental, Options};
use zmark_core::parser::{parse_document, parse_with};
use zmark_core::problems::Problem;
use zmark_core::span::Span;

struct Bare;

impl Extension for Bare {
    fn name(&self) -> &str {
        "bare"
    }
}

struct BareHighlighter;

impl CodeHighlighter for BareHighlighter {
    fn highlight(&self, _: &str, _: &str) -> Option<String> {
        None
    }
}

#[test]
fn the_defaults_declare_nothing() {
    assert!(Bare.kinds().is_empty());
    assert!(Bare.option_decls().is_empty());
    assert!(Bare.stream_kinds().is_empty());
    assert!(Bare.render_kinds().is_empty());
    assert_eq!(Bare.inline_triggers(), b"");
    assert_eq!(Bare.inline_trigger_follow(b'a'), b"");
    assert_eq!(Bare.inline_skip_bytes(), b"");
    assert_eq!(Bare.text_marks(), b"");
    assert_eq!(Bare.block_start_bytes(), None);
    assert_eq!(Bare.incremental(), Incremental::FullParse);
    assert!(!Bare.owns_problem(&Problem::new("a", Span::new(0, 1))));
    assert_eq!(BareHighlighter.take_error(), None);
}

#[test]
fn the_defaults_change_nothing() {
    let mut out = String::from("kept");
    assert!(!Bare.fill_slot("key", &mut out));
    assert_eq!(out, "kept");
    assert!(!Bare.filters_html());
    assert!(Bare.html_filter(b"<script>"));

    let source = "# a *b*\n\n> - <b>c</b> [d](/e)\n\n``` f\ng\n```\n\n<div>\n";
    let mut options = Options::new();
    options.extension(Arc::new(Bare));
    options.highlighter(Arc::new(BareHighlighter));
    let doc = parse_with(source, &options);
    assert_eq!(render_with(&doc, &options), render(&parse_document(source)));
    assert!(doc.problems.is_empty());
}

/// Lists a kind to render and leaves `render_kind` out, so it declines.
struct Lister;

impl Extension for Lister {
    fn name(&self) -> &str {
        "lister"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["paragraph".to_string(), "emphasis".to_string()]
    }
}

#[test]
fn a_listed_kind_without_a_hook_renders_as_ever() {
    let source = "a *b* c\n";
    let mut options = Options::new();
    options.extension(Arc::new(Lister));
    assert_eq!(
        render_with(&parse_with(source, &options), &options),
        "<p>a <em>b</em> c</p>\n"
    );
}
