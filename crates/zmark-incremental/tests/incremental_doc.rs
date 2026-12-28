//! Comprehensive correctness, boundary-convergence, cross-index, built-in identity spoof,
//! snapshot/rollback, and differential equivalence tests for `IncrementalDoc`.

use std::any::Any;
use std::ops::Range;
use std::sync::Arc;

use proptest::prelude::*;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    CodeHighlighter, CoreNode, ExtNode, Extension, Incremental, KindDecl, OptionDecl, OptionValue,
    Options, OverrideChildren, RenderedChild, TreeCtx,
};
use zmark_core::parser::parse_with;
use zmark_ext::heading_identifiers::HeadingIdentifiers;
use zmark_ext::{BuiltinIncrementalKind, identify_builtin_incremental};
use zmark_incremental::{EagerEditReport, EditError, IncrementalDoc};

fn oracle(src: &str, opts: &Options) -> (String, Vec<zmark_core::problems::Problem>) {
    let doc = parse_with(src, opts);
    let html = render_with(&doc, opts);
    (html, doc.problems)
}

fn assert_splices_valid(report: &EagerEditReport) {
    for pair in report.patches.windows(2) {
        assert!(
            pair[0].old_html_range.end <= pair[1].old_html_range.start,
            "overlapping or unsorted patches: {:?} vs {:?}",
            pair[0].old_html_range,
            pair[1].old_html_range
        );
        assert!(
            pair[0].old_html_utf16_range.end <= pair[1].old_html_utf16_range.start,
            "overlapping or unsorted UTF-16 patches: {:?} vs {:?}",
            pair[0].old_html_utf16_range,
            pair[1].old_html_utf16_range
        );
    }
    if let (Some(last), Some(footer)) = (report.patches.last(), &report.footer_patch) {
        assert!(
            last.old_html_range.end <= footer.old_html_range.start,
            "footer patch overlaps body patches: {:?} vs {:?}",
            last.old_html_range,
            footer.old_html_range
        );
        assert!(
            last.old_html_utf16_range.end <= footer.old_html_utf16_range.start,
            "footer UTF-16 patch overlaps body patches: {:?} vs {:?}",
            last.old_html_utf16_range,
            footer.old_html_utf16_range
        );
    }
}

fn apply_utf16_splices(base_html: &str, report: &EagerEditReport) -> String {
    let mut u16_buf: Vec<u16> = base_html.encode_utf16().collect();
    if let Some(footer) = &report.footer_patch {
        let rep: Vec<u16> = footer.new_html.encode_utf16().collect();
        u16_buf.splice(footer.old_html_utf16_range.clone(), rep);
    }
    for splice in report.patches.iter().rev() {
        let rep: Vec<u16> = splice.new_html.encode_utf16().collect();
        u16_buf.splice(splice.old_html_utf16_range.clone(), rep);
    }
    String::from_utf16(&u16_buf).expect("UTF-16 splice reconstruction must yield valid UTF-16")
}

fn apply_and_verify_eager(
    doc: &mut IncrementalDoc,
    opts: &Options,
    rendered: &mut String,
    range: Range<usize>,
    inserted: &str,
    label: &str,
) -> EagerEditReport {
    let base_rev = doc.revision();
    let report = doc
        .apply_edit_eager(range, inserted)
        .unwrap_or_else(|e| panic!("{label}: unexpected edit error: {e}"));
    assert_eq!(report.base_revision, base_rev, "{label}: base_revision");
    assert_splices_valid(&report);
    let checked_reconstructed = report
        .try_apply_to(rendered)
        .unwrap_or_else(|e| panic!("{label}: try_apply_to failed: {e}"));
    let utf16_reconstructed = apply_utf16_splices(rendered, &report);
    report.apply_to(rendered);

    let (expected_html, expected_probs) = oracle(&doc.source(), opts);
    assert_eq!(
        *rendered, expected_html,
        "{label}: patch-reconstructed HTML diverged from oracle"
    );
    assert_eq!(
        checked_reconstructed, expected_html,
        "{label}: try_apply_to HTML diverged from oracle"
    );
    assert_eq!(
        utf16_reconstructed, expected_html,
        "{label}: UTF-16 splice-reconstructed HTML diverged from oracle"
    );
    assert_eq!(
        doc.html(),
        expected_html,
        "{label}: doc.html() diverged from oracle"
    );
    assert_eq!(
        doc.problems(),
        expected_probs,
        "{label}: doc.problems() diverged from oracle"
    );
    report
}

fn opts_gfm_fn_hid() -> Options {
    let mut opts = Options::new();
    for ext in zmark_ext::by_name("gfm").unwrap() {
        opts.extension(ext);
    }
    opts.extension(zmark_ext::footnotes())
        .extension(zmark_ext::heading_identifiers());
    opts
}

fn build_multi_page_doc(sections: usize) -> String {
    let mut s = String::new();
    for i in 0..sections {
        s.push_str(&format!(
            "## Section {i}\n\nParagraph {i} body text with *emphasis* and `code`.\n\n"
        ));
    }
    s
}

/// A `$$` line typed or deleted turns the blocks after it into source
/// and back, across pages, so every such edit must agree with a full
/// parse (decision 0107).
#[test]
fn math_fences_typed_and_deleted_match_a_full_parse() {
    let mut opts = opts_gfm_fn_hid();
    opts.extension(zmark_ext::math());
    let mut source = build_multi_page_doc(40);
    source.push_str("- $$\n  a\n  $$\n- $$ b $$\n\nx $$ y\n$$\n\n$$\nz\n\n# not a heading\n$$\n");
    let mut doc = IncrementalDoc::parse(&source, opts.clone()).unwrap();
    let mut rendered = doc.html();
    assert_eq!(rendered, oracle(&source, &opts).0);
    let mut starts: Vec<usize> = source.match_indices('\n').map(|(at, _)| at + 1).collect();
    starts.insert(0, 0);
    for at in starts.into_iter().step_by(3).rev() {
        for typed in ["$$\n", "$$", "$"] {
            let end = at + typed.len();
            apply_and_verify_eager(&mut doc, &opts, &mut rendered, at..at, typed, "typed");
            apply_and_verify_eager(&mut doc, &opts, &mut rendered, at..end, "", "deleted");
        }
    }
}

#[test]
fn setext_flip_a_hash_b_to_dashes() {
    let opts = Options::new();
    let prefix = build_multi_page_doc(30);
    let target = "a\n# b\n\n";
    let suffix = build_multi_page_doc(30);
    let initial = format!("{prefix}{target}{suffix}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    let pos = prefix.len() + 2; // "# b"
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 3,
        "---",
        "setext flip",
    );
    assert!(!rep.fell_back_to_full);
    assert!(html.contains("<h2>a</h2>"));

    // Flip back to ATX heading.
    let rep2 = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 3,
        "# b",
        "setext unflip",
    );
    assert!(!rep2.fell_back_to_full);
    assert!(html.contains("<h1>b</h1>"));
}

#[test]
fn gfm_table_delimiter_flip() {
    let opts = opts_gfm_fn_hid();
    let prefix = build_multi_page_doc(25);
    let target = "| col1 | col2 |\n| not-delim | nope |\n| v1 | v2 |\n\n";
    let suffix = build_multi_page_doc(25);
    let initial = format!("{prefix}{target}{suffix}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    let delim_start = prefix.len() + "| col1 | col2 |\n".len();
    let delim_end = delim_start + "| not-delim | nope |".len();
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        delim_start..delim_end,
        "| --- | --- |",
        "table flip on",
    );
    assert!(!rep.fell_back_to_full);
    assert!(html.contains("<table>"));

    // Flip delimiter row off again.
    let rep2 = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        delim_start..delim_start + "| --- | --- |".len(),
        "| plain | text |",
        "table flip off",
    );
    assert!(!rep2.fell_back_to_full);
    assert!(!html.contains("<table>"));
}

#[test]
fn eof_link_def_add_edit_delete() {
    let opts = opts_gfm_fn_hid();
    let mut initial = String::from("Top [click][eof-ref] here.\n\n");
    initial.push_str(&build_multi_page_doc(40));
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    assert!(!html.contains("https://example.com/eof"));

    // Add link def at EOF.
    let eof = doc.source_bytes();
    let rep_add = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "\n[eof-ref]: https://example.com/eof \"Title\"\n",
        "add eof link def",
    );
    assert!(!rep_add.fell_back_to_full);
    assert!(html.contains("https://example.com/eof"));

    // Edit link def URL at EOF.
    let cur_src = doc.source();
    let url_start = cur_src.find("https://example.com/eof").unwrap();
    let rep_edit = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        url_start..url_start + "https://example.com/eof".len(),
        "https://example.com/v2",
        "edit eof link def",
    );
    assert!(!rep_edit.fell_back_to_full);
    assert!(html.contains("https://example.com/v2"));
    assert!(!html.contains("https://example.com/eof"));

    // Delete link def at EOF.
    let cur_src = doc.source();
    let def_start = cur_src.find("[eof-ref]:").unwrap();
    let rep_del = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        def_start..cur_src.len(),
        "",
        "delete eof link def",
    );
    assert!(!rep_del.fell_back_to_full);
    assert!(!html.contains("https://example.com/v2"));
}

#[test]
fn duplicate_link_def_shadowing_first_wins_cross_and_intra_page() {
    let opts = Options::new();
    let mid = build_multi_page_doc(30);
    // Two definitions on page 0 + a third definition on the last page.
    let initial = format!(
        "See [foo].\n\n[foo]: https://example.com/1\n[foo]: https://example.com/2\n\n{mid}\n[foo]: https://example.com/3\n"
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert!(html.contains("https://example.com/1"));

    // Delete first def -> second def on the SAME page wins!
    let d1 = doc.source().find("[foo]: https://example.com/1\n").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        d1..d1 + "[foo]: https://example.com/1\n".len(),
        "",
        "promote intra-page 2nd def",
    );
    assert!(html.contains("https://example.com/2"));

    // Delete second def -> third def on the LAST page wins!
    let d2 = doc.source().find("[foo]: https://example.com/2\n").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        d2..d2 + "[foo]: https://example.com/2\n".len(),
        "",
        "promote cross-page 3rd def",
    );
    assert!(html.contains("https://example.com/3"));
}

#[test]
fn link_def_caret_t0_overrides_footnote_ref() {
    let opts = opts_gfm_fn_hid();
    let mid = build_multi_page_doc(30);
    let initial = format!("Text[^t0] here.\n\n[^t0]: Footnote body.\n\n{mid}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert!(html.contains("footnote-ref"));

    // Insert link def `[^t0]: /url` at EOF (no footnote syntax, ordinary link def? Wait:
    // with footnotes active, `[^t0]: /url` at column 0 starts a footnote_definition,
    // whereas an ordinary link def inside a paragraph after text or `[^t0]:` without
    // footnotes tests RefObserver before footnotes::inline_bracket!).
    // Test with a label that link_def matches when footnotes is disabled AND with
    // indented/non-footnote def overriding `[^t0]`:
    let mut opts_no_fn = Options::new();
    opts_no_fn.extension(zmark_ext::heading_identifiers());
    let init2 = format!("Text [^t0] here.\n\n{mid}");
    let mut doc2 = IncrementalDoc::parse(&init2, opts_no_fn.clone()).unwrap();
    let mut html2 = doc2.html();
    let eof = doc2.source_bytes();
    apply_and_verify_eager(
        &mut doc2,
        &opts_no_fn,
        &mut html2,
        eof..eof,
        "\n[^t0]: /override\n",
        "add [^t0] link def at EOF",
    );
    assert!(html2.contains("href=\"/override\""));

    // Also test with footnotes enabled: adding a second `[^t0]: second` at EOF
    // turns the first `[^t0]: Footnote body.` into an orphan!
    let eof1 = doc.source_bytes();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof1..eof1,
        "\n[^t0]: Second body.\n",
        "overwrite footnote def at EOF",
    );
    assert!(html.contains("Second body."));
}

#[test]
fn nested_brackets_outer_inner_bracket_after() {
    let opts = Options::new();
    let mid = build_multi_page_doc(25);
    let initial = format!("Try [outer [inner]] and [outer [inner]][x].\n\n[x]: /x\n\n{mid}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    let eof = doc.source_bytes();
    // Add `[inner]: /inner` at EOF: `[inner]` now resolves, killing `[outer` opener!
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "\n[inner]: /inner\n",
        "add [inner] def",
    );
    assert!(html.contains("href=\"/inner\""));

    // Delete `[inner]: /inner` at EOF: `[inner]` stops resolving and `[outer ...][x]` returns!
    let cur = doc.source();
    let pos = cur.find("[inner]:").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..cur.len(),
        "",
        "remove [inner] def",
    );
    assert!(!html.contains("href=\"/inner\""));
}

