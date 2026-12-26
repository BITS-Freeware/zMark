//! Regression tests for GFM, heading identifiers, and footnotes in `zmark-ext`:
//! - UTF-8 scalar width and initial multibyte host char in `check_domain`
//!   across BOTH `autolink.rs` and `native_gfm.rs`.
//! - GFM strikethrough `strike_bottom` 4-slot parity (`~a *b a~~c~~ d~~ e*`).
//! - GFM + `CodeHighlighter` + `>100 KiB` reference budget overflow.
//! - `heading_identifiers` inside extension containers + explicit built-in
//!   `math`/`wiki_link` text extraction without scraping unknown host attrs.
//! - `footnotes::inline_bracket` rejecting whitespace/forbidden label bytes
//!   both raw and entity-decoded.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    AttrValue, CodeHighlighter, Extension, InlineTriggerCtx, KindDecl, Name, Options,
};
use zmark_core::parser::parse_with;
use zmark_core::{Session, to_html};
use zmark_ext::{by_name, deflists, footnotes, heading_identifiers, math, wiki_links};

fn gfm_options() -> Options {
    let mut options = Options::new();
    for ext in by_name("gfm").expect("gfm preset") {
        options.extension(ext);
    }
    options
}

#[test]
fn utf8_domain_scanning_parity_across_all_paths() {
    let options = gfm_options();
    let cases = [
        // Underscore in second-to-last label after multibyte scalar -> MUST NOT link.
        ("www.é_a.com\n", false),
        ("https://é_a.com\n", false),
        // Underscore in third-to-last label before multibyte label -> MUST link.
        ("www.a_b.é.com\n", true),
        ("http://a_b.é.com/p\n", true),
        // Multibyte first host label without underscore -> MUST link.
        ("https://é.example.com\n", true),
    ];

    let mut session = Session::new();
    for (src, should_link) in cases {
        let tree_html = render_with(&parse_with(src, &options), &options);
        let one_call_html = to_html(src, &options).unwrap();
        let session_html = session.to_html(src, &options).unwrap().to_owned();

        assert_eq!(
            one_call_html, tree_html,
            "to_html diverged from tree on {src:?}"
        );
        assert_eq!(
            session_html, tree_html,
            "Session::to_html diverged from tree on {src:?}"
        );
        assert_eq!(
            tree_html.contains("<a href="),
            should_link,
            "unexpected link decision on {src:?}: got {tree_html:?}"
        );
    }
}

#[test]
fn strikethrough_closer_can_open_bottom_parity() {
    let options = gfm_options();
    let src = "~a *b a~~c~~ d~~ e*\n";
    let tree_html = render_with(&parse_with(src, &options), &options);
    let one_call_html = to_html(src, &options).unwrap();
    let mut session = Session::new();
    let session_html = session.to_html(src, &options).unwrap().to_owned();

    assert_eq!(one_call_html, tree_html);
    assert_eq!(session_html, tree_html);
    // `d~~` (can_open=false) must see `~a` past `a~~c` (can_open=true), so
    // `insert_extension(~a, d~~)` clears `*b` and `e*` stays literal.
    assert_eq!(tree_html, "<p>~a *b a<del>c</del> d~~ e*</p>\n");
}

struct CountingHl {
    calls: Arc<AtomicUsize>,
}

impl CodeHighlighter for CountingHl {
    fn highlight(&self, _code: &str, lang: &str) -> Option<String> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        Some(format!("<span class=\"{lang}\" data-n=\"{n}\">hi</span>"))
    }
}

#[test]
fn gfm_with_tasklist_and_highlighter_invokes_once_on_ref_overflow() {
    let mut src = String::new();
    src.push_str("[r]: /");
    for _ in 0..10_000 {
        src.push('x');
    }
    src.push_str("\n\n- [x] task\n\n```js\n1+1\n```\n\n");
    for _ in 0..15 {
        src.push_str("[r] ");
    }
    src.push('\n');

    let calls = Arc::new(AtomicUsize::new(0));
    let mut options = gfm_options();
    options.highlighter(Arc::new(CountingHl {
        calls: Arc::clone(&calls),
    }));

    let one_call = to_html(&src, &options).unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "highlighter ran more than once"
    );

    calls.store(0, Ordering::SeqCst);
    let mut session = Session::new();
    let sess = session.to_html(&src, &options).unwrap().to_owned();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "session highlighter ran more than once"
    );

    calls.store(0, Ordering::SeqCst);
    let tree = render_with(&parse_with(&src, &options), &options);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(one_call, tree);
    assert_eq!(sess, tree);
}

/// Custom unknown extension emitting a childless inline node with `"value"` and
/// `"children"` attributes; `heading_identifiers` must NOT scrape them.
struct UnknownInlineExt;

impl Extension for UnknownInlineExt {
    fn name(&self) -> &str {
        "unknown_inline"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "third_party_badge".to_owned(),
            container: false,
            inline_text: false,
            attrs: vec!["value".to_owned(), "children".to_owned()],
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"@"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        if ctx.rest_of_line().starts_with(b"@badge") {
            ctx.emit_node(
                6,
                Name::from_static("third_party_badge"),
                vec![
                    (
                        Name::from_static("value"),
                        AttrValue::Str("secret-val".to_owned()),
                    ),
                    (
                        Name::from_static("children"),
                        AttrValue::Str("secret-kids".to_owned()),
                    ),
                ],
            );
        }
    }
}

