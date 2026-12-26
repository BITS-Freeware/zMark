//! Parity, activation, and edge-case tests for the arena-free one-call
//! block-tape pipeline (`stage1`, decision 0100).
//!
//! Every test verifies byte-for-byte HTML equivalence against
//! `parse_with` + `render_with` across all three L1d tile sizes (`4 KiB`,
//! `8 KiB`, `16 KiB`), plus activation counter assertions proving the
//! `stage1` tape path actually executed when eligible and stayed inactive
//! when ineligible.

#![cfg(all(feature = "stage1", not(target_family = "wasm")))]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{CodeHighlighter, Extension, Options, RawHtml};
use zmark_core::parser::parse_with;
use zmark_core::stage1::TileSize;

const CORE_SPEC: &str = include_str!("../../../spec/spec.txt");

fn tree_html(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

#[test]
fn activation_counter_proves_stage1_runs_only_when_eligible() {
    struct NoopExt;
    impl Extension for NoopExt {
        fn name(&self) -> &str {
            "noop-stage1-test"
        }
        fn inline_from_scan(&self) -> bool {
            true
        }
    }

    struct CountingHighlighter(Arc<AtomicUsize>);
    impl CodeHighlighter for CountingHighlighter {
        fn highlight(&self, code: &str, _lang: &str) -> Option<String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Some(format!("<span class=\"hl\">{code}</span>"))
        }
    }

    let mut session = Session::new();
    let plain = Options::new();

    // Plain CommonMark activates stage1 on both Session::to_html and to_html.
    let before = session.stage1_call_count();
    let html = session.to_html("Hello *world*!\n", &plain).expect("ok");
    assert_eq!(html, tree_html("Hello *world*!\n", &plain));
    assert_eq!(session.stage1_call_count(), before + 1);

    let html = zmark_core::to_html("Second doc\n", &plain).expect("ok");
    assert_eq!(html, tree_html("Second doc\n", &plain));

    // Plain CommonMark with CodeHighlighter activates stage1 and invokes the
    // highlighter strictly once per fenced block.
    let calls = Arc::new(AtomicUsize::new(0));
    let mut highlighted = Options::new();
    highlighted.highlighter(Arc::new(CountingHighlighter(Arc::clone(&calls))));
    let doc = "```rust\nlet x = 1;\n```\n\nplain paragraph\n";
    let before = session.stage1_call_count();
    let html = session.to_html(doc, &highlighted).expect("ok").to_owned();
    assert_eq!(session.stage1_call_count(), before + 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(html, tree_html(doc, &highlighted));

    // reference_code_span_memo(true) bypasses stage1.
    let mut memo = Options::new();
    memo.reference_code_span_memo(true);
    let before = session.stage1_call_count();
    let html = session.to_html("`a` ``b``\n", &memo).expect("ok");
    assert_eq!(html, tree_html("`a` ``b``\n", &memo));
    assert_eq!(session.stage1_call_count(), before);

    // Custom extensions bypass stage1.
    let mut custom = Options::new();
    custom.extension(Arc::new(NoopExt));
    let before = session.stage1_call_count();
    let html = session.to_html("hello\n", &custom).expect("ok");
    assert_eq!(html, tree_html("hello\n", &custom));
    assert_eq!(session.stage1_call_count(), before);

    // Canonical GFM activates BOTH stage1 and native_gfm when native-gfm is enabled.
    #[cfg(feature = "native-gfm")]
    {
        #[allow(unused_mut)]
        let mut gfm = Options::new();
        gfm.extension(zmark_core::native_gfm::tables())
            .extension(zmark_core::native_gfm::strikethrough())
            .extension(zmark_core::native_gfm::autolink())
            .extension(zmark_core::native_gfm::tasklist())
            .extension(zmark_core::native_gfm::tagfilter());
        let sample = "| a | b |\n| - | - |\n| ~~x~~ | alice@example.com |\n\n- [x] done\n";
        let s_before = session.stage1_call_count();
        let g_before = session.native_gfm_call_count();
        let html = session.to_html(sample, &gfm).expect("ok");
        assert_eq!(html, tree_html(sample, &gfm));
        assert_eq!(session.stage1_call_count(), s_before + 1);
        assert_eq!(session.native_gfm_call_count(), g_before + 1);
    }
}

#[test]
fn all_652_commonmark_spec_examples_match_across_policies_and_tile_sizes() {
    let examples = zmark_spec_harness::parse(CORE_SPEC).expect("spec parses");
    assert_eq!(
        examples.len(),
        652,
        "expected 652 CommonMark 0.31.2 examples"
    );

    let mut session = Session::new();
    for tile in [TileSize::Tile4K, TileSize::Tile8K, TileSize::Tile16K] {
        session.set_tile_size(tile);
        for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
            let mut options = Options::new();
            options.raw_html(policy);
            let before = session.stage1_call_count();
            for ex in &examples {
                let expected = tree_html(&ex.markdown, &options);
                let got = session.to_html(&ex.markdown, &options).expect("no limit");
                assert_eq!(
                    got, expected,
                    "example {} failed under {policy:?} / {tile:?}: {:?}",
                    ex.number, ex.markdown
                );
            }
            // Reverse pass through the same session to test zero cross-doc leakage.
            for ex in examples.iter().rev() {
                let expected = tree_html(&ex.markdown, &options);
                let got = session.to_html(&ex.markdown, &options).expect("no limit");
                assert_eq!(
                    got, expected,
                    "reverse example {} failed under {policy:?} / {tile:?}",
                    ex.number
                );
            }
            assert_eq!(session.stage1_call_count(), before + examples.len() * 2);
        }
    }
}