#[test]
fn heading_ownership_transfer_a_a_a1_a_to_a_b_a1_a() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::heading_identifiers());
    let filler = build_multi_page_doc(20);
    let initial = format!("# A\n\n{filler}# A\n\n{filler}# A-1\n\n{filler}# A\n\n");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);

    // Mutate the 2nd `# A` into `# B`: ownership of `a-1` transfers from 2nd `# A`
    // to `# A-1`, and 4th `# A` shifts cleanly!
    let second_a = initial.find("# A\n\n").unwrap() + 5 + filler.len();
    assert_eq!(&initial[second_a..second_a + 3], "# A");
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        second_a..second_a + 3,
        "# B",
        "A,A,A-1,A -> A,B,A-1,A",
    );
    assert!(!rep.fell_back_to_full);

    // Mutate back `# B` -> `# A`.
    let rep2 = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        second_a..second_a + 3,
        "# A",
        "A,B,A-1,A -> A,A,A-1,A",
    );
    assert!(!rep2.fell_back_to_full);
}

#[test]
fn eof_link_def_mutates_earlier_heading_and_duplicate_slug() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::heading_identifiers());
    let filler = build_multi_page_doc(25);
    // Heading 1 is `# [x][r]` (before `[r]` is defined, extracted text is `[x][r]` -> slug `xr`).
    // Heading 2 is `# x` (slug `x`).
    // Adding `[r]: /url` at EOF turns Heading 1 into a link `x` -> base slug `x` -> Heading 2 shifts to `x-1`!
    let initial = format!("# [x][r]\n\n{filler}# x\n\n{filler}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert!(html.contains("id=\"xr\""));
    assert!(html.contains("id=\"x\""));

    let eof = doc.source_bytes();
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "\n[r]: https://example.com/r\n",
        "EOF link def changes earlier heading slug",
    );
    assert!(!rep.fell_back_to_full);
    assert!(html.contains("id=\"x-1\""));

    // Now delete `[r]: ...` at EOF -> Heading 1 reverts to `xr` and Heading 2 reclaims `x`!
    let cur = doc.source();
    let pos = cur.find("[r]:").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..cur.len(),
        "",
        "delete EOF link def reverts heading slugs",
    );
    assert!(html.contains("id=\"xr\""));
    assert!(!html.contains("id=\"x-1\""));
}

#[test]
fn heading_containing_footnote_ref_toggles_resolved_unresolved() {
    let opts = opts_gfm_fn_hid();
    let filler = build_multi_page_doc(20);
    let initial = format!("## [^f1]on 15\n\n{filler}\n[^f1]: Note one.\n");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);
    assert!(html.contains("id=\"on-15\""));

    // Break `[^f1]: Note one.` at EOF -> `[^f1]` becomes unresolved -> heading slug becomes `f1on-15`!
    let pos = doc.source().find("[^f1]: Note one.").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos,
        "#plain ",
        "heading fn ref unresolved flips slug",
    );
    assert!(html.contains("id=\"f1on-15\""));

    // Restore `[^f1]: Note one.` -> heading slug reverts to `on-15`!
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + "#plain ".len(),
        "",
        "heading fn ref re-resolved reverts slug",
    );
    assert!(html.contains("id=\"on-15\""));
}

#[test]
fn transitive_footnote_footer_invalidation_via_link_def_and_heading() {
    let opts = opts_gfm_fn_hid();
    let filler = build_multi_page_doc(25);
    let initial = format!("Ref[^1].\n\n[^1]:\n    # Same\n\n    Link [click][r].\n\n{filler}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();

    // 1. Add `[r]: https://example.com/fn` at EOF -> invalidates footnote body link -> footer updates!
    let eof = doc.source_bytes();
    let rep1 = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "\n[r]: https://example.com/fn\n",
        "EOF link def invalidates footer",
    );
    assert!(!rep1.fell_back_to_full);
    assert!(html.contains("https://example.com/fn"));

    // 2. Insert `# Same\n\n` at byte 0 -> collides with `# Same` inside `[^1]` -> footer heading gets `same-1`!
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..0,
        "# Same\n\n",
        "heading collision invalidates footer heading",
    );
    assert!(html.contains("id=\"same-1\""));
}

#[test]
fn heading_and_footnote_id_prefix_non_empty() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::footnotes())
        .extension(zmark_ext::heading_identifiers());
    opts.set_extension_option(
        "heading_identifiers",
        HeadingIdentifiers::ID_PREFIX,
        OptionValue::String("user-content-".into()),
    )
    .unwrap();
    opts.set_extension_option(
        "footnotes",
        zmark_ext::footnotes::ID_PREFIX,
        OptionValue::String("doc-".into()),
    )
    .unwrap();

    let filler = build_multi_page_doc(20);
    let initial = format!("# A\n\nText[^n].\n\n{filler}# A\n\n# A-1\n\n# A\n\n[^n]: Note.\n");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert!(html.contains("id=\"user-content-a\""));
    assert!(html.contains("id=\"user-content-a-1\""));
    assert!(html.contains("id=\"doc-fn-n\""));

    let second_a = initial.find(&filler).unwrap() + filler.len();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        second_a..second_a + 3,
        "# B",
        "id_prefix ownership transfer",
    );
    assert!(html.contains("id=\"user-content-b\""));
    assert!(html.contains("id=\"doc-fn-n\""));
}

#[test]
fn late_front_matter_closer_on_start_page_gt_0() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::front_matter());
    let body = build_multi_page_doc(40);
    let initial = format!("---\ntitle: draft\n\n{body}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();

    // Type closer `---\n` at EOF (many pages after page 0!).
    let eof = doc.source_bytes();
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "---\n\nafter\n",
        "late front-matter closer on start_page > 0",
    );
    assert!(rep.fell_back_to_full);
    assert_eq!(html, "<p>after</p>\n");
}

#[test]
fn front_matter_crlf_vs_lf_closer_priority() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::front_matter());
    let body = build_multi_page_doc(40);
    // Initially closed by LF closer `\n---\n` on page 0.
    let initial = format!("---\ntitle: a\n---\n\n{body}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    assert!(html.contains("Section 0"));

    // Typing a CRLF closer `\n---\r\n` on a late page steals the closer per
    // `split_off_front_matter` priority!
    let eof = doc.source_bytes();
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "\n---\r\n\ntail\n",
        "CRLF closer steals LF closer",
    );
    assert!(rep.fell_back_to_full);
    assert_eq!(html, "<p>tail</p>\n");
}

#[test]
fn byte_0_bom_add_and_remove() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::front_matter())
        .extension(zmark_ext::heading_identifiers());
    let initial = format!("# Top\n\n{}", build_multi_page_doc(25));
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();

    // Add UTF-8 BOM at byte 0.
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..0,
        "\u{feff}",
        "add byte-0 BOM",
    );
    // Remove UTF-8 BOM at byte 0.
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..'\u{feff}'.len_utf8(),
        "",
        "remove byte-0 BOM",
    );
}

#[test]
fn blank_lines_inside_unclosed_fences_and_html_blocks_1_to_5() {
    let opts = Options::new();
    let cases = [
        (
            "unclosed fence",
            "```rust\nlet x = 1;\n\n",
            "```\n\nAfter.\n",
        ),
        ("html kind 1 pre", "<pre>\nline1\n\n", "</pre>\n\nAfter.\n"),
        (
            "html kind 2 comment",
            "<!--\ncomment\n\n",
            "-->\n\nAfter.\n",
        ),
        ("html kind 3 pi", "<?php\ncode\n\n", "?>\n\nAfter.\n"),
        ("html kind 4 decl", "<!DOCTYPE\nfoo\n\n", ">\n\nAfter.\n"),
        (
            "html kind 5 cdata",
            "<![CDATA[\ndata\n\n",
            "]]>\n\nAfter.\n",
        ),
    ];
    for (name, open_prefix, closer) in cases {
        let initial = format!("{}{}", build_multi_page_doc(20), open_prefix);
        let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
        let mut html = doc.html();
        // Append text at EOF after the blank line inside the unclosed block!
        let eof = doc.source_bytes();
        apply_and_verify_eager(
            &mut doc,
            &opts,
            &mut html,
            eof..eof,
            "still inside block\n\n",
            &format!("{name}: EOF append"),
        );
        // Now append the closer and a paragraph after it!
        let eof2 = doc.source_bytes();
        apply_and_verify_eager(
            &mut doc,
            &opts,
            &mut html,
            eof2..eof2,
            closer,
            &format!("{name}: close"),
        );
    }
}

#[test]
fn footnote_orphan_nested_backlink_spelling_and_body_edit() {
    let opts = opts_gfm_fn_hid();
    let filler = build_multi_page_doc(25);
    let initial = format!(
        "First[^Note] and second[^note] and third[^n2].\n\n[^Note]: Primary body.\n\n    [^inner]: Nested body.\n\n{filler}[^n2]: Tail footnote.\n"
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);
    assert!(html.contains("fn-Note"));
    assert!(html.contains("fnref-Note-2"));
    assert!(html.contains("Nested body."));

    // Edit footnote body without changing labels (`fn_body` fast path).
    let pos = doc.source().find("Tail footnote.").unwrap();
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + "Tail footnote.".len(),
        "Updated tail footnote.",
        "fn_body edit",
    );
    assert!(!rep.fell_back_to_full);
    assert!(rep.footer_patch.is_some());

    // Add duplicate `[^note]: Overwriting def.` -> first `[^Note]` becomes an orphan!
    let eof = doc.source_bytes();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "\n[^note]: Overwriting def.\n",
        "create orphan footnote",
    );

    // Remove the duplicate -> transition cleanly back out of orphan mode!
    let cur = doc.source();
    let dup_pos = cur.find("[^note]: Overwriting def.").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        dup_pos..cur.len(),
        "",
        "remove orphan footnote",
    );
}

#[test]
fn indented_and_lone_cr_tails_and_boundary_problems() {
    let opts = opts_gfm_fn_hid();
    let mut initial = String::new();
    for i in 0..35 {
        initial.push_str(&format!("   Para {i} [^missing{i}].\r\r"));
    }
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    let (exp_html, exp_probs) = oracle(&initial, &opts);
    assert_eq!(html, exp_html);
    assert_eq!(doc.problems(), exp_probs);

    // Edit middle indented lone-CR paragraph.
    let pos = initial.find("Para 17").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 7,
        "Changed",
        "lone-CR indented edit",
    );
}

#[test]
fn heading_extraction_math_wiki_and_footnote_label_validation() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::math())
        .extension(zmark_ext::wiki_links())
        .extension(zmark_ext::footnotes())
        .extension(zmark_ext::heading_identifiers());

    let filler = build_multi_page_doc(20);
    let initial = format!(
        "# $x+1$ and [[Page|Label]]\n\n# x1 and Label\n\nBad [^foo *bar*] and [^a&#32;b].\n\n{filler}"
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);
    assert_eq!(doc.problems(), oracle(&initial, &opts).1);

    // Edit the math heading to trigger slug reconciliation.
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        2..7,
        "$x+2$",
        "math heading edit",
    );
}

#[test]
fn giant_64kib_block_probe_cap_streaming_fallback() {
    let opts = opts_gfm_fn_hid();
    let prefix = build_multi_page_doc(25);
    let giant = format!("{}\n\n", "word ".repeat(14_000)); // ~70 KiB single paragraph
    let suffix = build_multi_page_doc(25);
    let initial = format!("{prefix}{giant}{suffix}");
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();

    // Edit inside the giant 70 KiB block (> 16 KiB probe cap -> streaming Phase-1 fallback!).
    let mid_giant = prefix.len() + 35_000;
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        mid_giant..mid_giant + 4,
        "EDIT",
        "giant >64 KiB block edit",
    );
    assert!(!rep.fell_back_to_full);
}

