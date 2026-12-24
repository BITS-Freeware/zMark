//! Forced-cut differential tests verifying Tier 2 strict-root
//! reconciliation, duplicate-preserving definition logs, reference-budget
//! transactions, and boundary edge cases byte-for-byte against serial
//! `zmark_core::to_html`.

use zmark_core::basic_html::render_with;
use zmark_core::extension::{Options, RawHtml};
use zmark_core::parser::parse_with;
use zmark_parallel::{ExecutionTier, ParallelPool, PoolConfig};

fn tree_html(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

fn gfm_options() -> Options {
    let mut opts = Options::new();
    for ext in zmark_ext::by_name("gfm").expect("gfm preset") {
        opts.extension(ext);
    }
    opts
}

fn assert_forced_cuts_match(
    src: &str,
    cuts: &[usize],
    options: &Options,
    expect_repair: bool,
    expect_swallowed: bool,
) {
    let expected = tree_html(src, options);
    for &threads in &[2usize, 4] {
        let pool = ParallelPool::new(PoolConfig::new().threads(threads).max_spin_us(10));
        let (got, stats) = pool
            .to_html_with_forced_cuts(src, options, cuts)
            .expect("forced-cut parallel");
        assert_eq!(
            got, expected,
            "forced-cut mismatch (threads={threads}, cuts={cuts:?}, stats={stats:?})\nsrc:\n{src}"
        );
        assert_eq!(
            stats.tier,
            ExecutionTier::Tier2SpeculativeChunked,
            "expected Tier2 activation for cuts={cuts:?}"
        );
        assert!(
            stats.chunks_created >= 2,
            "expected >= 2 chunks for cuts={cuts:?}, got {:?}",
            stats
        );
        if expect_repair {
            assert!(
                stats.repaired_bytes > 0,
                "expected repaired_bytes > 0 for cuts={cuts:?}, got {:?}",
                stats
            );
        }
        if expect_swallowed {
            assert!(
                stats.swallowed_chunks > 0,
                "expected swallowed_chunks > 0 for cuts={cuts:?}, got {:?}",
                stats
            );
        }
    }
}

#[test]
fn discarded_definition_in_html_comment_does_not_suppress_surviving_definition() {
    // Counterexample: cut right after `<!--\n`.
    // Speculative chunk 1 sees both `[x]: /fake` and `[x]: /real`; after
    // boundary repair trims the invalid prefix, `[x]` MUST resolve to `/real`.
    let prefix = "<!--\n";
    let rest = "[x]: /fake\n\n-->\n\n[x]: /real\n\n[x]\n";
    let src = format!("{prefix}{rest}");
    let cut = prefix.len();
    let expected = tree_html(&src, &Options::new());
    assert!(expected.contains("href=\"/real\""), "oracle: {expected}");
    assert!(!expected.contains("href=\"/fake\""), "oracle: {expected}");

    assert_forced_cuts_match(&src, &[cut], &Options::new(), true, false);
}

#[test]
fn unclosed_fences_and_fence_parity_inversion_across_cuts() {
    // 1. Fence spanning 2 chunks (chunk 1 completely swallowed).
    let p0 = "```rust\nline 0\n";
    let p1 = "line 1\n[x]: /not-a-def\n";
    let p2 = "line 2\n```\n\nAfter fence.\n";
    let src = format!("{p0}{p1}{p2}");
    assert_forced_cuts_match(
        &src,
        &[p0.len(), p0.len() + p1.len()],
        &Options::new(),
        true,
        true,
    );

    // 2. Fence parity inversion: chunk 1 starts with `foo\n```\n` so
    // speculatively it thinks ``` OPENS a fence and swallows `# After`,
    // whereas serially ``` CLOSES the fence from chunk 0!
    let a = "```\ninside\n";
    let b = "foo\n```\n\n# After\n\nParagraph\n";
    let inv = format!("{a}{b}");
    assert_forced_cuts_match(&inv, &[a.len()], &Options::new(), true, false);

    // 3. Tilde fence spanning to EOF (never closes).
    let t0 = "~~~~\na\n";
    let t1 = "b\n```\nc\n";
    let t2 = "d\n";
    let tilde = format!("{t0}{t1}{t2}");
    assert_forced_cuts_match(
        &tilde,
        &[t0.len(), t0.len() + t1.len()],
        &Options::new(),
        true,
        true,
    );
}

#[test]
fn html_block_kinds_1_through_7_across_forced_cuts() {
    let cases = [
        ("<pre>\n", "body\n</pre>\n\nafter\n"),
        ("<script>\n", "var x = 1;\n</script>\n\nafter\n"),
        ("<style>\n", "p { color: red; }\n</style>\n\nafter\n"),
        ("<textarea>\n", "raw *md*\n</textarea>\n\nafter\n"),
        ("<!--\n", "comment\n-->\n\nafter\n"),
        ("<?php\n", "echo 1;\n?>\n\nafter\n"),
        ("<!DOCTYPE\n", "html>\n\nafter\n"),
        ("<![CDATA[\n", "raw <text>\n]]>\n\nafter\n"),
        ("<div>\n", "inside div\n\nafter\n"),
        ("<span class=\"x\">\n", "still html 7\n\nafter\n"),
    ];
    for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
        let mut cm = Options::new();
        cm.raw_html(policy);
        let mut gfm = gfm_options();
        gfm.raw_html(policy);
        for &(head, tail) in &cases {
            let src = format!("{head}{tail}");
            assert_forced_cuts_match(&src, &[head.len()], &cm, true, false);
            assert_forced_cuts_match(&src, &[head.len()], &gfm, true, false);
        }
    }
}