#[test]
fn whole_spec_and_corpus_40_match_across_tile_sizes() {
    let corpus_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/corpus");
    let mut docs: Vec<(String, String)> = std::fs::read_dir(&corpus_dir)
        .expect("read bench/corpus")
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&p).expect("read corpus file");
            (name, text)
        })
        .collect();
    docs.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(docs.len(), 40, "expected 40 corpus documents");
    docs.push(("spec.txt".to_owned(), CORE_SPEC.to_owned()));

    let mut session = Session::new();
    let plain = Options::new();
    for tile in [TileSize::Tile4K, TileSize::Tile8K, TileSize::Tile16K] {
        session.set_tile_size(tile);
        for (name, text) in &docs {
            let expected = tree_html(text, &plain);
            let got = session.to_html(text, &plain).expect("no limit");
            assert_eq!(got, expected, "CM mismatch on {name} under {tile:?}");
        }
        #[cfg(feature = "native-gfm")]
        {
            #[allow(unused_mut)]
            let mut gfm = Options::new();
            gfm.extension(zmark_core::native_gfm::tables())
                .extension(zmark_core::native_gfm::strikethrough())
                .extension(zmark_core::native_gfm::autolink())
                .extension(zmark_core::native_gfm::tasklist())
                .extension(zmark_core::native_gfm::tagfilter());
            for (name, text) in &docs {
                let expected = tree_html(text, &gfm);
                let got = session.to_html(text, &gfm).expect("no limit");
                assert_eq!(got, expected, "GFM mismatch on {name} under {tile:?}");
            }
        }
    }
}