#[test]
fn builtin_identity_spoof_and_delegation_rejected() {
    // Genuine built-ins pass identification.
    let real_hid = zmark_ext::heading_identifiers();
    let real_fn = zmark_ext::footnotes();
    assert_eq!(
        identify_builtin_incremental(real_hid.as_ref()),
        Some(BuiltinIncrementalKind::HeadingIdentifiers)
    );
    assert_eq!(
        identify_builtin_incremental(real_fn.as_ref()),
        Some(BuiltinIncrementalKind::Footnotes)
    );

    // 1. Direct pub ZST `HeadingIdentifiers` must NOT identify as canonical!
    let pub_zst: Arc<dyn Extension> = Arc::new(HeadingIdentifiers);
    assert_eq!(identify_builtin_incremental(pub_zst.as_ref()), None);

    // 2. ZST wrapper spoofing `HeadingIdentifiers`.
    struct ZstSpoof(HeadingIdentifiers);
    impl Extension for ZstSpoof {
        fn name(&self) -> &str {
            self.0.name()
        }
        fn incremental(&self) -> Incremental {
            self.0.incremental()
        }
        fn as_any(&self) -> Option<&dyn Any> {
            self.0.as_any()
        }
        fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
            self.0.post_process(ctx);
        }
    }
    let zst_spoof: Arc<dyn Extension> = Arc::new(ZstSpoof(HeadingIdentifiers));
    assert_eq!(identify_builtin_incremental(zst_spoof.as_ref()), None);

    // 3. Offset-0 wrapper spoofing `HeadingIdentifiers`.
    struct OffsetZeroSpoof(HeadingIdentifiers, #[allow(dead_code)] u64);
    impl Extension for OffsetZeroSpoof {
        fn name(&self) -> &str {
            self.0.name()
        }
        fn incremental(&self) -> Incremental {
            self.0.incremental()
        }
        fn as_any(&self) -> Option<&dyn Any> {
            self.0.as_any()
        }
    }
    let off0_spoof: Arc<dyn Extension> = Arc::new(OffsetZeroSpoof(HeadingIdentifiers, 42));
    assert_eq!(identify_builtin_incremental(off0_spoof.as_ref()), None);

    // 4. Arc<dyn Extension> delegator trying to forward `as_any()` from real built-ins!
    struct ArcDelegator(Arc<dyn Extension>);
    impl Extension for ArcDelegator {
        fn name(&self) -> &str {
            self.0.name()
        }
        fn incremental(&self) -> Incremental {
            self.0.incremental()
        }
        fn as_any(&self) -> Option<&dyn Any> {
            self.0.as_any()
        }
        fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
            self.0.post_process(ctx);
        }
        fn render_override(
            &self,
            node: &CoreNode<'_>,
            children: &mut OverrideChildren<'_, '_>,
            out: &mut String,
        ) {
            self.0.render_override(node, children, out);
        }
        fn document_suffix(&self, out: &mut String) {
            self.0.document_suffix(out);
        }
    }
    let del_hid: Arc<dyn Extension> = Arc::new(ArcDelegator(zmark_ext::heading_identifiers()));
    let del_fn: Arc<dyn Extension> = Arc::new(ArcDelegator(zmark_ext::footnotes()));
    assert_eq!(identify_builtin_incremental(del_hid.as_ref()), None);
    assert_eq!(identify_builtin_incremental(del_fn.as_ref()), None);

    // Verify IncrementalDoc falls back cleanly (`fell_back_to_full = true`) on spoofed wrapper.
    let mut opts = Options::new();
    opts.extension(del_hid);
    let mut doc = IncrementalDoc::parse("# Hello\n\nWorld\n", opts.clone()).unwrap();
    let mut html = doc.html();
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        9..14,
        "Earth",
        "delegator fallback",
    );
    assert!(rep.fell_back_to_full);
}

#[test]
fn conservative_fallback_on_highlighter_and_stateful_render_hooks() {
    // 1. CodeHighlighter
    struct FakeHighlighter;
    impl CodeHighlighter for FakeHighlighter {
        fn highlight(&self, code: &str, language: &str) -> Option<String> {
            Some(format!("<span class=\"hl-{language}\">{code}</span>"))
        }
    }
    let mut opts_hl = Options::new();
    opts_hl.highlighter(Arc::new(FakeHighlighter));
    let mut doc_hl = IncrementalDoc::parse("```rs\nfn main() {}\n```\n", opts_hl.clone()).unwrap();
    let mut html_hl = doc_hl.html();
    let rep_hl = apply_and_verify_eager(
        &mut doc_hl,
        &opts_hl,
        &mut html_hl,
        9..13,
        "test",
        "highlighter fallback",
    );
    assert!(rep_hl.fell_back_to_full);

    // 2. Custom BlockLocal extension with `document_suffix` (stateful render hook).
    struct SuffixExt;
    impl Extension for SuffixExt {
        fn name(&self) -> &str {
            "custom_suffix"
        }
        fn incremental(&self) -> Incremental {
            Incremental::BlockLocal
        }
        fn document_suffix(&self, out: &mut String) {
            out.push_str("<footer>end</footer>\n");
        }
    }
    let mut opts_suf = Options::new();
    opts_suf.extension(Arc::new(SuffixExt));
    let mut doc_suf = IncrementalDoc::parse("hello\n", opts_suf.clone()).unwrap();
    let mut html_suf = doc_suf.html();
    assert!(html_suf.ends_with("<footer>end</footer>\n"));
    let rep_suf = apply_and_verify_eager(
        &mut doc_suf,
        &opts_suf,
        &mut html_suf,
        0..5,
        "world",
        "custom document_suffix fallback",
    );
    assert!(rep_suf.fell_back_to_full);

    // 3. Custom extension with `render_kinds`.
    struct RenderKindExt;
    impl Extension for RenderKindExt {
        fn name(&self) -> &str {
            "custom_render_kind"
        }
        fn incremental(&self) -> Incremental {
            Incremental::BlockLocal
        }
        fn render_kinds(&self) -> Vec<String> {
            vec!["paragraph".into()]
        }
        fn render_kind(
            &self,
            _node: &CoreNode<'_>,
            children: &mut OverrideChildren<'_, '_>,
            out: &mut String,
        ) -> bool {
            out.push_str("<p class=\"custom\">");
            while children.render_next(out) {}
            out.push_str("</p>\n");
            true
        }
    }
    let mut opts_rk = Options::new();
    opts_rk.extension(Arc::new(RenderKindExt));
    let mut doc_rk = IncrementalDoc::parse("hello\n", opts_rk.clone()).unwrap();
    let mut html_rk = doc_rk.html();
    assert!(html_rk.contains("class=\"custom\""));
    let rep_rk = apply_and_verify_eager(
        &mut doc_rk,
        &opts_rk,
        &mut html_rk,
        0..5,
        "hi",
        "render_kind fallback",
    );
    assert!(rep_rk.fell_back_to_full);

    // 4. Unused helper silence check for Extension trait methods.
    struct FullParseExt;
    impl Extension for FullParseExt {
        fn name(&self) -> &str {
            "full_parse_ext"
        }
        fn kinds(&self) -> Vec<KindDecl> {
            Vec::new()
        }
        fn option_decls(&self) -> Vec<OptionDecl> {
            Vec::new()
        }
        fn render(&self, _node: &ExtNode, _children: &[RenderedChild<'_>], _out: &mut String) {}
    }
    let mut opts_fp = Options::new();
    opts_fp.extension(Arc::new(FullParseExt));
    let mut doc_fp = IncrementalDoc::parse("a\n", opts_fp.clone()).unwrap();
    let mut html_fp = doc_fp.html();
    let rep_fp =
        apply_and_verify_eager(&mut doc_fp, &opts_fp, &mut html_fp, 0..1, "b", "FullParse");
    assert!(rep_fp.fell_back_to_full);
}

#[test]
fn cold_open_lazy_to_eager_transition_and_viewport_render() {
    let opts = opts_gfm_fn_hid();
    let s0 = build_multi_page_doc(40);
    let mut html = oracle(&s0, &opts).0;

    // Cold open WITHOUT calling `doc.html()`: direct `apply_edit_eager` must
    // materialize the base of `s0` first so patches apply cleanly to `oracle(s0)`!
    let mut doc = IncrementalDoc::parse(&s0, opts.clone()).unwrap();
    let pos = s0.find("Section 15").unwrap();
    let rep = doc.apply_edit_eager(pos..pos + 10, "Topic XV").unwrap();
    assert_splices_valid(&rep);
    rep.apply_to(&mut html);
    assert_eq!(html, oracle(&doc.source(), &opts).0);

    // Lazy edit -> viewport render -> lazy-to-eager transition!
    let lazy = doc.apply_edit_lazy(pos..pos + 8, "Chapter 15").unwrap();
    assert!(!lazy.fell_back_to_full);
    assert!(!lazy.dirty_block_ranges.is_empty());
    let viewport = doc.render_block_range(0..4);
    assert!(viewport.contains("Section 0"));

    let mut base_after_lazy = oracle(&doc.source(), &opts).0;
    let rep2 = doc.apply_edit_eager(0..12, "## Intro 0").unwrap();
    rep2.apply_to(&mut base_after_lazy);
    assert_eq!(base_after_lazy, oracle(&doc.source(), &opts).0);
}

#[test]
fn snapshot_restore_and_branch_revision_rejection() {
    let opts = opts_gfm_fn_hid();
    let s0 = build_multi_page_doc(30);
    let mut doc = IncrementalDoc::parse(&s0, opts.clone()).unwrap();
    let snap0 = doc.snapshot();
    assert_eq!(snap0.revision(), 0);
    assert!(doc.apply_patch_check(0).is_ok());

    let mut html = doc.html();
    let r1 = apply_and_verify_eager(&mut doc, &opts, &mut html, 0..12, "## Branch A", "edit 1");
    assert_eq!(r1.new_revision, 1);
    let r2 = apply_and_verify_eager(&mut doc, &opts, &mut html, 0..11, "## Branch B", "edit 2");
    assert_eq!(r2.new_revision, 2);

    // Restore snap0: revision MUST advance monotonically (> 2) so stale
    // pre-restore revisions 0, 1, 2 are ALL rejected!
    doc.restore(&snap0).unwrap();
    assert!(doc.revision() > 2);
    for stale in [0u64, 1, 2] {
        assert_eq!(
            doc.apply_patch_check(stale),
            Err(EditError::RevisionMismatch {
                expected: doc.revision(),
                found: stale,
            })
        );
    }
    assert_eq!(doc.source(), s0);
    assert_eq!(doc.html(), oracle(&s0, &opts).0);

    // New branch edit after restore works cleanly!
    let mut restored_html = doc.html();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut restored_html,
        0..12,
        "## Branch C",
        "branch edit after restore",
    );
}

#[test]
fn fallible_edit_errors_leave_doc_unchanged() {
    let mut opts = opts_gfm_fn_hid();
    opts.max_input_bytes(128);
    let initial = "Hello 🦀 world!\n\nSecond paragraph.\n";
    let mut doc = IncrementalDoc::parse(initial, opts.clone()).unwrap();
    let base_html = doc.html();
    let base_rev = doc.revision();

    // 1. OutOfBounds byte range
    #[allow(clippy::reversed_empty_ranges)]
    let inverted = 10..5;
    assert!(matches!(
        doc.apply_edit_eager(inverted, "x"),
        Err(EditError::OutOfBounds { .. })
    ));
    assert!(matches!(
        doc.apply_edit_eager(0..999, "x"),
        Err(EditError::OutOfBounds { .. })
    ));

    // 2. InvalidUtf8Boundary (inside 4-byte emoji `🦀` at byte 6..10)
    assert_eq!(
        doc.apply_edit_eager(7..8, "x"),
        Err(EditError::InvalidUtf8Boundary { offset: 7 })
    );

    // 3. InvalidUtf16SurrogateBoundary (emoji `🦀` is UTF-16 units 6..8, so 7 splits surrogate!)
    assert_eq!(
        doc.apply_edit_utf16_eager(7..8, "x"),
        Err(EditError::InvalidUtf16SurrogateBoundary { offset: 7 })
    );
    assert_eq!(
        doc.apply_edit_utf16_lazy(7..8, "x"),
        Err(EditError::InvalidUtf16SurrogateBoundary { offset: 7 })
    );

    // 4. InputTooLarge
    assert!(matches!(
        doc.apply_edit_eager(0..0, &"a".repeat(200)),
        Err(EditError::InputTooLarge { .. })
    ));

    // Document must be 100% untouched!
    assert_eq!(doc.revision(), base_rev);
    assert_eq!(doc.source(), initial);
    assert_eq!(doc.html(), base_html);

    // Valid UTF-16 edit replacing `🦀` (UTF-16 range 6..8) works!
    let mut html = base_html;
    let rep = doc.apply_edit_utf16_eager(6..8, "Rust").unwrap();
    rep.apply_to(&mut html);
    assert_eq!(doc.source(), "Hello Rust world!\n\nSecond paragraph.\n");
    assert_eq!(html, oracle(&doc.source(), &opts).0);
}

#[test]
fn reference_expansion_budget_bomb_replays_exact_document_order() {
    let opts = Options::new();
    let big_url = format!("https://example.com/{}", "a".repeat(20_000));
    let mut initial = String::new();
    for i in 0..8 {
        initial.push_str(&format!("Link {i}: [b].\n\n"));
    }
    initial.push_str(&format!("[b]: {big_url}\n"));
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);

    // Edit one link so budget cap is re-evaluated cleanly in exact document order.
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..6,
        "First ",
        "budget capped doc edit",
    );

    // Now start UN-capped, then grow `[b]` past 100_000 bytes via an edit!
    let mut init2 = String::new();
    for i in 0..40 {
        init2.push_str(&format!("Item {i}: [b].\n\n"));
    }
    init2.push_str("[b]: https://example.com/short\n");
    let mut doc2 = IncrementalDoc::parse(&init2, opts.clone()).unwrap();
    let mut html2 = doc2.html();
    let url_pos = doc2.source().find("https://example.com/short").unwrap();
    apply_and_verify_eager(
        &mut doc2,
        &opts,
        &mut html2,
        url_pos..url_pos + "https://example.com/short".len(),
        &format!("https://example.com/{}", "z".repeat(5_000)),
        "trip 100 KiB expansion budget via edit",
    );
}

