//! Kill tests for the cargo-mutants survivors in `basic_html.rs` that
//! M20's run found (decision 0040's policy; `docs/testing/results.md`
//! records the run). Each `kills:` comment names the mutants its test
//! catches.
//!
//! These trees are ones the parser never builds but an extension's
//! post-processing pass can: the renderer takes any tree.

use std::sync::Arc;

use zmark_core::basic_html::{render, render_with};
use zmark_core::extension::{
    AttrValue, CodeHighlighter, CoreNode, Extension, Options, OverrideChildren,
};
use zmark_core::node::{CodeBlockData, Node};
use zmark_core::parser::{parse_document as parse, parse_with};
use zmark_core::span::Span;

#[test]
fn a_document_inside_the_tree_renders_its_blocks() {
    // kills: crates/zmark-core/src/basic_html.rs:313:13: delete match arm Node::Document in Renderer<'_>::block
    let mut document = parse("a\n\nb\n");
    let root = document.root;
    let blocks = document.arena.children(root).to_vec();
    let inner = document.arena.alloc(Node::Document, Span::new(0, 0));
    document.arena.set_children(inner, blocks);
    document.arena.set_children(root, vec![inner]);
    assert_eq!(render(&document), "<p>a</p>\n<p>b</p>\n");
}

#[test]
fn an_item_outside_its_list_renders_as_a_loose_item() {
    // kills: crates/zmark-core/src/basic_html.rs:335:13: delete match arm Node::Item(_) in Renderer<'_>::block
    let mut document = parse("- a\n");
    let root = document.root;
    let list = document.arena.children(root)[0];
    let items = document.arena.children(list).to_vec();
    document.arena.set_children(root, items);
    assert_eq!(render(&document), "<li>\n<p>a</p>\n</li>\n");
}

/// Highlights any language, so only the renderer decides what it gets.
struct Everything;

impl CodeHighlighter for Everything {
    fn highlight(&self, code: &str, language: &str) -> Option<String> {
        Some(format!(
            "<b data-language=\"{language}\">{}</b>",
            code.trim_end()
        ))
    }
}

#[test]
fn an_info_string_with_an_empty_first_word_offers_no_language() {
    // kills: crates/zmark-core/src/basic_html.rs:413:57: replace match guard !language.is_empty() with true in Renderer<'_>::block
    // The parser trims info strings, so only an extension can leave
    // one starting with a space; its first word is empty, and the
    // highlighter is not asked about an empty language.
    let mut options = Options::new();
    options.highlighter(Arc::new(Everything));
    let mut document = parse("```rust\nx\n```\n");
    let block = document.arena.children(document.root)[0];
    document.arena.set_kind(
        block,
        Node::CodeBlock(Box::new(CodeBlockData {
            fenced: true,
            fence_char: b'`',
            info: Some(" rust".into()),
            literal: "x\n".into(),
        })),
    );
    assert_eq!(
        render_with(&document, &options),
        "<pre><code class=\"language-\">x\n</code></pre>\n"
    );
}

/// Writes an image as its description's plain text.
struct Described;

impl Extension for Described {
    fn name(&self) -> &str {
        "described"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["link".to_owned()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let alt = node.attrs.iter().find(|(name, _)| name == "alt");
        let Some((_, AttrValue::Str(alt))) = alt else {
            return false;
        };
        out.push_str(&format!("({alt})"));
        true
    }
}

#[test]
fn an_image_hook_gets_the_whole_description_as_text() {
    let mut options = Options::new();
    options.extension(Arc::new(Described));
    for (source, expected) in [
        ("![a `` `b` `` *c*<i>](u)\n", "<p>(a `b` c<i>)</p>\n"),
        ("![a\nb  \nc\\\nd](u)\n", "<p>(a b c d)</p>\n"),
        ("![a ![b `c`](v)](u)\n", "<p>(a b c)</p>\n"),
    ] {
        let html = render_with(&parse_with(source, &options), &options);
        assert_eq!(html, expected, "{source:?}");
    }
}