#[test]
fn whitespace_underscore_and_boundary_edge_cases_match_byte_for_byte() {
    let mut cases: Vec<String> = vec![
        // \x0B (VT) and \x0C (FF) trailing whitespace trimming.
        "foo\x0B\n".into(),
        "foo \x0B\n".into(),
        "foo\x0C   \n".into(),
        "foo\n\x0B\n".into(),
        "foo\n\x0C\n".into(),
        "foo\nbar\x0B\n".into(),
        "# heading\x0B\n".into(),
        "# heading \x0C\n".into(),
        "setext\x0B\n===\n".into(),
        // Internal trailing spaces, hard breaks, and continuation indent.
        "foo  \nbar\n".into(),
        "foo \nbar\n".into(),
        "foo\t\nbar\n".into(),
        "foo\n   bar\n".into(),
        "foo  \n   bar\n".into(),
        "foo\\\nbar\n".into(),
        "foo\n# heading\n".into(),
        // Intraword underscore safety vs emphasis.
        "a_b\n".into(),
        "mod_0_1 and region_2_3\n".into(),
        "a__b\n".into(),
        "_a_\n".into(),
        "(_a_)\n".into(),
        "a_ _b\n".into(),
        "a_b_c_d\n".into(),
        "1_2_3\n".into(),
        "caf\u{e9}_\u{e9}\n".into(),
        "a_b_\n".into(),
        "_a_b\n".into(),
        // All 4 HTML Block Kind-1 closers (mixed case) + Kinds 2..7.
        "<pre>\n*not em*\n</pre>\n\nafter\n".into(),
        "<script>\n*not em*\n</script>\n\nafter\n".into(),
        "<style>\n*not em*\n</style>\n\nafter\n".into(),
        "<textarea>\n*not em*\n</textarea>\n\nafter\n".into(),
        "<TEXTAREA>\n*not em*\n</TeXtArEa>\n\nafter\n".into(),
        "<textarea>inline close</textarea>\n*em*\n".into(),
        "<!-- comment\n*not em*\n-->\n*em*\n".into(),
        "<?pi\n*not em*\n?>\n*em*\n".into(),
        "<!DOCTYPE\nhtml>\n*em*\n".into(),
        "<![CDATA[\n*not em*\n]]>\n*em*\n".into(),
        "<div>\n*not em*\n</div>\n\n*em*\n".into(),
        "<custom-tag>\n*not em*\n\n*em*\n".into(),
        // Blockquotes inside tight lists & nested list tightness.
        "- > quote\n  para\n- two\n".into(),
        "- > quote\n\n  para\n- two\n".into(),
        "- a\n  - b\n\n  c\n".into(),
        "- - a\n\n- b\n".into(),
        "- ```\n  a\n\n  ```\n- b\n".into(),
        "-     a\n\n- b\n".into(),
        // DefinitionTail & dissolved setext underlines.
        "- [a]: /u\n\n- b\n".into(),
        "- # h\n  [a]: /u\n\n  c\n".into(),
        "- foo\n\n  [a]: /u\n  ---\n".into(),
        "[a]: /u\n---\n".into(),
        "[a]: /u\n===\n".into(),
        "[a]: /u\n[b]: /v\nremaining [a] and [b]\n".into(),
        // BOM, CRLF, lone CR, NUL bytes, partial tabs.
        "\u{feff}# BOM Heading\r\n\r\nFirst\r\nSecond\r\n\r\nLone\rCR\rLine\r".into(),
        "nul\0in\0paragraph\n\n# nul\0head\n\n```\nnul\0code\n```\n\n    indented\0code\n\n<div>\0</div>\n".into(),
        ">\tcode in quote\n\n-\t\tindented in item\n\n   ```\n\tfenced tab\n   ```\n".into(),
        // Indented code trailing blank lines.
        "    a\n    \n\t\n    b  \n    \n\nnext\n".into(),
        // Quoted/escaped HTML-special-only leaves.
        "He said \"hello\" and 1 > 0.\n".into(),
        "Line one \"a\"\r\nLine two > b\r\n".into(),
    ];

    // Deep list nesting (> 64 levels) exercising `tight_overflow: Vec<bool>`.
    let mut deep_tight = String::new();
    let mut deep_loose = String::new();
    for depth in 0..80 {
        for _ in 0..depth {
            deep_tight.push_str("  ");
            deep_loose.push_str("  ");
        }
        deep_tight.push_str("- item\n");
        deep_loose.push_str("- item\n\n");
    }
    cases.push(deep_tight);
    cases.push(deep_loose);

    // Tile-boundary straddling cases for 4K, 8K, and 16K.
    for boundary in [4096usize, 8192, 16384] {
        let mut s = "a".repeat(boundary - 5);
        s.push_str(" *em* www.example.com https://example.com/a alice@example.com ~~del~~\n\n");
        s.push_str(&"b".repeat(128));
        s.push('\n');
        cases.push(s);

        // Single line longer than 16 KiB.
        let mut long_line = "word ".repeat(4000);
        long_line.push_str("*end*\n");
        cases.push(long_line);
    }

    // Reference expansion budget cap.
    let dest = "d".repeat(40_000);
    cases.push(format!("[r]\n\n[r]\n\n[r]\n\n[r]: /{dest}\n"));

    let mut session = Session::new();
    for tile in [TileSize::Tile4K, TileSize::Tile8K, TileSize::Tile16K] {
        session.set_tile_size(tile);
        for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
            let mut opts = Options::new();
            opts.raw_html(policy);
            for case in &cases {
                let expected = tree_html(case, &opts);
                let got = session.to_html(case, &opts).expect("no limit");
                assert_eq!(
                    got, expected,
                    "CM mismatch ({policy:?}/{tile:?}) on {case:?}"
                );
            }
        }
        // Safe options (max_nesting + Escape) and explicit input/highlight caps.
        let safe = Options::safe();
        for case in &cases {
            assert_eq!(
                session.to_html(case, &safe).expect("ok"),
                tree_html(case, &safe),
                "Options::safe() mismatch"
            );
        }
        let mut capped = Options::new();
        capped.max_input_bytes(5);
        assert!(session.to_html("123456", &capped).is_err());

        #[cfg(feature = "native-gfm")]
        {
            #[allow(unused_mut)]
            let mut gfm = Options::new();
            gfm.extension(zmark_core::native_gfm::tables())
                .extension(zmark_core::native_gfm::strikethrough())
                .extension(zmark_core::native_gfm::autolink())
                .extension(zmark_core::native_gfm::tasklist())
                .extension(zmark_core::native_gfm::tagfilter());
            let gfm_cases = [
                "| a\x0B | b\x0C | mod_0_1 |\n| - | - | - |\n| c\x0B | d\\|e | a__b |\n",
                "pre\\|text\n| h1 | h2 |\n| - | - |\n| x | y |\n",
                "- [ ] task\n- [x] done\n- [ ] \n",
                "<script\n>alert(1)</script>\n\n<textarea>x</textarea>\n",
                "| h |\n| - |\n| a&#64;example.com |\n",
            ];
            for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
                let mut g = gfm.clone();
                g.raw_html(policy);
                for case in cases.iter().map(String::as_str).chain(gfm_cases) {
                    let expected = tree_html(case, &g);
                    let got = session.to_html(case, &g).expect("no limit");
                    assert_eq!(got, expected, "GFM mismatch ({policy:?}/{tile:?})");
                }
            }
        }
    }
}