#[test]
fn source_pinning_95_percent_delete_and_100_snapshots_retention() {
    let opts = opts_gfm_fn_hid();
    let initial = build_multi_page_doc(400);
    let initial_bytes = initial.len();
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let _ = doc.html();

    // Delete 95% of the document.
    let keep = initial_bytes / 20;
    let mut cut = keep;
    while !initial.is_char_boundary(cut) {
        cut += 1;
    }
    let _ = doc.apply_edit_eager(cut..initial_bytes, "").unwrap();
    assert_eq!(doc.source_bytes(), cut);
    assert!(doc.unique_live_bytes() < initial_bytes * 4);

    // 100 snapshots across 100 single-char edits on a multi-page doc.
    let mut doc2 = IncrementalDoc::parse(&initial, opts).unwrap();
    let _ = doc2.html();
    let base_live = doc2.unique_live_bytes();
    let mut snaps = Vec::with_capacity(100);
    let mid = initial.find("Section 200").unwrap();
    for i in 0..100 {
        snaps.push(doc2.snapshot());
        let ch = if i % 2 == 0 { "X" } else { "Y" };
        let _ = doc2.apply_edit_eager(mid..mid + 1, ch).unwrap();
    }
    let snap_refs: Vec<_> = snaps.iter().collect();
    let total_live = doc2.unique_live_bytes_with_snapshots(&snap_refs);
    let marginal = total_live.saturating_sub(base_live);
    assert!(
        marginal <= 1_500_000,
        "100 normal-page snapshots added {marginal} B > 1.5 MiB"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]

    #[test]
    fn random_multi_edit_sequences_match_oracle_gfm_fn_hid(
        edits in prop::collection::vec((0usize..5000, 0usize..80, 0u8..12), 1..15)
    ) {
        let opts = opts_gfm_fn_hid();
        let initial = format!(
            "# Alpha\n\nIntro [r1] and [^f1].\n\n{}\n# Alpha\n\n# Alpha-1\n\n[r1]: https://example.com/1\n\n[^f1]: Note one.\n",
            build_multi_page_doc(18)
        );
        let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
        let mut html = doc.html();

        let snippets = [
            "plain ",
            "\n\n# Alpha\n\n",
            "\n---\n",
            "\n| a | b |\n| - | - |\n| 1 | 2 |\n\n",
            "\n[r1]: https://example.com/new\n",
            "[^f1]",
            "\n[^f2]: Extra note.\n",
            " [outer [inner]] ",
            "\n```\ncode\n",
            "\n```\n\n",
            "🦀",
            "",
        ];

        for (step, (raw_start, raw_len, snip_idx)) in edits.into_iter().enumerate() {
            let src = doc.source();
            if src.is_empty() {
                apply_and_verify_eager(&mut doc, &opts, &mut html, 0..0, "# Seed\n\n", "reseed");
                continue;
            }
            let mut start = raw_start % (src.len() + 1);
            while start > 0 && !src.is_char_boundary(start) {
                start -= 1;
            }
            let mut end = (start + (raw_len % 64)).min(src.len());
            while end < src.len() && !src.is_char_boundary(end) {
                end += 1;
            }
            let inserted = snippets[(snip_idx as usize) % snippets.len()];
            apply_and_verify_eager(
                &mut doc,
                &opts,
                &mut html,
                start..end,
                inserted,
                &format!("proptest step {step}"),
            );
        }
    }

    #[test]
    fn random_multi_edit_sequences_all_builtins_eager_and_lazy(
        edits in prop::collection::vec((0usize..5000, 0usize..64, 0u8..14, any::<bool>()), 1..12)
    ) {
        let mut opts = Options::new();
        for ext in zmark_ext::by_name("all").unwrap() {
            opts.extension(ext);
        }
        let initial = format!(
            "---\ntitle: demo\n---\n\n# Top\n\nTerm\n: Def with $x$ and ==hi== and [[W|L]] and \"quotes\"[^1].\n\n{}\n[^1]: Note with [ref][k].\n\n[k]: https://example.com/k\n",
            build_multi_page_doc(16)
        );
        let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
        let mut html = doc.html();

        let snippets = [
            "word ",
            "\n: def item\n\n",
            "\n---\n",
            "\n---\r\n",
            "\n# Top\n\n",
            "[^1]",
            "\n[^2]: Second.\n",
            "\n[k]: https://example.com/k2\n",
            " $a+b$ ",
            " ==mark== ",
            " [[Page|Text]] ",
            " \"smart\" --- ",
            "\n```\n",
            "",
        ];

        let mut synced_html = true;
        for (step, (raw_start, raw_len, snip_idx, use_lazy)) in edits.into_iter().enumerate() {
            let src = doc.source();
            if src.is_empty() {
                if !synced_html {
                    html = doc.html();
                    synced_html = true;
                }
                apply_and_verify_eager(&mut doc, &opts, &mut html, 0..0, "# Seed\n\n", "all reseed");
                continue;
            }
            let mut start = raw_start % (src.len() + 1);
            while start > 0 && !src.is_char_boundary(start) {
                start -= 1;
            }
            let mut end = (start + (raw_len % 48)).min(src.len());
            while end < src.len() && !src.is_char_boundary(end) {
                end += 1;
            }
            let inserted = snippets[(snip_idx as usize) % snippets.len()];
            if use_lazy {
                let _ = doc.apply_edit_lazy(start..end, inserted).unwrap();
                synced_html = false;
                let (exp_html, exp_probs) = oracle(&doc.source(), &opts);
                assert_eq!(doc.problems(), exp_probs, "all lazy step {step} problems");
                // Occasionally check viewport rendering & full html.
                if step % 3 == 0 {
                    let _ = doc.render_block_range(0..4);
                    assert_eq!(doc.html(), exp_html, "all lazy step {step} html");
                    html = exp_html;
                    synced_html = true;
                }
            } else {
                if !synced_html {
                    html = oracle(&doc.source(), &opts).0;
                    synced_html = true;
                }
                apply_and_verify_eager(
                    &mut doc,
                    &opts,
                    &mut html,
                    start..end,
                    inserted,
                    &format!("all eager step {step}"),
                );
            }
        }
    }
}

#[test]
fn byte_0_bom_indirect_page_0_reparse_via_link_def() {
    // Regression test for byte-0 UTF-8 BOM on page 0 without front matter when
    // page 0 is reparsed indirectly via `LinkDefIndex` invalidation from a
    // later page.
    let mut src = String::from("\u{feff}## [x][r]\n\n");
    for i in 0..45 {
        src.push_str(&format!(
            "Paragraph {i} with [r] and filler prose to span multiple pages.\n\n"
        ));
    }
    src.push_str("[r]: /dest \"title\"\n");

    let opts = Options::new();
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    assert!(doc.page_count() >= 2);
    let mut html = doc.html();
    assert!(
        html.starts_with("<h2><a href=\"/dest\" title=\"title\">x</a></h2>\n"),
        "initial byte-0 BOM heading mismatch: {html:?}"
    );
    assert_eq!(html, oracle(&src, &opts).0);

    // Edit `[r]: /dest "title"` on the LAST page -> triggers indirect reparse
    // of page 0 (`*new_lidx == 0`) with `starts_with_prologue == false`!
    let pos = doc.source().rfind("/dest").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 5,
        "/updated",
        "bom indirect page-0 link-def edit",
    );
    assert!(
        html.starts_with("<h2><a href=\"/updated\" title=\"title\">x</a></h2>\n"),
        "byte-0 BOM must still be stripped on indirect page-0 reparse"
    );

    // Also test lazy edit -> snapshot -> restore -> eager edit deleting `[r]`.
    let snap = doc.snapshot();
    let def_pos = doc.source().rfind("[r]:").unwrap();
    let def_end = doc.source().len();
    let _ = doc.apply_edit_lazy(def_pos..def_end, "").unwrap();
    assert_eq!(doc.html(), oracle(&doc.source(), &opts).0);
    assert!(doc.html().starts_with("<h2>[x][r]</h2>\n"));

    doc.restore(&snap).unwrap();
    let mut restored_html = doc.html();
    assert_eq!(restored_html, oracle(&doc.source(), &opts).0);
    let def_pos2 = doc.source().rfind("[r]:").unwrap();
    let def_end2 = doc.source().len();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut restored_html,
        def_pos2..def_end2,
        "",
        "bom indirect page-0 delete after restore",
    );
    assert!(restored_html.starts_with("<h2>[x][r]</h2>\n"));
}

#[test]
fn fn_body_single_li_footer_splice_and_unchanged_para_skips_footer() {
    let opts = opts_gfm_fn_hid();
    let mut src = String::new();
    for i in 0..80 {
        src.push_str(&format!(
            "## Section {i}\n\nParagraph {i} with `code_{i}` and [link][r{i}] and [^t{i}].\n\n[r{i}]: https://example.com/{i} \"Title {i}\"\n\n[^t{i}]: Footnote body {i} details.\n\n"
        ));
    }
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    assert!(doc.page_count() >= 4);
    let mut html = doc.html();
    assert_eq!(html, oracle(&src, &opts).0);

    // 1. Edit a paragraph on a page that ALSO holds footnote definitions:
    //    `footer_patch` MUST be `None` (zero footer eviction/rebuild!).
    let para_pos = doc.source().find("Paragraph 40 with").unwrap() + 10;
    let rep_para = doc.apply_edit_eager(para_pos..para_pos + 2, "4X").unwrap();
    assert!(
        rep_para.footer_patch.is_none(),
        "paragraph edit on a page with unchanged footnote defs must not dirty footer"
    );
    rep_para.apply_to(&mut html);
    assert_eq!(html, oracle(&doc.source(), &opts).0);
    assert_eq!(doc.html(), html);

    // 2. Edit a SINGLE footnote definition's body: `footer_patch` MUST splice
    //    ONLY that single `<li>` (NOT the whole `<section class="footnotes">`)!
    let fn_pos = doc.source().find("Footnote body 40").unwrap() + 9;
    let rep_fn = doc.apply_edit_eager(fn_pos..fn_pos + 4, "text").unwrap();
    let fp = rep_fn
        .footer_patch
        .as_ref()
        .expect("fn_body edit must produce a footer_patch");
    assert!(
        fp.new_html.len() < 256 && !fp.new_html.contains("</section>"),
        "expected single-<li> footer splice, got {} B: {:?}",
        fp.new_html.len(),
        fp.new_html
    );
    rep_fn.apply_to(&mut html);
    assert_eq!(html, oracle(&doc.source(), &opts).0);
    assert_eq!(doc.html(), html);
}

#[test]
fn lazy_fn_label_prefix_resumable_viewport_and_snapshot_restore() {
    let opts = opts_gfm_fn_hid();
    let mut src = String::new();
    for i in 0..120 {
        src.push_str(&format!(
            "## Section {i}\n\nParagraph {i} with [^t{i}].\n\n[^t{i}]: Body {i}.\n\n"
        ));
    }
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    assert!(doc.page_count() >= 5);
    let _ = doc.html();

    // Edit an early footnote reference label lazily (`[^t2]` -> `[^tMISSING]`).
    let ref_pos = doc.source().find("[^t2]").unwrap();
    let lazy_rep = doc
        .apply_edit_lazy(ref_pos + 3..ref_pos + 4, "MISSING")
        .unwrap();
    assert!(lazy_rep.footer_dirty);
    assert!(!lazy_rep.dirty_block_ranges.is_empty());

    // `problems()` must report the broken ref immediately even while numbering
    // is deferred!
    let (exp_html, exp_probs) = oracle(&doc.source(), &opts);
    assert_eq!(doc.problems(), exp_probs);

    // Viewport render must compute prefix numbering and emit exact HTML for the
    // visible prefix.
    let vp = doc.render_block_range(0..15);
    assert!(
        vp.contains("[^tMISSING]"),
        "viewport must render unresolved literal ref"
    );
    assert!(
        vp.contains("id=\"fnref-t3\" data-footnote-ref>3</a>"),
        "subsequent footnote ref ix must shift from 4 to 3 in viewport: {vp}"
    );

    // Snapshot while numbering is still partially deferred, mutate further,
    // restore, and verify both `html()` and subsequent eager edits match oracle!
    let snap = doc.snapshot();
    let later_pos = doc.source().find("Paragraph 80").unwrap();
    let _ = doc
        .apply_edit_lazy(later_pos..later_pos + 9, "Changed")
        .unwrap();
    assert_eq!(doc.html(), oracle(&doc.source(), &opts).0);

    doc.restore(&snap).unwrap();
    assert_eq!(doc.problems(), exp_probs);
    let mut restored_html = doc.html();
    assert_eq!(restored_html, exp_html);

    let ref_pos2 = doc.source().find("[^tMISSING]").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut restored_html,
        ref_pos2 + 3..ref_pos2 + 10,
        "2",
        "restore lazy fn_label back to resolved",
    );
}