#[test]
fn lists_empty_items_definition_tails_and_safe_nesting_across_cuts() {
    let cases = [
        // Blank first line of chunk 1 loosening an open list.
        ("- a\n", "\n- b\n\nafter\n"),
        // Empty list item followed by blank line (`empty_item_saw_blank`).
        ("- \n", "\n  x\n\nafter\n"),
        // Decision 0071: definition-only paragraph followed by blank line + child.
        ("- [a]: /u\n\n", "  b\n\nafter\n"),
        ("- [a]: /u\n\n", "  [b]: /v\n\n  c\n\nafter\n"),
        ("- [a]: /u\n", "\n  b"),
        // Indented code block bridged by blank lines.
        ("    code1\n\n", "    code2\n\nafter\n"),
        ("    code1\n\n", "\n    code2\n\nafter\n"),
        // Setext underline landing on line 0 of chunk 1.
        ("Heading text\n", "===\n\nafter\n"),
        ("Subheading\n", "---\n\nafter\n"),
        // Lazy continuation across cut.
        ("> quote line 1\n", "lazy continuation\n\nafter\n"),
    ];
    for &(head, tail) in &cases {
        let src = format!("{head}{tail}");
        assert_forced_cuts_match(&src, &[head.len()], &Options::new(), true, false);
    }

    // Options::safe() nesting limit (100) straddling a forced cut.
    let mut nested = String::new();
    for _ in 0..120 {
        nested.push_str("> ");
    }
    nested.push_str("deep\n");
    let cut = nested.len();
    for _ in 0..120 {
        nested.push_str("> ");
    }
    nested.push_str("still deep\n\noutside\n");
    assert_forced_cuts_match(&nested, &[cut], &Options::safe(), true, false);
}

#[test]
fn gfm_tables_header_conversion_and_padding_limit_across_cuts() {
    let gfm = gfm_options();

    // Delimiter row lands on line 0 of chunk 1.
    let h = "| h1 | h2 |\n";
    let body = "| --- | ---: |\n| a | b |\n\nafter\n";
    let src = format!("{h}{body}");
    assert_forced_cuts_match(&src, &[h.len()], &gfm, true, false);

    // Table body spanning multiple cuts and hitting padding_limit across cut.
    let mut t0 = String::from("|");
    let mut sep = String::from("|");
    for i in 0..40 {
        t0.push_str(&format!(" c{i} |"));
        sep.push_str(" - |");
    }
    t0.push('\n');
    t0.push_str(&sep);
    t0.push('\n');
    for _ in 0..10 {
        t0.push_str("| x |\n");
    }
    let cut1 = t0.len();
    for _ in 0..60 {
        t0.push_str("| y |\n");
    }
    let cut2 = t0.len();
    t0.push_str("\nAfter table.\n");
    assert_forced_cuts_match(&t0, &[cut1, cut2], &gfm, true, false);
}

#[test]
fn bom_crlf_nul_and_decoded_link_defs_across_cuts() {
    // 1. Leading BOM stripped at byte 0; interior BOM at cut > 0 MUST NOT be stripped!
    let p0 = "\u{feff}First paragraph.\n\n";
    let p1 = "\u{feff}Second paragraph with interior BOM.\n";
    let src = format!("{p0}{p1}");
    assert_forced_cuts_match(&src, &[p0.len()], &Options::new(), false, false);

    // 2. CRLF, lone CR, and NUL replacement across cuts.
    let c0 = "Line 1 with \0 nul\r\nLine 2\r\n";
    let c1 = "Line 3\rLine 4\r\n\r\nParagraph 2\r\n";
    let crlf_src = format!("{c0}{c1}");
    assert_forced_cuts_match(&crlf_src, &[c0.len()], &Options::new(), true, false);

    // 3. Decoded destinations/titles (entities, escapes, multiline) + forward & duplicate defs.
    let d0 = "[first] and [fwd] and [ent]\n\n[first]: /one \"t1\"\n\n";
    let d1 = "[first]: /two \"t2\"\n[fwd]: /from-end \"line1\nline2\"\n[ent]: /a&amp;b\\)c \"q&quot;x\\!\"\n";
    let defs_src = format!("{d0}{d1}");
    assert_forced_cuts_match(&defs_src, &[d0.len()], &Options::new(), false, false);
}