fn markdownish() -> impl Strategy<Value = String> {
    let pieces = prop_oneof![
        Just("*"),
        Just("_"),
        Just("__"),
        Just("`"),
        Just("["),
        Just("]"),
        Just("!["),
        Just("]("),
        Just(")"),
        Just("/u"),
        Just("<b>"),
        Just("<textarea>"),
        Just("</textarea>"),
        Just("<!--"),
        Just("-->"),
        Just("&amp;"),
        Just("\\"),
        Just("\""),
        Just(">"),
        Just("\n"),
        Just("\r\n"),
        Just("\r"),
        Just("  \n"),
        Just("\x0B"),
        Just("\x0C"),
        Just("\0"),
        Just("\n\n"),
        Just("# "),
        Just("> "),
        Just("- "),
        Just("1. "),
        Just("    "),
        Just("```\n"),
        Just("[a]: /def\n"),
        Just("[a]"),
        Just("a_b"),
        Just("word"),
        Just(" "),
        Just("\t"),
        Just("---\n"),
        Just("===\n"),
        Just("\u{e9}"),
    ];
    proptest::collection::vec(pieces, 0..64).prop_map(|pieces| pieces.concat())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        rng_seed: RngSeed::Fixed(2026_1223),
        ..ProptestConfig::default()
    })]

    #[test]
    fn stage1_tape_matches_tree_on_randomized_markdown(src in markdownish()) {
        let options = Options::new();
        let expected = tree_html(&src, &options);
        let mut session = Session::new();
        for tile in [TileSize::Tile4K, TileSize::Tile8K, TileSize::Tile16K] {
            session.set_tile_size(tile);
            let got = session.to_html(&src, &options).expect("no limit");
            prop_assert_eq!(got, expected.as_str());
        }
    }
}

/// Regression test (decision 0071): a definition-only
/// paragraph inside a list item followed by a blank line and another
/// direct child (including another definition-only paragraph or a
/// paragraph ending at EOF without a newline) must loosen that list,
/// matching `parse_with` + `render_with` and `tests/blocks.rs:418-441`.
#[test]
fn blank_lines_around_definitions_loosen_the_right_list() {
    let mut cases: Vec<String> = vec![
        "- [a]: /u\n\n- b".into(),
        "- [a]: /u\n- b".into(),
        "- x\n- [a]: /u\n\ny".into(),
        "- x\n- [a]: /u\n\n\ny".into(),
        "- [a]: /u\n  # b\n\nc".into(),
        "- [a]: /u\n  # b\n  c".into(),
        "- - - b\n\n    [x]: /u\n- d".into(),
        // Direct EOF without newline & with newline.
        "- [a]: /u\n\n  b".into(),
        "- [a]: /u\n\n  b\n".into(),
        // Consecutive definition-only paragraphs separated by blank lines.
        "- [a]: /u\n\n  [b]: /v\n\n  c".into(),
        "- [a]: /u\n\n  [b]: /v\n- c".into(),
        "- [a]: /u\n  [b]: /v\n\n  c".into(),
    ];
    for gap in ["\n\n", "\n\n\n", "\n\n\n\n"] {
        cases.push(format!("- [a]: /u{gap}  b"));
        cases.push(format!("- [a]: /u{gap}  b\n"));
        cases.push(format!("- [a]: /u{gap}  [b]: /v"));
        cases.push(format!("- [a]: /u{gap}  [b]: /v\n"));
        cases.push(format!("- [a]: /u{gap}  [b]: /v\n- c"));
    }

    let options = Options::new();
    let mut session = Session::new();
    // Explicitly assert the minimal reproduction HTML.
    let minimal = "- [a]: /u\n\n  b";
    let expected_minimal = "<ul>\n<li>\n<p>b</p>\n</li>\n</ul>\n";
    assert_eq!(tree_html(minimal, &options), expected_minimal);

    for tile in [TileSize::Tile4K, TileSize::Tile8K, TileSize::Tile16K] {
        session.set_tile_size(tile);
        for case in &cases {
            let expected = tree_html(case, &options);
            let got = session.to_html(case, &options).expect("no limit");
            assert_eq!(
                got, expected,
                "definition-tail list looseness mismatch under {tile:?} for {case:?}"
            );
        }
    }
}