#[test]
fn delete_95_percent_reclaims_index_and_scratch_memory() {
    let opts = opts_gfm_fn_hid();
    let mut src = String::with_capacity(1_100_000);
    for i in 0..2916 {
        src.push_str(&format!(
            "## Section {i}\n\nParagraph {i} discussing *details* and `code_{i}` with [link][r{i}] and [^t{i}] plus extra prose.\n\n[r{i}]: https://example.com/{i} \"Title {i}\"\n\n[^t{i}]: Footnote body {i} details.\n\n"
        ));
    }
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    let _ = doc.html();
    let keep = src.len() / 20;
    let mut cut = keep;
    while !src.is_char_boundary(cut) {
        cut -= 1;
    }
    let _ = doc.apply_edit_eager(cut..src.len(), "").unwrap();
    let live = doc.unique_live_bytes();
    assert!(
        live <= 650 * 1024,
        "95% delete unique_live_bytes must stay <= 650 KiB, got {live} B"
    );
    assert_eq!(doc.html(), oracle(&doc.source(), &opts).0);
}

#[test]
fn nested_footnote_def_inside_tasklist_and_containers_matches_oracle() {
    let opts = opts_gfm_fn_hid();

    // Exact minimal fuzz reproducer: tasklist item followed by nested footnote def.
    let repro =
        "\u{feff}a\n\n\n---\n+++|---|---|<script>\r\n- [x] task\n\t[^t0]: /url😀\n\n> q中文\n";
    let (exp_html, exp_probs) = oracle(repro, &opts);
    let mut doc = IncrementalDoc::parse(repro, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(
        html, exp_html,
        "cold open mismatch on nested fn def in tasklist"
    );
    assert_eq!(doc.problems(), exp_probs);

    // Edit to reference `[^t0]`, then toggle checkbox, then edit in blockquote.
    let end = doc.source().len();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        end..end,
        "\nRef [^t0].\n",
        "reference nested fn def inside tasklist",
    );
    let box_pos = doc.source().find("[x]").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        box_pos..box_pos + 3,
        "[ ]",
        "toggle tasklist checkbox with nested fn def",
    );

    // Also test plain list item, loose tasklist item, and blockquote with nested footnote defs.
    let cases = [
        "- [x] task\n\t[^f1]: body\n\nUse [^f1].\n",
        "- [ ] loose\n\n\t[^f1]: body\n\n- [x] second\n",
        "- plain item\n\t[^f1]: body\n\nUse [^f1].\n",
        "> quote\n>\n> [^f1]: body\n\nUse [^f1].\n",
        "- [x] task\n\t[^f1]: body\n\t\n\tsecond para\n",
    ];
    for case in cases {
        let mut d = IncrementalDoc::parse(case, opts.clone()).unwrap();
        let (eh, ep) = oracle(case, &opts);
        assert_eq!(d.html(), eh, "case mismatch: {case:?}");
        assert_eq!(d.problems(), ep, "case problems mismatch: {case:?}");
    }
}

#[test]
fn direct_renderer_gfm_blocks_and_inlines_match_oracle_byte_for_byte() {
    let mut opts = opts_gfm_fn_hid();
    opts.set_extension_option(
        "heading_identifiers",
        zmark_ext::heading_identifiers::HeadingIdentifiers::ID_PREFIX,
        OptionValue::String("sec-".to_owned()),
    )
    .unwrap();
    opts.set_extension_option(
        "footnotes",
        zmark_ext::footnotes::ID_PREFIX,
        OptionValue::String("note-".to_owned()),
    )
    .unwrap();

    let initial = concat!(
        "# Top Heading *em* ~~strike~~ `code`\n\n",
        "> Blockquote with **strong** and ~~del~~.\n>\n> > Nested quote\n>\n> - tight a\n> - tight b\n\n",
        "1. [x] ordered task 1\n2. [ ] ordered task 2\n   - nested plain\n   - [X] nested checked\n\n",
        "5. Loose item one\n\n   Second paragraph in loose item.\n\n6. Loose item two\n\n",
        "- [x] Loose task\n\n  Second paragraph in loose task.\n\n- [ ] Empty-ish\n\n",
        "```rust extra-info\nfn main() { println!(\"<a & b>\"); }\n```\n\n",
        "```language-js\nconst x = 1 < 2;\n```\n\n",
        "    indented code block\n    line 2\n\n",
        "| Left | Center | Right | Plain |\n",
        "| :--- | :---: | ---: | --- |\n",
        "| ~~a~~ | `b` | [c][r1] | [^f1] |\n",
        "| *d* | **e** | x\\|y | |\n\n",
        "| Header Only | Col 2 |\n| --- | --- |\n\n",
        "---\n\n",
        "[r1]: https://example.com/r1 \"Title 1\"\n\n",
        "[^f1]: Footnote body with ~~strike~~ and `code`.\n",
    );

    let mut doc = IncrementalDoc::parse(initial, opts.clone()).unwrap();
    let (exp_html, exp_probs) = oracle(initial, &opts);
    let mut html = doc.html();
    assert_eq!(html, exp_html, "direct renderer cold-open mismatch");
    assert_eq!(doc.problems(), exp_probs);

    // Edit inside table, inside tasklist, inside code block, and inside blockquote.
    let p1 = doc.source().find("~~a~~").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        p1..p1 + 5,
        "~~updated~~",
        "edit strikethrough inside table cell",
    );
    let p2 = doc.source().find("[x] ordered task 1").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        p2..p2 + 3,
        "[ ]",
        "toggle ordered tasklist checkbox",
    );
    let p3 = doc.source().find("fn main()").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        p3..p3 + 9,
        "fn run()",
        "edit fenced code block",
    );
    let p4 = doc.source().find("Nested quote").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        p4..p4 + 12,
        "Updated quote",
        "edit nested blockquote",
    );
}

#[test]
fn steady_state_1000_chained_edits_with_tables_and_lists_stay_exact() {
    let opts = opts_gfm_fn_hid();
    let mut src = String::new();
    for i in 0..40 {
        src.push_str(&format!(
            "## Section {i}\n\nParagraph {i} with ~~old~~, [link][r{i}], and [^t{i}].\n\n- [x] task {i}\n- item {i}\n\n> quote {i}\n\n| A | B |\n| :--- | ---: |\n| {i} | ok |\n\n[r{i}]: https://example.com/{i}\n\n[^t{i}]: Note {i}.\n\n"
        ));
    }
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    let mut html = doc.html();
    let target = doc.source().find("Paragraph 20").unwrap() + 10;
    let mut cur = b'0';
    for _ in 0..200 {
        let next = if cur == b'0' { b'1' } else { b'0' };
        let s = std::str::from_utf8(std::slice::from_ref(&next)).unwrap();
        let rep = doc.apply_edit_eager(target..target + 1, s).unwrap();
        rep.apply_to(&mut html);
        cur = next;
    }
    assert_eq!(html, oracle(&doc.source(), &opts).0);
    assert_eq!(doc.html(), html);
}

#[test]
fn heading_slug_change_during_orphan_footnote_mode_refreshes_on_exit() {
    let opts = opts_gfm_fn_hid();
    let initial = format!(
        "# Alpha\n\nIntro [r1] and [^f1].\n\n{}\n# Alpha\n\n# Alpha-1\n\n[r1]: https://example.com/1\n\n[^f1]: Note one.\n",
        build_multi_page_doc(18)
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();

    // Enter orphan footnote mode via duplicate `[^f2]:` definitions.
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..0,
        "\n[^f2]: First orphan.\n\n",
        "add first f2 def",
    );
    let mid = doc.source().find("Paragraph 7").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        mid..mid,
        "\n[^f2]: Second winner.\n\n",
        "enter orphan mode with duplicate f2 def",
    );

    // Mutate `# Alpha` on page 0 WHILE in orphan mode so page 1's `# Alpha`
    // and `# Alpha-1` slugs shift (`alpha-1 -> alpha`, `alpha-1-1 -> alpha-1`).
    let alpha_pos = doc.source().find("# Alpha").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        alpha_pos + 7..alpha_pos + 7,
        "plain",
        "rename first Alpha while in orphan mode",
    );

    // Exit orphan mode by deleting the duplicate `[^f2]:` definition.
    let dup_pos = doc.source().find("[^f2]: First orphan.").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        dup_pos..dup_pos + "[^f2]: First orphan.".len(),
        "",
        "exit orphan mode and refresh page-1 cached heading slugs",
    );
}

#[test]
fn front_matter_crlf_closer_formed_by_deletion_and_partial_seam() {
    let mut opts = Options::new();
    opts.extension(zmark_ext::front_matter());

    // Deletion counterexample: deleting `x` in `---x\r\n` on a later
    // page assembles a higher-priority CRLF closer superseding the LF closer!
    let initial = format!(
        "---\ntitle: a\n---\n\n{}\n---x\r\n\ntail\n",
        build_multi_page_doc(35)
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);

    let x_pos = doc.source().rfind("---x\r\n").unwrap() + 3;
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        x_pos..x_pos + 1,
        "",
        "deletion assembles CRLF closer",
    );
    assert!(rep.fell_back_to_full);

    // Partial delimiter insertion (`--` + `-\r\n`) on a later page.
    let init2 = format!(
        "---\ntitle: a\n---\n\n{}\n--\r\n\ntail\n",
        build_multi_page_doc(35)
    );
    let mut doc2 = IncrementalDoc::parse(&init2, opts.clone()).unwrap();
    let mut html2 = doc2.html();
    let seam = doc2.source().rfind("--\r\n").unwrap() + 2;
    let rep2 = apply_and_verify_eager(
        &mut doc2,
        &opts,
        &mut html2,
        seam..seam,
        "-",
        "single hyphen completes CRLF closer",
    );
    assert!(rep2.fell_back_to_full);

    // Partial CR insertion (`---` + `\r` right before `\n`) on a later page.
    let init3 = format!(
        "---\ntitle: a\n---\n\n{}\n---\n\ntail\n",
        build_multi_page_doc(35)
    );
    let mut doc3 = IncrementalDoc::parse(&init3, opts.clone()).unwrap();
    let mut html3 = doc3.html();
    let cr_pos = doc3.source().rfind("\n---\n").unwrap() + 4;
    let rep3 = apply_and_verify_eager(
        &mut doc3,
        &opts,
        &mut html3,
        cr_pos..cr_pos,
        "\r",
        "single CR upgrades LF closer to CRLF closer",
    );
    assert!(rep3.fell_back_to_full);
}

#[test]
fn lazy_remote_link_def_shifts_intervening_cached_footnote_numbers() {
    let opts = opts_gfm_fn_hid();
    let initial = format!(
        "First [^a][r].\n\n{}\nSecond [^b].\n\n{}\n[^a]: Alpha note.\n\n[^b]: Beta note.\n\n{}\nTail paragraph.\n",
        build_multi_page_doc(24),
        build_multi_page_doc(24),
        build_multi_page_doc(24),
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 5);
    let initial_html = doc.html();
    assert_eq!(initial_html, oracle(&initial, &opts).0);
    assert!(initial_html.contains("id=\"fnref-b\" data-footnote-ref>2</a>"));

    // Lazily add `[r]: https://example.com/r` at EOF -> page 0's `[^a][r]`
    // turns into an ordinary link, shifting intervening page's `[^b]` from 2 -> 1!
    let eof = doc.source().len();
    let lazy_rep = doc
        .apply_edit_lazy(eof..eof, "\n[r]: https://example.com/r\n")
        .unwrap();
    assert!(lazy_rep.footer_dirty);
    assert!(!lazy_rep.dirty_block_ranges.is_empty());

    // Locate the block index of `Second [^b].` and verify viewport render
    // reflects the shifted footnote number `1` (NOT stale `2`!).
    let second_b_block = doc.block_count() / 3;
    let vp = doc.render_block_range(0..second_b_block + 40);
    assert!(
        vp.contains("id=\"fnref-b\" data-footnote-ref>1</a>"),
        "intervening page viewport must update [^b] from 2 to 1: {vp}"
    );
    assert!(
        !vp.contains("id=\"fnref-b\" data-footnote-ref>2</a>"),
        "intervening page must not retain stale [^b] number 2"
    );

    // Full HTML matches oracle.
    let (exp_html, exp_probs) = oracle(&doc.source(), &opts);
    let mut html = doc.html();
    assert_eq!(html, exp_html);
    assert_eq!(doc.problems(), exp_probs);

    // Subsequent eager edit on the tail page reconstructs exact oracle HTML!
    let tail_pos = doc.source().find("Tail paragraph.").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        tail_pos..tail_pos + 4,
        "Last",
        "eager edit after lazy remote footnote shift",
    );
}

