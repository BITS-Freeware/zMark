//! Property tests: no input panics the parser, rendering is
//! deterministic, the emitted Markdown tags balance, every block span
//! lies inside the input, inline trees hold together, and the one-call
//! HTML path gives the tree path's HTML.

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use zmark_core::arena::NodeId;
use zmark_core::basic_html::render;
use zmark_core::node::Node;
use zmark_core::parser::{Document, parse_document};

/// Fixed proptest seed so the property battery is reproducible across
/// runs (CI, local, and mutation testing). Pinned in code because the
/// `proptest!` macro's default config uses an OS-random seed: with a
/// random seed, a mutant caught by one run's 512 random cases could be
/// missed by another run's, which made mutation-testing classifications
/// churn between runs (a "caught" mutant flipping to "missed" with no
/// code change). The deterministic batteries (spec, differential,
/// corpus) carry the real coverage; the seed only stabilizes the
/// property safety-net. See docs/decisions/0041.
const PROPTEST_SEED: u64 = 2026_1121;

/// Text made mostly of the bytes Markdown's inline and block syntax
/// turns on, so generated documents hold emphasis, links, images, code,
/// raw HTML, escapes, references and breaks far more often than
/// arbitrary strings do.
fn markdownish() -> impl Strategy<Value = String> {
    let pieces = prop_oneof![
        Just("*"),
        Just("_"),
        Just("**"),
        Just("`"),
        Just("``"),
        Just("["),
        Just("]"),
        Just("!["),
        Just("]("),
        Just(")"),
        Just("/u"),
        Just(" \"t\""),
        Just("<"),
        Just(">"),
        Just("<b>"),
        Just("</b>"),
        Just("<!--"),
        Just("-->"),
        Just("<https://example.com>"),
        Just("&amp;"),
        Just("&#35;"),
        Just("\\"),
        Just("\\*"),
        Just("\n"),
        Just("  \n"),
        Just("\n\n"),
        Just("# "),
        Just("> "),
        Just("- "),
        Just("1. "),
        Just("    "),
        Just("\t"),
        Just("```\n"),
        Just("[a]: /def\n"),
        Just("[a]"),
        Just("a"),
        Just("b c"),
        Just("\u{e9}"),
        Just("\u{0}"),
        Just("\r\n"),
        Just("===\n"),
        Just("---\n"),
    ];
    proptest::collection::vec(pieces, 0..64).prop_map(|pieces| pieces.concat())
}

/// Renders and returns the output, panicking on none.
fn parse_and_render(src: &str) -> String {
    render(&parse_document(src))
}

/// Whether the document carries raw HTML anywhere. The tag-balance
/// property skips such documents: raw HTML may be unbalanced by design
/// and its tags are indistinguishable from the renderer's own.
fn contains_raw_html(doc: &Document<'_>) -> bool {
    let mut stack: Vec<NodeId> = doc.arena.children(doc.root).to_vec();
    while let Some(id) = stack.pop() {
        match doc.arena.kind(id) {
            Node::InlineHtml(_) | Node::HtmlBlock(_) => return true,
            _ => stack.extend(doc.arena.children(id).iter().copied()),
        }
    }
    false
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    })]

    #[test]
    fn no_input_panics(src in any::<String>()) {
        let _ = parse_and_render(&src);
    }

    #[test]
    fn one_call_html_matches_parse_and_render(src in markdownish()) {
        // Decision 0088: with no extensions, a session's one-call HTML
        // renders inline content straight from the scan.
        let options = zmark_core::extension::Options::new();
        let mut session = zmark_core::Session::new();
        let html = session.to_html(&src, &options).expect("no limit set");
        prop_assert_eq!(html, parse_and_render(&src));
    }

    #[test]
    fn rendering_is_deterministic(src in any::<String>()) {
        let once = parse_and_render(&src);
        let twice = parse_and_render(&src);
        prop_assert_eq!(once, twice);
    }

    #[test]
    fn markdown_tags_balance(src in any::<String>()) {
        let doc = parse_document(&src);
        // Raw HTML may be unbalanced by design and its tags are
        // indistinguishable from the renderer's own, so documents that
        // carry any raw HTML are skipped. Everything else in the output
        // comes from the renderer: escaped text cannot produce angle
        // brackets.
        prop_assume!(!contains_raw_html(&doc));
        let out = render(&doc);
        for tag in [
            "p", "em", "strong", "li", "ul", "ol", "blockquote",
            "h1", "h2", "h3", "h4", "h5", "h6",
        ] {
            // Any of these tags may carry attributes on its opening tag
            // (ordered lists emit ` start="n"`), so openings are matched
            // by name and boundary, like anchors below.
            let pat = format!("<{tag}");
            let close = format!("</{tag}>");
            let opens = out
                .match_indices(&pat)
                .filter(|(i, _)| {
                    let rest = &out[*i + pat.len()..];
                    rest.starts_with('>')
                        || rest.starts_with([' ', '\t', '\n', '\r'])
                })
                .count();
            let closes = out.matches(&close).count();
            let message = format!("unbalanced <{tag}> in {out}");
            prop_assert_eq!(opens, closes, "{}", message);
        }
        // Anchors may carry attributes (autolinks and reference links),
        // so their opening tag is matched by name and boundary.
        let a_opens = out
            .match_indices("<a")
            .filter(|(i, _)| {
                let rest = &out[*i + 2..];
                rest.starts_with('>')
                    || rest.starts_with([' ', '\t', '\n', '\r'])
            })
            .count()
            + out.match_indices("<A").count();
        let a_closes = out.matches("</a>").count() + out.matches("</A>").count();
        let a_message = format!("unbalanced <a> in {out}");
        prop_assert_eq!(a_opens, a_closes, "{}", a_message);
    }

    #[test]
    fn spans_lie_inside_the_input(src in any::<String>()) {
        let doc = parse_document(&src);
        check_spans(&doc, doc.root, src.len());
    }

    #[test]
    fn inline_trees_hold_together(src in markdownish()) {
        // The inline phase makes each leaf's nodes in one walk
        // (decision 0090): every node knows its parent, a container's
        // span covers its content however delimiter runs interleave,
        // and the nodes under a leaf take ids in document order,
        // parent first.
        let doc = parse_document(&src);
        check_spans(&doc, doc.root, src.len());
        check_inline_trees(&doc, doc.root);
    }
}