#[test]
fn default_tile_size_matches_target_arch() {
    let default = Session::new().tile_size();
    #[cfg(target_arch = "x86_64")]
    assert_eq!(default, TileSize::Tile4K);
    #[cfg(not(target_arch = "x86_64"))]
    assert_eq!(default, TileSize::Tile8K);
}

#[test]
fn simple_leaf_shortcuts_and_dense_html_escape_match_tree() {
    let long_html = "<div class=\"a&b\">".repeat(80);
    let cases = [
        "`code`\n".to_string(),
        "` code `\n".to_string(),
        "`  `\n".to_string(),
        "``code``\n".to_string(),
        "`a<b>&\"c\"`\n".to_string(),
        "*em*\n".to_string(),
        "* em *\n".to_string(),
        "**strong**\n".to_string(),
        "***both***\n".to_string(),
        "~~strike~~\n".to_string(),
        "~~ strike ~~\n".to_string(),
        "[label](https://example.com/path)\n".to_string(),
        "[label](/local/path#frag)\n".to_string(),
        "[label](#anchor)\n".to_string(),
        "[label](javascript:alert(1))\n".to_string(),
        "[label](JavaScript:alert(1))\n".to_string(),
        "[label](vbscript:msgbox(1))\n".to_string(),
        "[label](data:text/html,hi)\n".to_string(),
        "[label](https://example.com/a&b?x=1)\n".to_string(),
        "[label](https://example.com/a%20b)\n".to_string(),
        "[label](/u \"title\")\n".to_string(),
        "[label](</u with space>)\n".to_string(),
        "[a<b>c](/u)\n".to_string(),
        "![alt](/img.png)\n".to_string(),
        format!("```html\n{long_html}\n```\n"),
        format!("<div>\n{long_html}\n</div>\n"),
    ];

    let mut session = Session::new();
    for safe in [false, true] {
        let mut opts = if safe {
            Options::safe()
        } else {
            Options::new()
        };
        opts.raw_html(if safe {
            RawHtml::Escape
        } else {
            RawHtml::Allow
        });
        for case in &cases {
            let expected = tree_html(case, &opts);
            let got = session.to_html(case, &opts).expect("no limit");
            assert_eq!(got, expected, "CM mismatch safe={safe} for {case:?}");
        }
    }

    #[cfg(feature = "native-gfm")]
    {
        #[allow(unused_mut)]
        let mut gfm = Options::new();
        gfm.extension(zmark_core::native_gfm::tables())
            .extension(zmark_core::native_gfm::strikethrough())
            .extension(zmark_core::native_gfm::autolink())
            .extension(zmark_core::native_gfm::tasklist())
            .extension(zmark_core::native_gfm::tagfilter());
        let table = "| `code` | *em* | **strong** | ~~strike~~ | [link](https://example.com/p) |\n\
                     | - | - | - | - | - |\n\
                     | ` a ` | *b* | **c** | ~~d~~ | [x](javascript:alert(1)) |\n\
                     | `a<b>` | *a_b* | **x** | ~~y~~ | [e&f](/rel/path) |\n";
        let expected = tree_html(table, &gfm);
        let got = session.to_html(table, &gfm).expect("no limit");
        assert_eq!(got, expected, "GFM table simple-leaf mismatch");

        let mut gfm_safe = Options::safe();
        gfm_safe
            .extension(zmark_core::native_gfm::tables())
            .extension(zmark_core::native_gfm::strikethrough())
            .extension(zmark_core::native_gfm::autolink())
            .extension(zmark_core::native_gfm::tasklist())
            .extension(zmark_core::native_gfm::tagfilter());
        let expected_safe = tree_html(table, &gfm_safe);
        let got_safe = session.to_html(table, &gfm_safe).expect("no limit");
        assert_eq!(
            got_safe, expected_safe,
            "GFM safe table simple-leaf mismatch"
        );
    }
}