#[test]
fn same_page_id_indirect_reparse_updates_active_footer_patch() {
    let opts = opts_gfm_fn_hid();
    let initial = format!(
        "See [^a].\n\n[^a]: Body [^missing][r].\n\n{}\nTail line.\n",
        build_multi_page_doc(40)
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);

    // Add `[r]: https://example.com/r` at EOF -> page 0 is indirectly reparsed
    // retaining the same `PageId`; `[^missing][r]` inside `[^a]` turns into a link
    // so `footer_patch` MUST be emitted and `doc.html()` MUST match oracle!
    let eof = doc.source().len();
    let rep_add = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        "\n[r]: https://example.com/r\n",
        "add EOF [r] mutating active footnote def on same PageId",
    );
    assert!(
        rep_add.footer_patch.is_some(),
        "active footer entry evicted on same-PageId indirect reparse must emit footer_patch"
    );
    assert!(html.contains("<a href=\"https://example.com/r\">^missing</a>"));

    // Inverse: remove `[r]: https://example.com/r` at EOF -> turns back into
    // literal `[^missing][r]` in the footer!
    let def_pos = doc.source().rfind("[r]:").unwrap();
    let def_end = doc.source().len();
    let rep_del = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        def_pos..def_end,
        "",
        "remove EOF [r] restoring unresolved [^missing][r] in active footer",
    );
    assert!(
        rep_del.footer_patch.is_some(),
        "inverse: footer_patch must be emitted"
    );
    assert!(html.contains("[^missing][r]"));
}

#[test]
fn probe_cap_pre_scan_giant_next_line_and_streaming_fallback() {
    let opts = opts_gfm_fn_hid();
    // Place a > 64 KiB single line at the start of page 1 so lookahead scan
    // MUST reject via `first_line_len_bounded` and enter sequential streaming fallback.
    let giant_line = format!("{}\n\n", "x".repeat(80_000));
    let initial = format!(
        "{}\n{giant_line}{}\n",
        build_multi_page_doc(18),
        build_multi_page_doc(24)
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);

    // Edit on the page right before the giant line.
    let pos = doc.source().find("Paragraph 17").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 9,
        "Updated",
        "edit before >64 KiB first line on next_page",
    );
}

#[test]
fn linear_splice_coalescing_many_in_page_refs_and_index_caps() {
    let opts = opts_gfm_fn_hid();

    // 1. Single paragraph with 1,000 inline footnote refs (tests O(N) monotonic
    //    cursor in `try_render_body_html_direct`) + 600 duplicate headings
    //    and 600 duplicate link defs (tests `K_INDEX_CAP` & `SLUG_WORK_CAP`).
    let mut src = String::new();
    for i in 0..600 {
        src.push_str(&format!(
            "# Dup\n\nPara {i} [dup].\n\n[dup]: https://example.com/{i}\n\n"
        ));
    }
    src.push_str("Many refs:");
    for i in 0..800 {
        src.push_str(&format!(" [^f{}]", i % 5));
    }
    src.push_str(".\n\n");
    for i in 0..5 {
        src.push_str(&format!("[^f{i}]: Note {i}.\n\n"));
    }
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&src, &opts).0);

    // Edit first `# Dup` -> trips `SLUG_WORK_CAP` (600 > 512) linear fallback!
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..5,
        "# Unique",
        "slug work cap linear fallback",
    );

    // Edit first `[dup]:` -> trips `K_INDEX_CAP` (600 > 512) linear fallback!
    let dpos = doc.source().find("[dup]: https://example.com/0").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        dpos..dpos + "[dup]: https://example.com/0".len(),
        "[dup]: https://example.com/changed",
        "link def & reverse-edge cap linear fallback",
    );

    // Edit inside the 800-ref paragraph (> K_INDEX_CAP): must preserve
    // untouched cached footer entries on other pages and emit no spurious footer_patch!
    let mpos = doc.source().find("Many refs:").unwrap();
    let rep_many = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        mpos..mpos + 4,
        "Lots",
        "direct renderer monotonic cursor with 800 refs",
    );
    assert!(
        rep_many.footer_patch.is_none(),
        "overflowing K_INDEX_CAP on a def-free high-ref page must not evict untouched footer"
    );
}

#[test]
fn foreign_snapshot_restore_rejected_without_mutation() {
    let mut opts_allow = Options::new();
    opts_allow.raw_html(zmark_core::extension::RawHtml::Allow);
    let mut opts_escape = Options::new();
    opts_escape.raw_html(zmark_core::extension::RawHtml::Escape);

    let src = "Hello\n\n<div>raw</div>\n";
    let mut doc_allow = IncrementalDoc::parse(src, opts_allow).unwrap();
    let allow_html = doc_allow.html();
    assert!(allow_html.contains("<div>raw</div>"));
    let snap_allow = doc_allow.snapshot();

    let mut doc_escape = IncrementalDoc::parse(src, opts_escape.clone()).unwrap();
    let rev_before = doc_escape.revision();
    assert_eq!(
        doc_escape.restore(&snap_allow),
        Err(EditError::ForeignSnapshot)
    );
    assert_eq!(doc_escape.revision(), rev_before);
    assert_eq!(doc_escape.source(), src);
    let esc_html = doc_escape.html();
    assert!(esc_html.contains("&lt;div&gt;raw&lt;/div&gt;"));
    assert_eq!(esc_html, oracle(src, &opts_escape).0);
}

#[test]
fn forced_replay_after_giant_deletion_releases_old_page_in_scratch() {
    let opts = Options::new();
    let big_url = format!("https://example.com/{}", "a".repeat(25_000));
    let giant_block = format!("{}\n\n", "g".repeat(200_000));
    let mut initial = String::new();
    for i in 0..8 {
        initial.push_str(&format!("Link {i}: [b].\n\n"));
    }
    initial.push_str(&giant_block);
    initial.push_str(&format!("[b]: {big_url}\n"));

    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&initial, &opts).0);

    // Delete the 200 KiB block while `any_ref_capped()` forces `NeedFullReplay`!
    let g_start = doc.source().find(&"g".repeat(100)).unwrap();
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        g_start..g_start + giant_block.len(),
        "",
        "delete giant block triggering early NeedFullReplay",
    );
    assert!(rep.fell_back_to_full);
    drop(rep);
    assert!(doc.source_bytes() < 30_000);
    assert!(doc.unique_live_bytes() < 150_000);
}

#[test]
fn boundary_problem_and_strict_forward_closure() {
    let opts = opts_gfm_fn_hid();
    let initial = format!(
        "{}\nBroken ref right before boundary [^nope].\n\n{}\n",
        build_multi_page_doc(16),
        build_multi_page_doc(20)
    );
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    let (exp_h, exp_p) = oracle(&initial, &opts);
    assert_eq!(html, exp_h);
    assert_eq!(doc.problems(), exp_p);

    let pos = doc.source().find("Broken ref").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 6,
        "Edited",
        "N4 edit block with problem at partition boundary",
    );
}

#[test]
fn deferred_cursor_survives_preceding_page_split_merge_and_direct_eager() {
    let opts = opts_gfm_fn_hid();
    let initial = format!(
        "Intro paragraph.\n\nFirst [^a][r].\n\n{}\nSecond [^b].\n\n{}\n[^a]: Alpha note.\n\n[^b]: Beta note.\n\n{}\nTail paragraph.\n",
        build_multi_page_doc(20),
        build_multi_page_doc(24),
        build_multi_page_doc(24),
    );

    // Subcase 1: Preceding page split after deferred footnote numbering — lazy
    // EOF `[r]:` -> partial viewport render advancing `numbering_resume_leaf` ->
    // lazy insert of 32 paragraphs at byte 0 splitting page 0 -> `html()` MUST
    // NOT double-count `[^b]` (no spurious `fnref-b-2` backlink!).
    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert!(doc.page_count() >= 5);
    let _ = doc.html();

    let eof = doc.source().len();
    let lazy_add = doc
        .apply_edit_lazy(eof..eof, "\n[r]: https://example.com/r\n")
        .unwrap();
    assert!(lazy_add.footer_dirty);
    assert!(!lazy_add.dirty_block_ranges.is_empty());

    // Render partial viewport covering page 0..=2 (NOT EOF!), advancing
    // `numbering_resume_leaf` past `Second [^b].`.
    let vp = doc.render_block_range(0..35);
    assert!(vp.contains("id=\"fnref-b\" data-footnote-ref>1</a>"));

    // Now lazily insert 32 plain paragraphs at byte 0 (splitting page 0 with
    // zero footnotes in the edited window!).
    let mut split_prefix = String::new();
    for i in 0..32 {
        split_prefix.push_str(&format!(
            "Split prefix paragraph {i:02} with ordinary text.\n\n"
        ));
    }
    let pages_before = doc.page_count();
    let _ = doc.apply_edit_lazy(0..0, &split_prefix).unwrap();
    assert!(
        doc.page_count() > pages_before,
        "prefix insertion must split page 0"
    );

    let full_html = doc.html();
    let (exp_html, exp_probs) = oracle(&doc.source(), &opts);
    assert!(
        !full_html.contains("fnref-b-2"),
        "preceding page split must never double-count [^b] into fnref-b-2"
    );
    assert_eq!(full_html, exp_html);
    assert_eq!(doc.problems(), exp_probs);

    // Subcase 2: Same preceding page split followed directly by
    // `apply_edit_eager` (WITHOUT intermediate `doc.html()`!).
    let mut doc2 = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    let _ = doc2.html();
    let eof2 = doc2.source().len();
    let _ = doc2
        .apply_edit_lazy(eof2..eof2, "\n[r]: https://example.com/r\n")
        .unwrap();
    let _ = doc2.render_block_range(0..35);
    let _ = doc2.apply_edit_lazy(0..0, &split_prefix).unwrap();
    let tail_pos = doc2.source().find("Tail paragraph.").unwrap();
    let rep = doc2
        .apply_edit_eager(tail_pos..tail_pos + 4, "Last")
        .unwrap();
    let _ = rep;
    let html2 = doc2.html();
    assert!(
        !html2.contains("fnref-b-2"),
        "direct apply_edit_eager after split must never double-count [^b]"
    );
    assert_eq!(html2, oracle(&doc2.source(), &opts).0);

    // Subcase 3: Preceding page MERGE while `numbering_deferred == true` and
    // `numbering_resume_leaf > 0` (deleting the 32 prefix paragraphs merges
    // pages back before the resumed cursor!).
    let mut doc3 =
        IncrementalDoc::parse(&format!("{split_prefix}{initial}"), opts.clone()).unwrap();
    let _ = doc3.html();
    let eof3 = doc3.source().len();
    let _ = doc3
        .apply_edit_lazy(eof3..eof3, "\n[r]: https://example.com/r\n")
        .unwrap();
    let _ = doc3.render_block_range(0..70);
    let pages_before_merge = doc3.page_count();
    let _ = doc3.apply_edit_lazy(0..split_prefix.len(), "").unwrap();
    assert!(
        doc3.page_count() < pages_before_merge,
        "deleting 32 prefix paragraphs must reduce page count"
    );
    let html3 = doc3.html();
    assert!(!html3.contains("fnref-b-2"));
    assert_eq!(html3, oracle(&doc3.source(), &opts).0);

    // Subcase 4: Inverse lazy transition (removing `[r]:` at EOF shifts `[^b]`
    // back from 1 -> 2) verifies `dirty_block_ranges` covers the shifted block!
    let r_pos = doc3.source().rfind("[r]:").unwrap();
    let r_end = doc3.source().len();
    let inv_lazy = doc3.apply_edit_lazy(r_pos..r_end, "").unwrap();
    assert!(inv_lazy.footer_dirty);
    assert!(
        inv_lazy
            .dirty_block_ranges
            .iter()
            .any(|r| r.start == 0 && r.end == doc3.block_count()),
        "inverse remote link-def removal must mark intervening blocks dirty: {:?}",
        inv_lazy.dirty_block_ranges
    );
    let vp_inv = doc3.render_block_range(0..35);
    assert!(vp_inv.contains("id=\"fnref-b\" data-footnote-ref>2</a>"));
    assert_eq!(doc3.html(), oracle(&doc3.source(), &opts).0);
}

#[test]
fn forced_materialize_children_fallback_many_refs_and_headings() {
    let opts = opts_gfm_fn_hid();
    // Including an image `![alt](...)` forces `PageArena::materialize_children`
    // (fallback renderer) on this page while holding 800 footnote references
    // and multiple headings, exercising the O(1) monotonic DFS cursors.
    let mut src = String::new();
    for i in 0..20 {
        src.push_str(&format!(
            "# Heading {i} ![img](https://example.com/{i}.png)\n\n"
        ));
    }
    src.push_str("Paragraph with ![pic](https://example.com/p.png)");
    for i in 0..800 {
        src.push_str(&format!(" [^f{}]", i % 8));
    }
    src.push_str(".\n\n");
    for i in 0..8 {
        src.push_str(&format!(
            "[^f{i}]: Footnote body {i} with ![f](https://example.com/f{i}.png).\n\n"
        ));
    }

    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&src, &opts).0);

    let pos = doc.source().find("Paragraph with").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 9,
        "Updated",
        "forced materialize_children fallback with 800 refs and 20 headings",
    );
}

