//! The raw HTML policy, the input limits and the safe preset
//! (decision 0054).
//!
//! The `escape` and `omit` spec files hold every specification example
//! with raw HTML, with the expected output from comrak (both policies)
//! and from cmark's safe mode (`omit`). The other specification
//! examples must render exactly as the specification says under every
//! policy, and no raw tag may reach the output under `escape` or
//! `omit`, whatever the input.

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use zmark_core::basic_html::{RAW_HTML_OMITTED, render_with};
use zmark_core::extension::{Options, RawHtml, SAFE_MAX_NESTING};
use zmark_core::parser::{check_input, parse_with, try_parse_with};
use zmark_spec_harness::{parse, run};

const SPEC: &str = include_str!("../../../spec/spec.txt");
const ESCAPE_SPEC: &str = include_str!("../../../spec/raw_html/escape.md");
const OMIT_SPEC: &str = include_str!("../../../spec/raw_html/omit.md");

/// The same fixed seed the other property batteries use (decision
/// 0041), so a failure reproduces.
const PROPTEST_SEED: u64 = 2026_1121;

fn with_policy(policy: RawHtml) -> Options {
    let mut options = Options::new();
    options.raw_html(policy);
    options
}

fn render(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

/// Whether two renders agree, ignoring one trailing newline the way
/// the spec harness does.
fn same(actual: &str, expected: &str) -> bool {
    actual.strip_suffix('\n').unwrap_or(actual) == expected.strip_suffix('\n').unwrap_or(expected)
}

fn run_spec(name: &str, spec: &str, options: &Options) -> usize {
    let examples = parse(spec).unwrap_or_else(|error| panic!("{name} spec must parse: {error}"));
    let mut render = |example: &zmark_spec_harness::Example| render(&example.markdown, options);
    let report = run(&examples, &mut render);
    assert_eq!(
        report.failed(),
        0,
        "{name} spec has failing examples:\n{report}"
    );
    examples.len()
}

#[test]
fn escape_spec() {
    let count = run_spec("escape", ESCAPE_SPEC, &with_policy(RawHtml::Escape));
    assert_eq!(count, 72, "the escape spec holds every raw HTML example");
}

#[test]
fn omit_spec() {
    let count = run_spec("omit", OMIT_SPEC, &with_policy(RawHtml::Omit));
    assert_eq!(count, 72, "the omit spec holds every raw HTML example");
}

/// The policies change exactly the examples their spec files hold:
/// every other specification example renders as the specification says.
#[test]
fn every_other_spec_example_is_unchanged() {
    let spec = parse(SPEC).expect("the specification parses");
    for (policy, file) in [(RawHtml::Escape, ESCAPE_SPEC), (RawHtml::Omit, OMIT_SPEC)] {
        let listed: Vec<String> = parse(file)
            .expect("the policy spec parses")
            .into_iter()
            .map(|example| example.markdown)
            .collect();
        let options = with_policy(policy);
        let mut changed = 0;
        for example in &spec {
            let html = render(&example.markdown, &options);
            if same(&html, &example.html) {
                continue;
            }
            changed += 1;
            assert!(
                listed.contains(&example.markdown),
                "{} changes specification example {} but its spec file does not list it",
                policy.name(),
                example.number
            );
        }
        assert_eq!(
            changed,
            listed.len(),
            "{} changes every listed example",
            policy.name()
        );
    }
}

#[test]
fn allow_is_the_default_and_passes_raw_html_through() {
    assert_eq!(Options::new().raw_html_policy(), RawHtml::Allow);
    let src = "<div>\n*x*\n</div>\n\na <b>c</b>\n";
    assert_eq!(
        render(src, &Options::new()),
        render(src, &with_policy(RawHtml::Allow))
    );
    assert_eq!(
        render(src, &Options::new()),
        "<div>\n*x*\n</div>\n<p>a <b>c</b></p>\n"
    );
}

#[test]
fn escape_and_omit_render_blocks_and_inline_html() {
    let src = "<div>\n*x*\n</div>\n\na <b>c</b> <!-- n -->\n";
    assert_eq!(
        render(src, &with_policy(RawHtml::Escape)),
        "&lt;div&gt;\n*x*\n&lt;/div&gt;\n<p>a &lt;b&gt;c&lt;/b&gt; &lt;!-- n --&gt;</p>\n"
    );
    assert_eq!(
        render(src, &with_policy(RawHtml::Omit)),
        "<!-- raw HTML omitted -->\n<p>a <!-- raw HTML omitted -->c<!-- raw HTML omitted --> <!-- raw HTML omitted --></p>\n"
    );
}

#[test]
fn policies_have_names() {
    for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
        assert_eq!(RawHtml::from_name(policy.name()), Some(policy));
    }
    assert_eq!(RawHtml::from_name("Allow"), None);
    assert_eq!(RawHtml::from_name(""), None);
}