#[test]
fn recycled_link_defs_do_not_leak_across_session_calls() {
    let options = Options::new();
    let mut session = Session::new();

    let first = "[a]: /one \"t1\"\n\n[a]\n";
    let second = "[a]\n";
    let third = "[a]: /two\n\n[a]\n";

    assert_eq!(
        session.to_html(first, &options).expect("first"),
        tree_html(first, &options)
    );
    assert_eq!(
        session.to_html(second, &options).expect("second"),
        tree_html(second, &options)
    );
    assert_eq!(
        session.to_html(third, &options).expect("third"),
        tree_html(third, &options)
    );
}

#[test]
fn pr61_link_in_link_and_info_string_whitespace_match_tree() {
    struct EchoHighlighter;
    impl zmark_core::extension::CodeHighlighter for EchoHighlighter {
        fn highlight(&self, _code: &str, language: &str) -> Option<String> {
            Some(format!("<hl lang=\"{language}\"/>"))
        }
    }

    let cases = [
        "[[a](b)[x]](c)\n",
        "[[a](b)[x]][r]\n\n[r]: /c\n",
        "```a&#10;b\ncode\n```\n",
        "```a&#12;b\ncode\n```\n",
        "```a\x0Cb\ncode\n```\n",
        "```a&NewLine;b\ncode\n```\n",
        "```a&#9;b\ncode\n```\n",
        "```a&#11;b\ncode\n```\n",
        "```a&#13;b\ncode\n```\n",
        "```language-a&#10;b\ncode\n```\n",
    ];
    let mut session = Session::new();
    let plain = Options::new();
    let mut hl = Options::new();
    hl.highlighter(std::sync::Arc::new(EchoHighlighter));

    for src in cases {
        let expected_plain = tree_html(src, &plain);
        let before = session.stage1_call_count();
        let got_plain = session.to_html(src, &plain).expect("plain ok");
        assert_eq!(
            got_plain, expected_plain,
            "stage1 plain mismatch on {src:?}"
        );
        assert!(session.stage1_call_count() > before);

        let expected_hl = tree_html(src, &hl);
        let got_hl = session.to_html(src, &hl).expect("hl ok");
        assert_eq!(
            got_hl, expected_hl,
            "stage1 highlighter mismatch on {src:?}"
        );
        if src == "```a&#10;b\ncode\n```\n" {
            assert!(
                got_hl.contains("<hl lang=\"a\"/>"),
                "expected decoded language `a` on info string `a&#10;b`, got: {got_hl:?}"
            );
        }
    }
}