#[test]
fn heading_identifiers_in_ext_containers_and_builtin_math_wiki() {
    let mut options = Options::new();
    options.extension(footnotes());
    options.extension(deflists());
    options.extension(math());
    options.extension(wiki_links());
    options.extension(Arc::new(UnknownInlineExt));
    options.extension(heading_identifiers());

    // Headings inside footnote_definition and description_details.
    let src = "\
Ref[^1]

[^1]:
    ## Note Heading

Term
: ### Def Heading

# $E=mc^2$

# [[Page|Label]]

# Hello @badge
";
    let html = render_with(&parse_with(src, &options), &options);
    assert!(
        html.contains("<h2 id=\"note-heading\">"),
        "heading inside footnote_definition missing id: {html}"
    );
    assert!(
        html.contains("<h3 id=\"def-heading\">"),
        "heading inside description_details missing id: {html}"
    );
    assert!(
        html.contains("<h1 id=\"emc2\">"),
        "math heading missing slug: {html}"
    );
    assert!(
        html.contains("<h1 id=\"label\">"),
        "wiki_link heading missing slug: {html}"
    );
    assert!(
        html.contains("<h1 id=\"hello\">"),
        "unknown third-party extension attrs leaked into slug: {html}"
    );
}

#[test]
fn footnotes_reject_whitespace_labels_raw_and_entity() {
    let mut options = Options::new();
    options.extension(footnotes());

    // Definitions with raw OR single-level entity-decoded forbidden whitespace
    // must NOT be claimed as footnote definitions. Assert the complete problem
    // list explicitly (no substring filter).
    for (src, expected_html, expected_problems) in [
        (
            "[^foo bar]: body text\n",
            "<p>[^foo bar]: body text</p>\n",
            vec!["no link reference definition for '^foo bar'"],
        ),
        (
            "[^foo&#32;bar]: body text\n",
            "<p>[^foo bar]: body text</p>\n",
            vec!["no link reference definition for '^foo&#32;bar'"],
        ),
        (
            "[^foo&#x20;bar]: body text\n",
            "<p>[^foo bar]: body text</p>\n",
            vec!["no link reference definition for '^foo&#x20;bar'"],
        ),
        (
            "[^foo&Tab;bar]: body text\n",
            "<p>[^foo\tbar]: body text</p>\n",
            vec!["no link reference definition for '^foo&Tab;bar'"],
        ),
    ] {
        let doc = parse_with(src, &options);
        let html = render_with(&doc, &options);
        assert_eq!(html, expected_html, "wrong HTML for def {src:?}");
        let msgs: Vec<&str> = doc.problems.iter().map(|p| p.message.as_str()).collect();
        assert_eq!(
            msgs, expected_problems,
            "unexpected full problem list for def {src:?}"
        );
    }

    // Nested entity (`&amp;#32;`): decoded ONCE to literal `&#32;` (no
    // forbidden whitespace) on BOTH definition and reference, so neither is
    // rejected as whitespace — the reference is claimed as a `footnote_reference`
    // (NOT rejected as a broken link), reporting the footnote-specific missing
    // definition diagnostic per footnotes spec example 68 (where definition
    // labels stay raw).
    let nested_src = "[^foo&amp;#32;bar]: body text\n\n[^foo&amp;#32;bar]\n";
    let nested_doc = parse_with(nested_src, &options);
    let nested_html = render_with(&nested_doc, &options);
    let nested_msgs: Vec<&str> = nested_doc
        .problems
        .iter()
        .map(|p| p.message.as_str())
        .collect();
    assert_eq!(
        nested_msgs,
        vec!["no footnote definition for footnote reference '[^foo&#32;bar]'"],
        "nested-entity footnote ref must be claimed once-decoded, not double-decoded"
    );
    assert_eq!(nested_html, "<p>[^foo&amp;#32;bar]</p>\n");

    // Single-level decoded ref (`&amp;` -> `&`) resolves cleanly against raw `&` def.
    let amp_doc = parse_with("[^foo&bar]: body text\n\n[^foo&amp;bar]\n", &options);
    assert!(amp_doc.problems.is_empty());
    assert!(render_with(&amp_doc, &options).contains("class=\"footnote-ref\""));

    // References with raw or decoded whitespace must not be claimed as
    // footnote references; full problem list is asserted explicitly (ordinary
    // broken shortcut-reference diagnostics remain intact).
    for (src, expected_html, expected_problem) in [
        (
            "[^foo *bar*]\n",
            "<p>[^foo <em>bar</em>]</p>\n",
            "no link reference definition for '^foo *bar*'",
        ),
        (
            "[^foo&#32;bar]\n",
            "<p>[^foo bar]</p>\n",
            "no link reference definition for '^foo&#32;bar'",
        ),
        (
            "[^foo\tbar]\n",
            "<p>[^foo\tbar]</p>\n",
            "no link reference definition for '^foo\tbar'",
        ),
        (
            "[missing]\n",
            "<p>[missing]</p>\n",
            "no link reference definition for 'missing'",
        ),
    ] {
        let doc = parse_with(src, &options);
        let html = render_with(&doc, &options);
        assert_eq!(html, expected_html, "wrong HTML for ref {src:?}");
        let msgs: Vec<&str> = doc.problems.iter().map(|p| p.message.as_str()).collect();
        assert_eq!(
            msgs,
            vec![expected_problem],
            "unexpected full problem list for {src:?}"
        );
    }
}