#[test]
fn the_safe_preset_omits_raw_html_and_limits_nesting() {
    let safe = Options::safe();
    assert_eq!(safe.raw_html_policy(), RawHtml::Omit);
    assert_eq!(safe.nesting_limit(), Some(SAFE_MAX_NESTING));
    assert_eq!(safe.input_limit(), None);
    assert!(safe.is_empty(), "the preset registers no extension");
    let deep = format!("{} x\n", ">".repeat(SAFE_MAX_NESTING + 1));
    let html = render(&deep, &safe);
    assert_eq!(html.matches("<blockquote>").count(), SAFE_MAX_NESTING);
    assert!(html.contains("<p>&gt; x</p>"), "{html}");
}

// ---------------------------------------------------------------------------
// The nesting limit.
// ---------------------------------------------------------------------------

fn nesting(depth: usize) -> Options {
    let mut options = Options::new();
    options.max_nesting(depth);
    options
}

#[test]
fn a_block_quote_past_the_limit_stays_text() {
    assert_eq!(
        render(">>> x\n", &nesting(2)),
        "<blockquote>\n<blockquote>\n<p>&gt; x</p>\n</blockquote>\n</blockquote>\n"
    );
    assert_eq!(render("> x\n", &nesting(0)), "<p>&gt; x</p>\n");
}

#[test]
fn a_list_item_past_the_limit_stays_text() {
    assert_eq!(render("- x\n", &nesting(0)), "<p>- x</p>\n");
    assert_eq!(
        render("- a\n  - b\n    - c\n", &nesting(2)),
        "<ul>\n<li>a\n<ul>\n<li>b\n- c</li>\n</ul>\n</li>\n</ul>\n"
    );
}

#[test]
fn block_quotes_and_items_count_together() {
    assert_eq!(
        render("> - > x\n", &nesting(2)),
        "<blockquote>\n<ul>\n<li>&gt; x</li>\n</ul>\n</blockquote>\n"
    );
}

#[test]
fn a_marker_past_the_limit_continues_the_paragraph() {
    assert_eq!(
        render("> a\n>> b\n", &nesting(1)),
        "<blockquote>\n<p>a\n&gt; b</p>\n</blockquote>\n"
    );
}

#[test]
fn leaf_blocks_still_open_at_the_limit() {
    assert_eq!(
        render("> # h\n> ---\n>     code\n", &nesting(1)),
        "<blockquote>\n<h1>h</h1>\n<hr />\n<pre><code>code\n</code></pre>\n</blockquote>\n"
    );
}

#[test]
fn a_limit_the_document_stays_within_changes_nothing() {
    let spec = parse(SPEC).expect("the specification parses");
    // No specification example nests deeper than this.
    let options = nesting(8);
    for example in &spec {
        assert!(
            same(&render(&example.markdown, &options), &example.html),
            "specification example {} changed under a nesting limit of 8",
            example.number
        );
    }
}

#[test]
fn no_limit_is_the_default() {
    assert_eq!(Options::new().nesting_limit(), None);
    let deep = format!("{} x\n", ">".repeat(500));
    assert_eq!(
        render(&deep, &Options::new())
            .matches("<blockquote>")
            .count(),
        500
    );
}

// ---------------------------------------------------------------------------
// The input size limit.
// ---------------------------------------------------------------------------

#[test]
fn the_checked_parse_refuses_input_over_the_limit() {
    let mut options = Options::new();
    options.max_input_bytes(4);
    assert!(try_parse_with("abcd", &options).is_ok());
    let Err(too_large) = try_parse_with("abcde", &options) else {
        panic!("the parse must refuse the source");
    };
    assert_eq!((too_large.len, too_large.limit), (5, 4));
    assert_eq!(check_input("", &options), Ok(()));
    // The limit counts bytes, not characters.
    assert!(check_input("\u{e9}\u{e9}\u{e9}", &options).is_err());
    assert_eq!(
        too_large.to_string(),
        "the input is 5 bytes, over the limit of 4 bytes"
    );
}

#[test]
fn without_a_limit_every_input_is_accepted() {
    assert_eq!(Options::new().input_limit(), None);
    assert!(try_parse_with(&"x".repeat(1 << 16), &Options::new()).is_ok());
}