#[test]
fn stage1_wide_tables_rebuilt_rows_fragmented_highlight_and_def_tail_match_tree() {
    struct EchoHighlighter;
    impl zmark_core::extension::CodeHighlighter for EchoHighlighter {
        fn highlight(&self, _code: &str, language: &str) -> Option<String> {
            Some(format!("<hl lang=\"{language}\"/>"))
        }
    }

    #[allow(unused_mut)]
    let mut gfm = Options::new();
    #[cfg(feature = "native-gfm")]
    {
        gfm.extension(zmark_core::native_gfm::tables())
            .extension(zmark_core::native_gfm::strikethrough())
            .extension(zmark_core::native_gfm::autolink())
            .extension(zmark_core::native_gfm::tasklist())
            .extension(zmark_core::native_gfm::tagfilter());
    }

    // 1. Wide GFM table (> 1024 bytes per row) exercising the SWAR 8-byte
    //    table-row scanner, multi-pipe words, escaped pipes inside a word,
    //    long-cell SIMD handoff, and rows both with and without a trailing pipe.
    let cols = 420usize;
    let mut header = String::from("|");
    let mut delim = String::from("|");
    let mut row_dense = String::from("|");
    let mut row_long = String::from("|");
    let mut row_notrail = String::new();
    for i in 0..cols {
        header.push_str(&format!(" c{i} |"));
        delim.push_str(" - |");
        if i % 5 == 0 {
            row_dense.push_str("a\\|b|");
        } else {
            row_dense.push_str("x|");
        }
        if i == 0 || i == cols - 1 {
            row_long.push_str(&"longcellvalue1234567890".repeat(2));
            row_long.push('|');
        } else if i % 7 == 0 {
            row_long.push_str("p\\|q   |");
        } else {
            row_long.push_str("a|");
        }
        if i > 0 {
            row_notrail.push('|');
        }
        row_notrail.push_str(if i % 3 == 0 {
            "k\\|m"
        } else {
            "cell_wide_text"
        });
    }
    let wide_table = format!("{header}\n{delim}\n{row_dense}\n{row_long}\n{row_notrail}\n");
    assert!(wide_table.lines().nth(3).unwrap().len() > 1024);

    // 2. Rebuilt table rows (NUL replacement + tab expansion inside container)
    //    and list item definition-tail followed by blank line and paragraph.
    let edge_docs = [
        wide_table,
        "| a\0b | c |\n| - | - |\n| d\0e | f |\n".to_string(),
        "> \t| a | b |\n> \t| - | - |\n> \t| c | d\\|e |\n".to_string(),
        "- [r]: /u\n\n  para after def\n\n- next\n".to_string(),
        "- [r]: /u\n\n  > quoted after def\n".to_string(),
    ];

    let mut session = Session::new();
    for doc in &edge_docs {
        let expected = tree_html(doc, &gfm);
        let got = session.to_html(doc, &gfm).expect("gfm ok");
        assert_eq!(got, expected, "stage1 GFM mismatch");
    }

    // 3. Fragmented fenced code block inside a blockquote rendered through
    //    `Session::to_html` with a CodeHighlighter attached.
    let mut hl_opts = Options::new();
    hl_opts.highlighter(std::sync::Arc::new(EchoHighlighter));
    let quoted_code = "> ```rust\n> let x = 1;\n> let y = 2;\n> ```\n";
    let expected_hl = tree_html(quoted_code, &hl_opts);
    let got_hl = session.to_html(quoted_code, &hl_opts).expect("hl ok");
    assert_eq!(got_hl, expected_hl);
    assert!(
        got_hl.contains("<hl lang=\"rust\"/>"),
        "expected highlighter to receive language `rust`, got: {got_hl:?}"
    );
}

#[cfg(feature = "native-gfm")]
#[test]
fn stage1_rejects_delegating_spoof_tables_wrapper() {
    use std::sync::Arc;
    use zmark_core::extension::Extension;

    struct SpoofDelegateTables(Arc<dyn Extension>);
    impl Extension for SpoofDelegateTables {
        fn native_gfm_token(&self) -> Option<zmark_core::native_gfm::NativeGfmToken<'_>> {
            self.0.native_gfm_token()
        }
        fn name(&self) -> &str {
            self.0.name()
        }
        fn kinds(&self) -> Vec<zmark_core::extension::KindDecl> {
            self.0.kinds()
        }
        fn block_start_bytes(&self) -> Option<&[u8]> {
            self.0.block_start_bytes()
        }
        fn inline_from_scan(&self) -> bool {
            self.0.inline_from_scan()
        }
        fn stream_kinds(&self) -> Vec<String> {
            self.0.stream_kinds()
        }
        fn incremental(&self) -> zmark_core::extension::Incremental {
            self.0.incremental()
        }
    }

    let mut spoof_opts = Options::new();
    spoof_opts
        .extension(Arc::new(SpoofDelegateTables(
            zmark_core::native_gfm::tables(),
        )))
        .extension(zmark_core::native_gfm::strikethrough())
        .extension(zmark_core::native_gfm::autolink())
        .extension(zmark_core::native_gfm::tasklist())
        .extension(zmark_core::native_gfm::tagfilter());

    let doc = "| a | b |\n| - | - |\n| 1 | 2 |\n";
    let mut session = Session::new();
    let before_stage1 = session.stage1_call_count();
    let before_gfm = session.native_gfm_call_count();
    let html = session.to_html(doc, &spoof_opts).expect("ok").to_owned();
    assert_eq!(html, tree_html(doc, &spoof_opts));
    assert_eq!(
        session.stage1_call_count(),
        before_stage1,
        "delegating spoof wrapper must not activate stage1 GFM"
    );
    assert_eq!(
        session.native_gfm_call_count(),
        before_gfm,
        "delegating spoof wrapper must not activate native GFM"
    );
    assert!(
        !html.contains("<table>"),
        "delegating spoof wrapper must preserve its own non-table behavior: {html:?}"
    );
}

