//! The highlighting byte budget (decision 0060's amendment): a fenced
//! block whose code is longer than the budget renders as plain code,
//! and the highlighter is never called for it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::basic_html::render_with;
use zmark_core::extension::{CodeHighlighter, Options};
use zmark_core::parser::parse_with;

/// Wraps the code in `<b>` and counts its calls.
#[derive(Default)]
struct Counting {
    calls: AtomicUsize,
}

impl CodeHighlighter for Counting {
    fn highlight(&self, code: &str, _language: &str) -> Option<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Some(format!("<b>{}</b>", code.trim_end()))
    }
}

fn render(source: &str, budget: Option<usize>) -> (String, usize) {
    let highlighter = Arc::new(Counting::default());
    let mut options = Options::new();
    options.highlighter(highlighter.clone());
    if let Some(bytes) = budget {
        options.max_highlight_bytes(bytes);
    }
    let html = render_with(&parse_with(source, &options), &options);
    (html, highlighter.calls.load(Ordering::SeqCst))
}

#[test]
fn there_is_no_budget_by_default() {
    assert_eq!(Options::new().highlight_limit(), None);
    let (html, calls) = render("```py\nxxxxxxxxxx\n```\n", None);
    assert_eq!(
        html,
        "<pre><code class=\"language-py\"><b>xxxxxxxxxx</b></code></pre>\n"
    );
    assert_eq!(calls, 1);
}

#[test]
fn a_block_at_the_budget_is_highlighted() {
    // The code is the block's text with its final line ending: 5 bytes.
    let (html, calls) = render("```py\nabcd\n```\n", Some(5));
    assert_eq!(
        html,
        "<pre><code class=\"language-py\"><b>abcd</b></code></pre>\n"
    );
    assert_eq!(calls, 1);
}

#[test]
fn a_block_over_the_budget_is_plain_and_never_offered() {
    let (html, calls) = render("```py\nabcd<\n```\n\n```py\nok\n```\n", Some(5));
    assert_eq!(
        html,
        "<pre><code class=\"language-py\">abcd&lt;\n</code></pre>\n\
         <pre><code class=\"language-py\"><b>ok</b></code></pre>\n"
    );
    assert_eq!(calls, 1);
}

#[test]
fn the_budget_counts_utf8_bytes() {
    // "é" is two bytes, so "ééé\n" is 7 bytes.
    let (_, calls) = render("```py\nééé\n```\n", Some(6));
    assert_eq!(calls, 0);
    let (_, calls) = render("```py\nééé\n```\n", Some(7));
    assert_eq!(calls, 1);
}

#[test]
fn the_budget_survives_a_clone_and_shows_in_debug() {
    let mut options = Options::new();
    options.max_highlight_bytes(262_144);
    let cloned = options.clone();
    assert_eq!(cloned.highlight_limit(), Some(262_144));
    assert!(format!("{cloned:?}").contains("max_highlight_bytes: Some(262144)"));
}