#[test]
fn tail_deletion_at_resume_cursor_finalizes_footer() {
    let opts = opts_gfm_fn_hid();
    // Two-page sequence: page 0 has `Use X.`, `[^a]: Alpha.`, and 30
    // short plain paragraphs; page 1 has ordinary trailing text.
    let mut page0 = String::from("Use X.\n\n[^a]: Alpha.\n\n");
    for i in 0..30 {
        page0.push_str(&format!("Short para {i:02}.\n\n"));
    }
    let page1 = "Trailing text on page one.\n\nSecond trailing para.\n";
    let initial = format!("{page0}{page1}");

    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert_eq!(doc.page_count(), 2, "expected exact 2-page fixture");
    let _ = doc.html();

    // Lazily replace `X` with `[^a]` -> numbering becomes deferred.
    let x_pos = doc.source().find('X').unwrap();
    let _ = doc.apply_edit_lazy(x_pos..x_pos + 1, "[^a]").unwrap();

    // Render page 0 only -> advances `numbering_resume_leaf` to 1.
    let vp = doc.render_block_range(0..2);
    assert!(vp.contains("id=\"fnref-a\" data-footnote-ref>1</a>"));

    // Lazily delete the ENTIRE second page starting right at the resume cursor!
    let cur_src = doc.source();
    let tail_start = cur_src.find("Trailing text on page one.").unwrap();
    let _ = doc.apply_edit_lazy(tail_start..cur_src.len(), "").unwrap();
    assert_eq!(doc.page_count(), 1);

    // Full HTML MUST finalize `active_footer_defs` and include the footnote footer!
    let full_html = doc.html();
    let (exp_html, exp_probs) = oracle(&doc.source(), &opts);
    assert!(
        full_html.contains("<section class=\"footnotes\""),
        "tail deletion at resume cursor must never strand deferred numbering and drop the footer"
    );
    assert_eq!(full_html, exp_html);
    assert_eq!(doc.problems(), exp_probs);
}

#[test]
fn bulk_shrink_preserves_live_ordered_scratch_while_deferred() {
    let opts = opts_gfm_fn_hid();
    // 80 active footnote defs + refs across the prefix (>64 so
    // `ordered_scratch.capacity() > 64`), followed by >=10 trailing plain pages.
    let mut src = String::new();
    src.push_str("Trigger X.\n\n");
    for i in 0..80 {
        src.push_str(&format!(
            "Ref [^n{i:02}] in para {i:02}.\n\n[^n{i:02}]: Footnote body {i:02}.\n\n"
        ));
    }
    // Buffer page strictly separating the rendered 80-footnote prefix from the
    // bulk-deleted tail so `numbering_resume_leaf` stays nonzero across `maybe_shrink`.
    for i in 0..32 {
        src.push_str(&format!(
            "Buffer plain paragraph {i:02} keeping bulk delete after resume cursor.\n\n"
        ));
    }
    let tail_marker = "BEGIN_BULK_DELETE_TAIL\n\n";
    src.push_str(tail_marker);
    for i in 0..260 {
        src.push_str(&format!(
            "Trailing plain paragraph {i:03} padding many pages for bulk shrink.\n\n"
        ));
    }
    src.push_str("Final kept line.\n");

    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    assert!(doc.page_count() >= 15);
    let _ = doc.html();

    // Lazily mutate `X` -> `[^n00]` so numbering becomes deferred.
    let x_pos = doc.source().find('X').unwrap();
    let _ = doc.apply_edit_lazy(x_pos..x_pos + 1, "[^n00]").unwrap();

    // Partially render ONLY blocks 0..161 (covering all 80 defs/refs while
    // stopping strictly BEFORE the buffer page and `BEGIN_BULK_DELETE_TAIL`!).
    let _ = doc.render_block_range(0..161);

    // Lazily delete >6 trailing plain pages (triggers `bulk_shrink` ->
    // `FootnoteIndex::maybe_shrink()`).
    let cur = doc.source();
    let del_start = cur.find(tail_marker).unwrap();
    let del_end = cur.find("Final kept line.").unwrap();
    let pages_before = doc.page_count();
    let _ = doc.apply_edit_lazy(del_start..del_end, "").unwrap();
    assert!(
        pages_before >= doc.page_count() + 5,
        "must trigger bulk_shrink (before={pages_before}, after={})",
        doc.page_count()
    );

    // Completing HTML MUST preserve ALL 80 numbered footnotes in the footer!
    let full_html = doc.html();
    let (exp_html, exp_probs) = oracle(&doc.source(), &opts);
    assert!(full_html.contains("id=\"fn-n79\""));
    assert_eq!(full_html, exp_html);
    assert_eq!(doc.problems(), exp_probs);
}

#[test]
fn exact_three_page_reproducer_and_forward_dirty_range() {
    let opts = opts_gfm_fn_hid();
    // Exact 3-page fixture: page 0 holds `[^a][r]`, page 1 holds `[^b]`,
    // page 2 holds `[^a]:` and `[^b]:`.
    let mut p0 = String::from("First [^a][r].\n\n");
    for i in 0..31 {
        p0.push_str(&format!("Page0 filler {i:02}.\n\n"));
    }
    let mut p1 = String::from("Second [^b].\n\n");
    for i in 0..31 {
        p1.push_str(&format!("Page1 filler {i:02}.\n\n"));
    }
    let p2 = "[^a]: Alpha note.\n\n[^b]: Beta note.\n\nPage2 tail.\n";
    let initial = format!("{p0}{p1}{p2}");

    let mut doc = IncrementalDoc::parse(&initial, opts.clone()).unwrap();
    assert_eq!(doc.page_count(), 3, "expected exact 3-page fixture");
    let _ = doc.html();

    // Forward lazy transition: add `[r]: https://example.com/r` at EOF ->
    // assert `dirty_block_ranges` covers the shifted `[^b]` block AND `0..block_count`!
    let eof = doc.source().len();
    let fwd = doc
        .apply_edit_lazy(eof..eof, "\n[r]: https://example.com/r\n")
        .unwrap();
    assert!(fwd.footer_dirty);
    assert_eq!(
        fwd.dirty_block_ranges,
        vec![0..doc.block_count()],
        "forward remote link-def addition must cover shifted intervening blocks"
    );

    // Viewport render through page 1 (`[^b]` shifts 2 -> 1), leaving page 2 deferred.
    let vp = doc.render_block_range(32..36);
    assert!(vp.contains("id=\"fnref-b\" data-footnote-ref>1</a>"));

    // Lazy split of page 0 via 32 prefix paragraphs.
    let mut split_prefix = String::new();
    for i in 0..32 {
        split_prefix.push_str(&format!("Prefix split {i:02}.\n\n"));
    }
    let _ = doc.apply_edit_lazy(0..0, &split_prefix).unwrap();
    assert!(doc.page_count() >= 4);

    let full_html = doc.html();
    assert!(!full_html.contains("fnref-b-2"));
    assert_eq!(full_html, oracle(&doc.source(), &opts).0);

    // Exact R2 3-page layout:
    // - Page 0: 32 plain paragraphs
    // - Page 1: `First [^a][r].`, `Second [^b].`, plus 30 plain paragraphs
    // - Page 2: trailing text and definitions `[^a]:`, `[^b]:`
    let mut r2_p0 = String::new();
    for i in 0..32 {
        r2_p0.push_str(&format!("R2 page0 plain para {i:02}.\n\n"));
    }
    let mut r2_p1 = String::from("First [^a][r].\n\nSecond [^b].\n\n");
    for i in 0..30 {
        r2_p1.push_str(&format!("R2 page1 plain para {i:02}.\n\n"));
    }
    let r2_p2 = "R2 page2 tail.\n\n[^a]: Alpha note.\n\n[^b]: Beta note.\n";
    let r2_initial = format!("{r2_p0}{r2_p1}{r2_p2}");

    let mut r2_doc = IncrementalDoc::parse(&r2_initial, opts.clone()).unwrap();
    assert_eq!(r2_doc.page_count(), 3, "expected exact 3-page R2 fixture");
    let _ = r2_doc.html();

    let r2_eof = r2_doc.source().len();
    let r2_fwd = r2_doc
        .apply_edit_lazy(r2_eof..r2_eof, "\n[r]: https://example.com/r\n")
        .unwrap();
    assert!(r2_fwd.footer_dirty);
    assert_eq!(r2_fwd.dirty_block_ranges, vec![32..r2_doc.block_count()]);

    // Render Page 1 only (blocks 32..36), leaving Page 2 deferred.
    let r2_vp = r2_doc.render_block_range(32..36);
    assert!(r2_vp.contains("id=\"fnref-b\" data-footnote-ref>1</a>"));

    // Split Page 0 lazily via 32 prefix paragraphs -> shifts Page 1 from leaf 1 to leaf 2!
    let _ = r2_doc.apply_edit_lazy(0..0, &split_prefix).unwrap();
    assert!(r2_doc.page_count() >= 4);
    let r2_html = r2_doc.html();
    assert!(!r2_html.contains("fnref-b-2"));
    assert_eq!(r2_html, oracle(&r2_doc.source(), &opts).0);
}

#[test]
fn large_single_blockquote_headings_with_footnote_refs_and_duplicate_fn_defs() {
    let opts = opts_gfm_fn_hid();
    // Single large blockquote container on ONE page holding:
    // - 150 headings with footnote references,
    // - 600 duplicate footnote definitions (`> [^dup]: ...`) inside the
    //   blockquote (`> K_INDEX_CAP`), AND
    // - 250 distinct active footnote definitions + references inside a second
    //   single-container blockquote (O(D + R + H) footer capture).
    let mut src = String::new();
    for i in 0..150 {
        src.push_str(&format!(
            "> ## Quoted Heading {i} [^dup] [^q{i}] [^missing{i}]\n>\n"
        ));
    }
    for i in 0..600 {
        src.push_str(&format!("> [^dup]: Duplicate quoted def {i}.\n>\n"));
    }
    for i in 0..150 {
        src.push_str(&format!("> [^q{i}]: Quoted distinct note {i}.\n>\n"));
    }
    src.push_str("\nTail paragraph.\n");

    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    let mut html = doc.html();
    assert_eq!(html, oracle(&src, &opts).0);

    let pos = doc.source().find("Quoted Heading 0").unwrap();
    apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        pos..pos + 16,
        "Renamed Heading 0",
        "single-container headings + 600 duplicate footnote defs",
    );

    // Also test a clean non-orphan single-container blockquote with 250
    // distinct active footnote definitions + 250 references + 50 headings so
    // `ensure_footer_materialized` exercises cached per-page override reuse.
    let mut container_src = String::new();
    for i in 0..50 {
        container_src.push_str(&format!("> ### Container Heading {i}\n>\n"));
    }
    for i in 0..250 {
        container_src.push_str(&format!("> Ref [^c{i}].\n>\n"));
    }
    for i in 0..250 {
        container_src.push_str(&format!(
            "> [^c{i}]: Container active note {i} referencing [^c0].\n>\n"
        ));
    }

    let mut container_doc = IncrementalDoc::parse(&container_src, opts.clone()).unwrap();
    assert_eq!(container_doc.page_count(), 1);
    let mut container_html = container_doc.html();
    assert_eq!(container_html, oracle(&container_src, &opts).0);
    let container_pos = container_doc
        .source()
        .find("Container active note 0")
        .unwrap();
    apply_and_verify_eager(
        &mut container_doc,
        &opts,
        &mut container_html,
        container_pos..container_pos + 23,
        "Updated active note 0",
        "single-container 250 active defs + 250 refs + 50 headings",
    );
}

#[test]
fn try_html_and_try_render_block_range_match_infallible_wrappers() {
    let opts = opts_gfm_fn_hid();
    let src = format!(
        "# Title\n\nFirst [^a].\n\n{}\n[^a]: Note A.\n",
        build_multi_page_doc(24)
    );
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    let vp_try = doc.try_render_block_range(0..10).unwrap();
    let vp_plain = doc.render_block_range(0..10);
    assert_eq!(vp_try, vp_plain);
    let html_try = doc.try_html().unwrap();
    assert_eq!(html_try, oracle(&src, &opts).0);
    assert_eq!(html_try, doc.html());

    // Orphan-footnote mode.
    let orphan_src = "Use [^a].\n\n[^a]: first\n\n[^a]: second\n";
    let mut odoc = IncrementalDoc::parse(orphan_src, opts.clone()).unwrap();
    assert_eq!(odoc.try_html().unwrap(), oracle(orphan_src, &opts).0);
    assert_eq!(
        odoc.try_render_block_range(0..2).unwrap(),
        oracle(orphan_src, &opts).0
    );

    // Conservative fallback mode (heading_identifiers BEFORE footnotes).
    let mut fb_opts = Options::new();
    fb_opts
        .extension(zmark_ext::heading_identifiers())
        .extension(zmark_ext::footnotes());
    let mut fb_doc = IncrementalDoc::parse(&src, fb_opts.clone()).unwrap();
    assert_eq!(fb_doc.try_html().unwrap(), oracle(&src, &fb_opts).0);
    assert_eq!(
        fb_doc.try_render_block_range(0..5).unwrap(),
        oracle(&src, &fb_opts).0
    );
}