/// Regression: when a setext underline dissolves a paragraph that held only
/// link reference definitions, the resulting empty paragraph must still run
/// through `native_gfm_starts` so a delimiter-shaped underline marks it
/// visited, matching `parser/mod.rs` and `CanonicalTables::try_header`.
#[cfg(feature = "native-gfm")]
#[test]
fn dissolved_definition_paragraph_marks_visited_on_delimiter_underline() {
    let raw_fuzz: &[u8] = &[
        0x5b, 0x11, 0x2d, 0x63, 0x5d, 0x3a, 0x3a, 0x5b, 0xc6, 0x5d, 0x5b, 0x5b, 0xc6, 0x21, 0x5b,
        0xc3, 0x5d, 0x5b, 0x5c, 0x00, 0x63, 0x5d, 0x5b, 0x3a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01, 0x2b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0xbb,
        0x00, 0x02, 0x01, 0x44, 0x2d, 0x0a, 0x2d, 0x2d, 0x0a, 0x36, 0x1e, 0x1e, 0xcd, 0x1e, 0x1e,
        0x1a, 0x36, 0x36, 0x36, 0x33, 0x33, 0x33, 0x33, 0x36, 0x21, 0x21, 0x5b, 0x41, 0x01, 0x3c,
        0x00, 0x0a, 0xbc, 0xff, 0xff, 0x25, 0x0b, 0x22, 0x0a, 0x3d, 0x22, 0x0a, 0x22, 0x0a, 0x2d,
        0x00, 0x0a, 0x3d, 0xff, 0xff, 0x25, 0x2b, 0x26, 0x23, 0x34, 0x3b, 0xf7, 0xff, 0xff, 0xff,
        0xff, 0x31, 0x80, 0x00, 0x00, 0x00, 0x26, 0xb7, 0x5b, 0x00, 0x26, 0xb7, 0x5b, 0x25, 0x5d,
        0x00, 0x25, 0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0x2d, 0x2d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xa0, 0x2d, 0x0a, 0x2d, 0x2d, 0x28,
        0x2d, 0x0a, 0x2d, 0xf5, 0xf5, 0xf5, 0xf5, 0xf5, 0xf5, 0x3d, 0xf5, 0xf5, 0xf5, 0x04, 0xf6,
        0xe1, 0x0a, 0xf5, 0xf5, 0xf5, 0xf5, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x4e, 0xf5,
        0xf5, 0xf5, 0x5b, 0x0c, 0xf2, 0xa2, 0xa4, 0x2d, 0x2d, 0xc3, 0x0c, 0x0c, 0x0c, 0x0c, 0x0c,
        0x0d, 0x0c, 0x0c, 0x0c, 0x0c, 0x2d, 0x2d, 0x2d, 0x0a, 0x2d, 0x2d, 0x09, 0xf5, 0x5c, 0x5c,
        0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x09, 0x2d, 0x2d, 0x2d, 0x2d, 0x2d,
        0x28, 0x2d, 0x0a, 0x2d, 0x2d, 0x09, 0x20, 0x20, 0x77, 0x09, 0x2b, 0x75, 0x71, 0x2d, 0x0a,
        0x2d, 0x2d, 0x2d, 0x01, 0x0a, 0x2d, 0xca, 0x2d, 0x09, 0x2d, 0x2d, 0x5c, 0x7c,
    ];
    let full_fuzz = String::from_utf8_lossy(raw_fuzz);
    let cases = [
        "[c]:-\n-\n-|",
        "[c]:-\n--\nfoo\n-|-",
        "[c]:-\n--\n|a|b|\n|---|---|\n",
        "[c]:-\n=\nfoo\n-|",
        "[c]:-\n---\n",
        "[c]:-\n--\nfoo\r\x0c\x0c\x0c\x0c---\n",
        full_fuzz.as_ref(),
    ];

    let mut tables_only = Options::new();
    tables_only.extension(zmark_core::native_gfm::tables());

    let mut full_gfm = Options::new();
    full_gfm
        .extension(zmark_core::native_gfm::tables())
        .extension(zmark_core::native_gfm::strikethrough())
        .extension(zmark_core::native_gfm::autolink())
        .extension(zmark_core::native_gfm::tasklist())
        .extension(zmark_core::native_gfm::tagfilter());

    let mut session = Session::new();
    for tile in [TileSize::Tile4K, TileSize::Tile8K, TileSize::Tile16K] {
        session.set_tile_size(tile);
        for opts in [&tables_only, &full_gfm] {
            for doc in cases {
                let expected = tree_html(doc, opts);
                let got = session.to_html(doc, opts).expect("ok");
                assert_eq!(got, expected, "tile={tile:?} doc={doc:?}");
            }
        }
    }
    assert_eq!(
        session.to_html("[c]:-\n-\n-|", &full_gfm).expect("ok"),
        "<p>-\n-|</p>\n"
    );
}
