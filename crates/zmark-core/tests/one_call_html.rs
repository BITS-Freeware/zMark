//! The one-call HTML path (decision 0088): with no extensions,
//! `Session::to_html` renders each leaf block's inline content straight
//! from the scan instead of building its inline nodes. Its HTML must be
//! byte for byte what parsing and then rendering the tree gives, on
//! every input, under every option, and through one session reused
//! across documents.

use std::sync::Arc;
use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{CodeHighlighter, Options, RawHtml};
use zmark_core::parser::parse_with;

const SPEC: &str = include_str!("../../../spec/spec.txt");

fn spec_inputs() -> Vec<String> {
    zmark_spec_harness::parse(SPEC)
        .expect("the vendored spec parses")
        .into_iter()
        .map(|example| example.markdown)
        .collect()
}

/// The tree path's HTML for `src` under `options`.
fn tree_html(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

/// Asserts the one-call path gives the tree path's HTML for each input,
/// in order and then in reverse through the same session, so state one
/// document leaves behind cannot change the next one's output.
fn assert_same(inputs: &[String], options: &Options) {
    let expected: Vec<String> = inputs.iter().map(|src| tree_html(src, options)).collect();
    let mut session = Session::new();
    let forwards: Vec<usize> = (0..inputs.len()).collect();
    for index in forwards.iter().chain(forwards.iter().rev()) {
        let html = session
            .to_html(&inputs[*index], options)
            .expect("no input limit set");
        assert_eq!(html, expected[*index], "input {:?}", inputs[*index]);
    }
}

fn strings(inputs: &[&str]) -> Vec<String> {
    inputs.iter().map(|src| (*src).to_owned()).collect()
}

#[test]
fn every_spec_example_matches_under_every_raw_html_policy() {
    let inputs = spec_inputs();
    for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
        let mut options = Options::new();
        options.raw_html(policy);
        assert_same(&inputs, &options);
    }
    assert_same(&inputs, &Options::safe());
}

#[test]
fn every_spec_example_matches_with_the_reference_code_span_memo() {
    let mut options = Options::new();
    options.reference_code_span_memo(true);
    assert_same(&spec_inputs(), &options);
}

#[test]
fn every_spec_example_matches_with_a_highlighter() {
    struct Upper;
    impl CodeHighlighter for Upper {
        fn highlight(&self, code: &str, language: &str) -> Option<String> {
            (language == "rust").then(|| code.to_uppercase())
        }
    }
    let mut options = Options::new();
    options.highlighter(Arc::new(Upper));
    let mut inputs = spec_inputs();
    inputs.push("```rust\nfn main() {}\n```\n\n*after*\n".to_owned());
    assert_same(&inputs, &options);
}

#[test]
fn images_render_their_description_as_alt_text() {
    assert_same(
        &strings(&[
            "![a *b* **c** `d  e` <span>f</span> g\nh  \ni](/u \"t\")\n",
            "![a [b](/c) ![d](/e \"f\") g](/h)\n",
            "![![![deep](/a)](/b)](/c)\n",
            "![a\\*b &amp; &copy; \\\nc](/u)\n",
            "![](/empty)\n",
            "[![inside a link](/img)](/link)\n",
            "![*unclosed](/u) and *a ![b*](/c)\n",
            "![ref]\n\n[ref]: /u 'title'\n",
            "![a](javascript:alert(1)) ![b](data:image/png;base64,AA)\n",
        ]),
        &Options::new(),
    );
}

#[test]
fn every_inline_construct_matches() {
    assert_same(
        &strings(&[
            "plain text with trailing spaces   \n",
            "*em* **strong** ***both*** _a_ __b__ *a **b** c*\n",
            "a * b ** c _ d __ e\n",
            "`code` `` a`b `` `  ` ` lead and trail `\n",
            "line one\nline two  \nline three\\\nline four\n",
            "<a href=\"x\">raw</a> <!-- c --> <?pi?> <!DECL> <![CDATA[x]]>\n",
            "<https://example.com> <alice@example.com> <not a link>\n",
            "\\* \\_ \\` \\\\ \\[ \\] \\< \\! not\\escaped\n",
            "&amp; &copy; &#35; &#x22; &nosuchentity; &#0;\n",
            "[a](/u) [b](/u \"t\") [c](</u v>) [d](/u 't') [e]()\n",
            "[full][ref] [collapsed][] [shortcut] [missing]\n\n[ref]: /r\n[collapsed]: /c\n[shortcut]: /s \"S\"\n",
            "[a *b [c](/d) e*](/f)\n",
            "**x [a*b**c*](d)\n",
            "*a [b*](/c)\n",
            "[link with `code` and <b>html</b>](/u)\n",
            "a\u{0}b\n",
            "tab\tinside and trailing\t\n",
            "unicode \u{e9}\u{4e2d}\u{1f600} *\u{e9}*\n",
        ]),
        &Options::new(),
    );
}

#[test]
fn every_leaf_block_shape_matches() {
    assert_same(
        &strings(&[
            "# heading *one*\n\n## two ##\n\n###### six\n\n#\n\n# \n",
            "setext *one*\n===\n\nsetext two\n---\n",
            "- tight *a*\n- tight b\n\n1. loose\n\n2. list\n",
            "> quote *a*\nlazy *line*\n> - item\n>   continued\n",
            "> > nested\n> quote\n",
            "para\r\nwith CRLF\r\n\r\nand *more*\r\n",
            "para\rwith CR\r\rnext\r",
            "    indented code\n\n```\nfenced *code*\n```\n\n<div>\n*html block*\n</div>\n",
            "[only]: /a\n",
            "[def]: /a\n\n[def]\n\n> [def]\n\n- [def]\n",
            "  leading spaces\n  and more\n",
            "",
            "\n\n\n",
            "a\n\n\n\nb\n",
        ]),
        &Options::new(),
    );
}