#[test]
fn utf16_html_splice_offsets_across_non_ascii_footnotes_orphans_rebuild_and_fallback() {
    let opts = opts_gfm_fn_hid();

    // Build a multi-page non-ASCII document containing 2-byte UTF-8 (`café`),
    // 3-byte CJK (`日本語`, `中文`), 4-byte surrogate-pair emoji (`🎉`, `🚀`),
    // HTML links (`<a href="...">`), link reference definitions, headings, and
    // footnotes so UTF-8 byte offsets and UTF-16 code-unit offsets diverge on
    // every single page and footer entry!
    let mut src = String::new();
    for i in 0..48 {
        src.push_str(&format!(
            "## Café セクション {i} 🎉\n\nParagraph {i} with café, 日本語, 🚀, [link {i}][ref0], <a href=\"https://example.com/{i}\">中文</a>, and [^fn{i}].\n\n"
        ));
    }
    src.push_str("[ref0]: https://example.com/initial \"café 🎉\"\n\n");
    for i in 0..48 {
        src.push_str(&format!("[^fn{i}]: Note {i} with café 🎉 日本語.\n\n"));
    }

    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    assert!(doc.page_count() >= 4, "must span multiple B-tree pages");
    let mut html = doc.html();
    assert_eq!(html, oracle(&src, &opts).0);

    // 1. Incremental single-window edit in the middle of the document (after
    //    many multi-byte and surrogate-pair pages so byte != utf16 offset!).
    let mid_pos = doc.source().find("Paragraph 24 with café").unwrap();
    let rep_mid = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        mid_pos..mid_pos + "Paragraph 24 with café".len(),
        "Paragraph 24 updated 🚀 中文",
        "utf16 incremental middle edit",
    );
    assert!(!rep_mid.fell_back_to_full);
    assert!(!rep_mid.patches.is_empty());
    assert_ne!(
        rep_mid.patches[0].old_html_range, rep_mid.patches[0].old_html_utf16_range,
        "UTF-16 range must strictly differ from UTF-8 byte range after non-ASCII prefix"
    );

    // 2. Extra invalidated leaves + coalescing: update `[ref0]` referenced across
    //    every non-ASCII page so multiple body pages re-render and coalesce.
    let ref_pos = doc.source().find("https://example.com/initial").unwrap();
    let rep_ref = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        ref_pos..ref_pos + "https://example.com/initial".len(),
        "https://example.com/updated-café",
        "utf16 extra invalidated leaves + coalesce",
    );
    assert!(!rep_ref.fell_back_to_full);

    // 3. Single-`<li>` footer patch: edit ONLY `[^fn20]`'s body (after 20
    //    non-ASCII footer `<li>`s!).
    let fn20_pos = doc.source().find("Note 20 with café 🎉 日本語.").unwrap();
    let rep_single_li = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        fn20_pos..fn20_pos + "Note 20 with café 🎉 日本語.".len(),
        "Edited note 20 🚀 café 中文!",
        "utf16 single-<li> footer patch",
    );
    assert!(!rep_single_li.fell_back_to_full);
    let fp = rep_single_li
        .footer_patch
        .as_ref()
        .expect("single-<li> footer edit must emit footer_patch");
    assert_ne!(
        fp.old_html_range, fp.old_html_utf16_range,
        "single-<li> footer UTF-16 range must differ from UTF-8 byte range"
    );
    assert!(
        !fp.new_html.contains("</section>"),
        "single-<li> fast path should splice only one <li>"
    );

    // 4. Full footer patch: add a new footnote reference `[^fn20]` near the top
    //    to reorder active footer entries completely.
    let top_pos = doc.source().find("Paragraph 0 with café").unwrap();
    let rep_full_footer = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        top_pos..top_pos,
        "Leading [^fn20] 🎉 ",
        "utf16 full footer reorder patch",
    );
    assert!(!rep_full_footer.fell_back_to_full);
    assert!(rep_full_footer.footer_patch.is_some());

    // 5. Orphan footnote transitions: non-orphan -> orphan -> orphan edit -> non-orphan.
    let eof = doc.source().len();
    let dup_def = "\n[^fn0]: Duplicate café 🎉 日本語 body.\n";
    let rep_enter_orphan = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        eof..eof,
        dup_def,
        "utf16 enter orphan footnotes",
    );
    assert!(rep_enter_orphan.fell_back_to_full);
    assert_ne!(
        rep_enter_orphan.patches[0].old_html_range,
        rep_enter_orphan.patches[0].old_html_utf16_range
    );

    let dup_pos = doc.source().find("Duplicate café 🎉").unwrap();
    let rep_in_orphan = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        dup_pos..dup_pos + "Duplicate café 🎉".len(),
        "Updated orphan 🚀",
        "utf16 edit while in orphan mode",
    );
    assert!(rep_in_orphan.fell_back_to_full);

    let rm_start = doc.source().rfind("\n[^fn0]:").unwrap();
    let rm_end = doc.source().len();
    let rep_exit_orphan = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        rm_start..rm_end,
        "",
        "utf16 exit orphan footnotes",
    );
    assert!(rep_exit_orphan.fell_back_to_full);

    // 6. Full incremental rebuild (delete entire doc -> insert non-ASCII doc).
    let total_len = doc.source().len();
    let rep_clear = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..total_len,
        "",
        "utf16 full rebuild to empty",
    );
    assert!(rep_clear.fell_back_to_full);
    assert_eq!(html, "");
    let _ = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..0,
        "# 新規 café 🎉\n\n<a href=\"https://example.com\">link 🚀</a>\n",
        "utf16 full rebuild from empty",
    );

    // 7. Conservative fallback mode (heading_identifiers BEFORE footnotes) with non-ASCII.
    let mut fb_opts = Options::new();
    fb_opts
        .extension(zmark_ext::heading_identifiers())
        .extension(zmark_ext::footnotes());
    let fb_src = "# Café 🎉\n\nBody 日本語 [^a].\n\n[^a]: Footnote 🚀.\n";
    let mut fb_doc = IncrementalDoc::parse(fb_src, fb_opts.clone()).unwrap();
    let mut fb_html = fb_doc.html();
    let fb_pos = fb_doc.source().find("日本語").unwrap();
    let rep_fb = apply_and_verify_eager(
        &mut fb_doc,
        &fb_opts,
        &mut fb_html,
        fb_pos..fb_pos + "日本語".len(),
        "中文 ✨",
        "utf16 fallback mode edit",
    );
    assert!(rep_fb.fell_back_to_full);
    assert_ne!(
        rep_fb.patches[0].old_html_range,
        rep_fb.patches[0].old_html_utf16_range
    );
}

#[test]
fn try_apply_to_validates_bounds_utf8_boundaries_and_overlaps() {
    let opts = opts_gfm_fn_hid();
    let src = "Hello café 🎉.\n\nSecond para [^a].\n\n[^a]: Footnote 日本語.\n";
    let mut doc = IncrementalDoc::parse(src, opts.clone()).unwrap();
    let base_html = doc.html();

    // Generate a valid report we can mutate into invalid test cases.
    let mut valid_rep = doc.apply_edit_eager(0..5, "Hi").unwrap();
    let applied = valid_rep.try_apply_to(&base_html).unwrap();
    let mut expected = base_html.clone();
    valid_rep.apply_to(&mut expected);
    assert_eq!(applied, expected);

    // Out-of-bounds end on body patch.
    let mut oob = valid_rep.clone();
    oob.patches[0].old_html_range = 0..base_html.len() + 1;
    assert_eq!(
        oob.try_apply_to(&base_html),
        Err(EditError::OutOfBounds {
            start: 0,
            end: base_html.len() + 1,
            len: base_html.len(),
        })
    );

    // Inverted range on body patch.
    let mut inverted = valid_rep.clone();
    #[allow(clippy::reversed_empty_ranges)]
    {
        inverted.patches[0].old_html_range = 5..2;
    }
    assert_eq!(
        inverted.try_apply_to(&base_html),
        Err(EditError::OutOfBounds {
            start: 5,
            end: 2,
            len: base_html.len(),
        })
    );

    // Mid-UTF-8 char boundary on start and end (`é` is 2 bytes, `🎉` is 4 bytes).
    let cafe_e_start = base_html.find('é').unwrap();
    let mut mid_start = valid_rep.clone();
    mid_start.patches[0].old_html_range = (cafe_e_start + 1)..(cafe_e_start + 2);
    assert_eq!(
        mid_start.try_apply_to(&base_html),
        Err(EditError::InvalidUtf8Boundary {
            offset: cafe_e_start + 1,
        })
    );
    let emoji_start = base_html.find('🎉').unwrap();
    let mut mid_end = valid_rep.clone();
    mid_end.patches[0].old_html_range = emoji_start..(emoji_start + 2);
    assert_eq!(
        mid_end.try_apply_to(&base_html),
        Err(EditError::InvalidUtf8Boundary {
            offset: emoji_start + 2,
        })
    );

    // Overlapping body patches.
    let mut overlap = valid_rep.clone();
    let mut second = overlap.patches[0].clone();
    overlap.patches[0].old_html_range = 0..6;
    second.old_html_range = 4..8;
    overlap.patches.push(second);
    assert_eq!(
        overlap.try_apply_to(&base_html),
        Err(EditError::InvalidSpliceRange)
    );

    // Unsorted body patches.
    let mut unsorted = valid_rep.clone();
    let mut second_u = unsorted.patches[0].clone();
    unsorted.patches[0].old_html_range = 6..8;
    second_u.old_html_range = 0..3;
    unsorted.patches.push(second_u);
    assert_eq!(
        unsorted.try_apply_to(&base_html),
        Err(EditError::InvalidSpliceRange)
    );

    // Footer patch overlapping last body patch.
    let mut footer_overlap = valid_rep.clone();
    footer_overlap.patches[0].old_html_range = 0..8;
    let mut fp = footer_overlap.patches[0].clone();
    fp.old_html_range = 6..10;
    footer_overlap.footer_patch = Some(fp);
    assert_eq!(
        footer_overlap.try_apply_to(&base_html),
        Err(EditError::InvalidSpliceRange)
    );

    // Footer patch out-of-bounds.
    let mut footer_oob = valid_rep.clone();
    footer_oob.patches.clear();
    let mut fp_oob = valid_rep.patches[0].clone();
    fp_oob.old_html_range = base_html.len()..(base_html.len() + 2);
    footer_oob.footer_patch = Some(fp_oob);
    assert_eq!(
        footer_oob.try_apply_to(&base_html),
        Err(EditError::OutOfBounds {
            start: base_html.len(),
            end: base_html.len() + 2,
            len: base_html.len(),
        })
    );

    // Footer patch mid-UTF-8 boundary.
    let mut footer_mid = valid_rep.clone();
    footer_mid.patches.clear();
    let mut fp_mid = valid_rep.patches[0].clone();
    fp_mid.old_html_range = (cafe_e_start + 1)..base_html.len();
    footer_mid.footer_patch = Some(fp_mid);
    assert_eq!(
        footer_mid.try_apply_to(&base_html),
        Err(EditError::InvalidUtf8Boundary {
            offset: cafe_e_start + 1,
        })
    );

    // Touching body patch and footer patch (`patch.end == footer.start`) is valid.
    valid_rep.patches[0].old_html_range = 0..3;
    valid_rep.patches[0].new_html = Arc::from("AAA");
    let mut fp_touch = valid_rep.patches[0].clone();
    fp_touch.old_html_range = 3..6;
    fp_touch.new_html = Arc::from("BBB");
    valid_rep.footer_patch = Some(fp_touch);
    let touch_out = valid_rep.try_apply_to(&base_html).unwrap();
    assert!(touch_out.starts_with("AAABBB"));
    assert_eq!(&touch_out[6..], &base_html[6..]);
}

#[cfg(feature = "_panic-test-hook")]
#[test]
fn panic_test_hook_feature_rolls_back_mid_btree_edit_externally() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let opts = opts_gfm_fn_hid();
    let mut src = String::new();
    for i in 0..48 {
        src.push_str(&format!(
            "# Heading {i} café 🎉\n\nBody {i} [^f{i}].\n\n[^f{i}]: Footnote {i}.\n\n"
        ));
    }
    let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
    assert!(doc.page_count() >= 3);
    let mut html = doc.html();
    let rev_before = doc.revision();
    let probs_before = doc.problems();

    zmark_incremental::_set_test_panic_hook(true);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = doc.apply_edit_eager(0..11, "# Panicking");
    }));
    assert!(caught.is_err());
    assert_eq!(doc.revision(), rev_before);
    assert_eq!(doc.source(), src);
    assert_eq!(doc.problems(), probs_before);
    assert_eq!(doc.html(), html);

    // Subsequent edit succeeds and reconstructs exact HTML.
    let rep = apply_and_verify_eager(
        &mut doc,
        &opts,
        &mut html,
        0..11,
        "# Recovered",
        "post-panic-rollback external edit",
    );
    assert!(!rep.fell_back_to_full);
}