/// Every child of `id`'s subtree records its parent, and under each
/// leaf block the inline nodes' ids rise in document order.
fn check_inline_trees(doc: &Document<'_>, id: NodeId) {
    for &child in doc.arena.children(id) {
        assert_eq!(doc.arena.parent(child), Some(id), "{child:?} under {id:?}");
    }
    if matches!(doc.arena.kind(id), Node::Paragraph | Node::Heading(_)) {
        let mut order = Vec::new();
        let mut stack: Vec<NodeId> = doc.arena.children(id).iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            order.push(node);
            stack.extend(doc.arena.children(node).iter().rev().copied());
        }
        assert!(
            order.windows(2).all(|pair| pair[0] < pair[1]),
            "inline ids out of document order: {order:?}"
        );
    }
    for &child in doc.arena.children(id) {
        check_inline_trees(doc, child);
    }
}

/// The input the property suite once shrank to: an autolink whose anchor
/// carries attributes, which the balance check's literal `<a>` pattern
/// used to miss.
#[test]
fn autolink_anchor_tags_balance() {
    let out = parse_and_render("<AA:>");
    assert_eq!(out, "<p><a href=\"AA:\">AA:</a></p>\n");
}

/// The renderer emits ` start="n"` on ordered lists whose first number
/// is not 1. The tag-balance property once counted only literal `<ol>`
/// openings and failed on pristine output for such lists; openings are
/// now matched by name and boundary.
#[test]
fn ordered_list_start_attribute_renders() {
    assert_eq!(
        parse_and_render("2."),
        "<ol start=\"2\">\n<li></li>\n</ol>\n"
    );
    assert_eq!(parse_and_render("1. x"), "<ol>\n<li>x</li>\n</ol>\n");
}

/// Every node's span lies inside the input, and every non-empty child
/// span lies inside its parent's span. Inline nodes currently carry
/// empty spans (decision 0008), which count as "no span recorded".
fn check_spans(doc: &Document<'_>, id: NodeId, len: usize) {
    let span = doc.arena.span(id);
    assert!(span.start <= span.end);
    assert!(span.end <= len, "span {span:?} outside input of {len}");
    for child in doc.arena.children(id) {
        let child_span = doc.arena.span(*child);
        assert!(child_span.start <= child_span.end);
        assert!(child_span.end <= len);
        let empty = child_span.start == 0 && child_span.end == 0;
        if !empty {
            assert!(
                child_span.start >= span.start && child_span.end <= span.end,
                "child span {child_span:?} outside parent span {span:?}"
            );
        }
        check_spans(doc, *child, len);
    }
}