#[test]
fn deep_inline_nesting_matches() {
    let depth = 5_000;
    assert_same(
        &[
            format!("{}a{}", "*".repeat(2 * depth), "*".repeat(2 * depth)),
            format!("{}a{}", "_".repeat(depth), "_".repeat(depth)),
            format!("{}a{}", "[".repeat(depth), "](/u)".repeat(depth)),
            format!("{}a{}", "![".repeat(depth), "](/u)".repeat(depth)),
            format!("{}a{}", "[![".repeat(depth), "](/u)](/v)".repeat(depth)),
            format!("{}a*{}", ">".repeat(depth), "a*".repeat(depth)),
        ],
        &Options::new(),
    );
}

#[test]
fn the_reference_budget_is_the_documents_on_both_paths() {
    let destination = "u".repeat(1_024);
    assert_same(
        &[
            format!("[a]: /{destination}\n\n{}\n", "[a] ".repeat(16_000)),
            format!(
                "[a]: /{destination} \"{}\"\n\n{}",
                "t".repeat(975),
                "[a]\n\n".repeat(200)
            ),
        ],
        &Options::new(),
    );
}

#[test]
fn the_nesting_limit_matches() {
    let mut options = Options::new();
    options.max_nesting(3);
    assert_same(
        &strings(&[
            "> > > > > *deep* quote\n",
            "- a\n  - b\n    - c\n      - d *e*\n",
        ]),
        &options,
    );
}

#[test]
fn a_session_alternates_between_paths() {
    // The same session takes documents with and without the one-call
    // path's conditions; neither leaves state the other reads.
    let mut gfm_like = Options::new();
    gfm_like.extension(Arc::new(NoOp));
    let plain = Options::new();
    let mut session = Session::new();
    for src in [
        "[x]\n\n[x]: /one\n",
        "*a* [x]\n",
        "[x]: /two\n\n[x] **b**\n",
    ] {
        for options in [&plain, &gfm_like, &plain] {
            let html = session.to_html(src, options).expect("no limit set");
            assert_eq!(html, tree_html(src, options), "{src:?}");
        }
    }
}

/// An extension that does nothing, so the options it is in are not
/// empty and take the tree path.
struct NoOp;

impl zmark_core::extension::Extension for NoOp {
    fn name(&self) -> &str {
        "no-op"
    }
}

#[test]
fn the_reference_code_span_memo_loses_the_later_spans() {
    // cmark 0.31.2's bug, kept as an option for the differential.
    let source = "a ```b `c` `d`\n";
    let mut options = Options::new();
    assert!(!options.uses_reference_code_span_memo());
    let html = zmark_core::to_html(source, &options).unwrap();
    assert_eq!(html, "<p>a ```b <code>c</code> <code>d</code></p>\n");
    options.reference_code_span_memo(true);
    assert!(options.uses_reference_code_span_memo());
    let html = zmark_core::to_html(source, &options).unwrap();
    assert_eq!(html, "<p>a ```b <code>c</code> `d`</p>\n");
}

/// Writes every `@` of the text as `(at)` in a pass after the parse,
/// in the leaf blocks listed for its mark, or in every block when
/// there is no list. It makes no links, so one-call HTML must put the
/// leaves it reads into the tree.
struct SpellsAt;

impl zmark_core::extension::Extension for SpellsAt {
    fn name(&self) -> &str {
        "spells-at"
    }

    fn text_marks(&self) -> &[u8] {
        b"@"
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
        let mut stack = match ctx.marked_leaves() {
            Some(leaves) => leaves.to_vec(),
            None => vec![ctx.root],
        };
        while let Some(id) = stack.pop() {
            if let zmark_core::node::Node::Text(text) = ctx.arena.kind(id) {
                if text.contains('@') {
                    let spelled = text.replace('@', "(at)");
                    ctx.arena
                        .set_kind(id, zmark_core::node::Node::Text(spelled.into()));
                }
            }
            stack.extend_from_slice(ctx.arena.children(id));
        }
    }
}

#[test]
fn a_mark_written_as_a_character_reference_takes_the_tree() {
    // A pass reads a leaf's text with its character references
    // decoded, so a mark written as one counts as a typed one does.
    // The leaf once rendered from the scan, because its source holds
    // no `@`, and one-call HTML alone left it as it was.
    let mut options = Options::new();
    options.extension(Arc::new(SpellsAt));
    let inputs = strings(&[
        "a@b\n",
        "a&#64;b\n",
        "a&#x40;b and c&commat;d and e&#0064;f\n",
        "- a&#64;b\n- plain &amp; &#35; &copy; text\n\n# c&#X40;d\n",
        "no reference: a&#64b, a&#6 4;b, a&commat b, a&;b, a&\n",
        "&\n\n&#\n\n&#x\n\n&#64\n\na&#64;b&",
    ]);
    assert_eq!(tree_html(&inputs[1], &options), "<p>a(at)b</p>\n");
    assert_same(&inputs, &options);
}