#[test]
fn the_unchecked_parse_ignores_the_size_limit() {
    let mut options = Options::new();
    options.max_input_bytes(1);
    assert_eq!(render("abc\n", &options), "<p>abc</p>\n");
}

// ---------------------------------------------------------------------------
// No raw tag reaches the output under escape or omit.
// ---------------------------------------------------------------------------

/// A vocabulary heavy in raw HTML of every kind, mixed with the block
/// and inline syntax that surrounds it.
const TOKENS: &[&str] = &[
    "<div>",
    "</div>",
    "<b>",
    "</b>",
    "<script>",
    "</script>",
    "<pre>",
    "<style>",
    "<textarea>",
    "<!--",
    "-->",
    "<?php",
    "?>",
    "<!DOCTYPE html>",
    "<![CDATA[",
    "]]>",
    "<a href=\"x\">",
    "<img src=x onerror=y>",
    "<x-y z='1'/>",
    "</X>",
    "<",
    ">",
    "\n",
    "\n\n",
    "> ",
    "- ",
    "1. ",
    "    ",
    "```",
    "`",
    "*",
    "_",
    "[x](y)",
    "[x]",
    "[x]: /u",
    "<http://a.b>",
    "<a@b.c>",
    "text",
    "&",
    "&amp;",
    "\"",
    "'",
    "\\",
    " ",
    "\t",
    "# ",
    "---",
];

/// The tag starts the renderer itself writes, after the `<`.
const RENDERER_TAGS: &[&str] = &[
    "p>",
    "/p>",
    "em>",
    "/em>",
    "strong>",
    "/strong>",
    "a href=\"",
    "/a>",
    "img src=\"",
    "code>",
    "code class=\"",
    "/code>",
    "pre>",
    "/pre>",
    "blockquote>",
    "/blockquote>",
    "ul>",
    "/ul>",
    "ol>",
    "ol start=\"",
    "/ol>",
    "li>",
    "/li>",
    "h1>",
    "/h1>",
    "h2>",
    "/h2>",
    "h3>",
    "/h3>",
    "h4>",
    "/h4>",
    "h5>",
    "/h5>",
    "h6>",
    "/h6>",
    "hr />",
    "br />",
];

fn documents() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(TOKENS), 0..48).prop_map(|tokens| tokens.concat())
}

/// Documents from the vocabulary's tokens without raw HTML, whose
/// output tags all come from the renderer.
fn documents_without_html() -> impl Strategy<Value = String> {
    let tokens: Vec<&'static str> = TOKENS
        .iter()
        .copied()
        .filter(|token| !token.contains('<'))
        .collect();
    prop::collection::vec(prop::sample::select(tokens), 0..48).prop_map(|tokens| tokens.concat())
}

/// Checks that every `<` in `html` starts one of the renderer's own
/// tags, or the omitted marker when `marker` allows it.
fn only_renderer_tags(html: &str, marker: bool) -> Result<(), String> {
    for (at, _) in html.match_indices('<') {
        let rest = &html[at + 1..];
        let ours = RENDERER_TAGS.iter().any(|tag| rest.starts_with(tag))
            || (marker && html[at..].starts_with(RAW_HTML_OMITTED));
        if !ours {
            return Err(format!("a raw tag at byte {at} in {html:?}"));
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 1024,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    })]

    #[test]
    fn escape_lets_no_raw_tag_through(src in documents()) {
        let html = render(&src, &with_policy(RawHtml::Escape));
        prop_assert!(only_renderer_tags(&html, false).is_ok(), "{:?}", only_renderer_tags(&html, false));
    }

    #[test]
    fn omit_lets_no_raw_tag_through(src in documents()) {
        let html = render(&src, &with_policy(RawHtml::Omit));
        prop_assert!(only_renderer_tags(&html, true).is_ok(), "{:?}", only_renderer_tags(&html, true));
    }

    #[test]
    fn a_nesting_limit_bounds_the_depth(src in documents_without_html(), limit in 0usize..4) {
        let html = render(&src, &nesting(limit));
        let mut depth = 0usize;
        let mut deepest = 0usize;
        for (at, _) in html.match_indices('<') {
            let rest = &html[at + 1..];
            if rest.starts_with("blockquote>") || rest.starts_with("li>") {
                depth += 1;
                deepest = deepest.max(depth);
            } else if rest.starts_with("/blockquote>") || rest.starts_with("/li>") {
                depth = depth.saturating_sub(1);
            }
        }
        prop_assert!(deepest <= limit, "depth {} over the limit {} in {:?}", deepest, limit, html);
    }
}