#[test]
fn reference_budget_transaction_matches_serial_on_60k_60k_10_pattern() {
    // Witness: 100,000-byte floor budget with 3 references costing
    // 60,000, 60,000, and 10 bytes across separate shards.
    // Serial accepts #1 (60k), rejects #2 (60k), and accepts #3 (10).
    let big_url = format!("/{}", "a".repeat(59_999)); // exactly 60,000 bytes
    let tiny_url = "/123456789"; // exactly 10 bytes

    let mut doc = String::new();
    let mut cuts = Vec::new();
    doc.push_str("Shard 0 ref: [big]\n\n");
    cuts.push(doc.len());
    doc.push_str("Shard 1 ref: [big]\n\n");
    cuts.push(doc.len());
    doc.push_str("Shard 2 ref: [tiny]\n\n");
    cuts.push(doc.len());
    doc.push_str(&format!("[big]: {big_url}\n[tiny]: {tiny_url}\n"));

    assert!(doc.len() < 100_000, "doc must stay under 100k floor");
    let opts = Options::new();
    let expected = tree_html(&doc, &opts);
    assert_eq!(
        expected.matches(&big_url).count(),
        1,
        "only 1 big ref expands"
    );
    assert_eq!(
        expected.matches(tiny_url).count(),
        1,
        "tiny ref still expands"
    );

    // Test both Tier 1 (low threshold) and Tier 2 (forced cuts) across multiple
    // thread counts and repetitions to exercise concurrent reservation races.
    for &threads in &[2usize, 4, 8] {
        let pool_t1 = ParallelPool::new(
            PoolConfig::new()
                .threads(threads)
                .tier1_min_bytes(64)
                .tier2_min_bytes(usize::MAX),
        );
        let mut saw_t1_replay = false;
        for _ in 0..8 {
            let (got, stats) = pool_t1.to_html_with_stats(&doc, &opts).expect("tier1");
            assert_eq!(got, expected, "Tier 1 budget mismatch (threads={threads})");
            assert_eq!(stats.tier, ExecutionTier::Tier1LeafParallel);
            if stats.budget_replayed_shards > 0 {
                saw_t1_replay = true;
            }
        }
        assert!(
            saw_t1_replay,
            "expected Tier 1 reference-budget replay to trigger (threads={threads})"
        );

        let pool_t2 = ParallelPool::new(PoolConfig::new().threads(threads));
        let mut saw_t2_replay = false;
        for _ in 0..8 {
            let (got, stats) = pool_t2
                .to_html_with_forced_cuts(&doc, &opts, &cuts)
                .expect("tier2");
            assert_eq!(got, expected, "Tier 2 budget mismatch (threads={threads})");
            assert_eq!(stats.tier, ExecutionTier::Tier2SpeculativeChunked);
            if stats.budget_replayed_shards > 0 {
                saw_t2_replay = true;
            }
        }
        assert!(
            saw_t2_replay,
            "expected Tier 2 reference-budget replay to trigger (threads={threads})"
        );
    }
}

#[test]
fn rejected_over_budget_owned_references_stay_linear_without_premature_cloning() {
    // Regression test: an entity-decoded (Cow::Owned / owned_pool) 150 KiB link
    // destination referenced 2,000 times exceeds the document reference budget
    // after the first expansion. Checking cost BEFORE cloning keeps all 1,999
    // rejected references O(1) (~300 MB of avoided copies!).
    let owned_url = format!("/a&amp;{}", "b".repeat(150_000));
    let mut doc = String::with_capacity(200_000);
    doc.push_str(&format!("[big]: {owned_url} \"t&amp;title\"\n\n"));
    let mut cuts = Vec::new();
    for shard in 0..4 {
        if shard > 0 {
            cuts.push(doc.len());
        }
        for _ in 0..500 {
            doc.push_str("[big] ");
        }
        doc.push_str("\n\n");
    }

    let opts = Options::new();
    let t0 = std::time::Instant::now();
    let expected = tree_html(&doc, &opts);
    let serial_ms = t0.elapsed().as_millis();
    assert_eq!(expected.matches("<a href=").count(), 1);
    assert!(
        serial_ms < 2_000,
        "serial over-budget rejected refs took {serial_ms} ms (possible premature clone)"
    );

    let pool = ParallelPool::new(PoolConfig::new().threads(4).tier1_min_bytes(64));
    let t1 = std::time::Instant::now();
    let (got_t1, stats_t1) = pool.to_html_with_stats(&doc, &opts).expect("tier1");
    let t1_ms = t1.elapsed().as_millis();
    assert_eq!(got_t1, expected);
    assert_eq!(stats_t1.tier, ExecutionTier::Tier1LeafParallel);
    assert!(
        t1_ms < 2_000,
        "Tier 1 over-budget rejected refs took {t1_ms} ms"
    );

    let t2 = std::time::Instant::now();
    let (got_t2, stats_t2) = pool
        .to_html_with_forced_cuts(&doc, &opts, &cuts)
        .expect("tier2");
    let t2_ms = t2.elapsed().as_millis();
    assert_eq!(got_t2, expected);
    assert_eq!(stats_t2.tier, ExecutionTier::Tier2SpeculativeChunked);
    assert!(
        t2_ms < 2_000,
        "Tier 2 over-budget rejected refs took {t2_ms} ms"
    );
}
