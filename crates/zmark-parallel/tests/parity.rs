//! Multi-thread byte-for-byte HTML parity tests across Tier 1, Tier 2,
//! Batch LPT + intra-document splitting, CommonMark, GFM, and `Options::safe()`.

use std::sync::Arc;

use zmark_core::basic_html::render_with;
use zmark_core::extension::{CodeHighlighter, Options, RawHtml};
use zmark_core::parser::parse_with;
use zmark_parallel::{ExecutionTier, ParallelPool, PoolConfig};

const SPEC_TXT: &str = include_str!("../../../spec/spec.txt");

fn tree_html(src: &str, opts: &Options) -> String {
    render_with(&parse_with(src, opts), opts)
}

#[cfg(feature = "native-gfm")]
fn gfm_options() -> Options {
    let mut opts = Options::new();
    for ext in zmark_ext::by_name("gfm").expect("gfm preset") {
        opts.extension(ext);
    }
    opts
}

fn build_large_mixed_doc(target_bytes: usize) -> String {
    let mut doc = String::with_capacity(target_bytes + 4096);
    let mut sec = 0usize;
    while doc.len() < target_bytes {
        doc.push_str(&format!("# Section {sec}\n\n"));
        doc.push_str("Paragraph with *emphasis*, **strong**, `code`, ~~strike~~, https://example.com/a, alice@example.com, and [ref-link][r0].\n\n");
        doc.push_str("- [x] done item\n- [ ] pending item with `inline`\n  - nested *item*\n\n");
        doc.push_str("> Quoted line with **bold** & <tag>\n> second line\n\n");
        doc.push_str("| Col A | Col B | Col C |\n| :--- | :---: | ---: |\n| `val` | *em* | [link](https://example.com) |\n| [a](https://example.com) *mix* | **b** `c` | 3 |\n\n");
        doc.push_str("```rust\nfn demo(x: i32) -> bool { x < 10 && x > 0 }\n```\n\n");
        sec += 1;
    }
    doc.push_str("[r0]: https://example.com/ref \"Reference Title\"\n");
    doc
}

#[test]
fn tier1_spec_txt_matches_serial_across_threads_and_policies() {
    #[allow(unused_mut)]
    let mut option_sets = vec![("cm", Options::new()), ("safe", Options::safe())];
    #[cfg(feature = "native-gfm")]
    option_sets.push(("gfm", gfm_options()));

    let mut cm_esc = Options::new();
    cm_esc.raw_html(RawHtml::Escape);
    option_sets.push(("cm_escape", cm_esc));

    #[cfg(feature = "native-gfm")]
    {
        let mut gfm_omit = gfm_options();
        gfm_omit.raw_html(RawHtml::Omit);
        option_sets.push(("gfm_omit", gfm_omit));
    }

    for (name, opts) in &option_sets {
        let expected = tree_html(SPEC_TXT, opts);
        for &threads in &[1usize, 2, 4, 8] {
            let pool = ParallelPool::new(PoolConfig::new().threads(threads));
            let (got, stats) = pool
                .to_html_with_stats(SPEC_TXT, opts)
                .expect("parallel spec");
            assert_eq!(
                got, expected,
                "spec.txt mismatch ({name}, threads={threads})"
            );
            if threads == 1 {
                assert_eq!(stats.tier, ExecutionTier::Serial);
            } else {
                assert_eq!(
                    stats.tier,
                    ExecutionTier::Tier1LeafParallel,
                    "expected Tier 1 on 205 KiB spec.txt ({name}, threads={threads})"
                );
                assert!(stats.shards_emitted >= 2);
            }

            let shared = pool
                .to_html_shared(Arc::from(SPEC_TXT), opts)
                .expect("shared spec");
            assert_eq!(shared, expected);

            let chunks = pool.to_html_chunks(SPEC_TXT, opts).expect("chunks spec");
            assert_eq!(chunks.concat(), expected);
        }
    }
}

#[test]
fn tier2_large_doc_matches_serial_across_thread_counts() {
    let doc = build_large_mixed_doc(320 * 1024);
    #[allow(unused_mut)]
    let mut option_sets = vec![("cm", Options::new()), ("safe", Options::safe())];
    #[cfg(feature = "native-gfm")]
    option_sets.push(("gfm", gfm_options()));
    for (name, opts) in option_sets {
        let expected = tree_html(&doc, &opts);
        for &threads in &[1usize, 2, 4, 8, 12] {
            let pool = ParallelPool::new(PoolConfig::new().threads(threads));
            let (got, stats) = pool.to_html_with_stats(&doc, &opts).expect("tier2");
            assert_eq!(
                got, expected,
                "large doc mismatch ({name}, threads={threads})"
            );
            if threads == 1 {
                assert_eq!(stats.tier, ExecutionTier::Serial);
            } else {
                assert_eq!(
                    stats.tier,
                    ExecutionTier::Tier2SpeculativeChunked,
                    "expected Tier 2 on 320 KiB doc ({name}, threads={threads})"
                );
                assert!(stats.chunks_created >= 2);
                assert!(stats.speculative_bytes > 0);
            }

            let chunks = pool.to_html_chunks(&doc, &opts).expect("tier2 chunks");
            assert_eq!(chunks.concat(), expected);
        }
    }
}

#[test]
fn batch_lpt_with_large_straggler_matches_serial_and_enforces_input_limits() {
    let mut docs: Vec<String> = Vec::new();
    for i in 0..40 {
        docs.push(format!(
            "# Doc {i}\n\nParagraph {i} with *em*, `code`, and https://example.com/{i}.\n\n- a\n- b\n"
        ));
    }
    // Insert 205 KiB `spec.txt` in the middle to verify LPT + intra-doc
    // splitting preserves exact input order!
    docs.insert(17, SPEC_TXT.to_owned());

    #[allow(unused_mut)]
    let mut batch_option_sets = vec![("cm", Options::new())];
    #[cfg(feature = "native-gfm")]
    batch_option_sets.push(("gfm", gfm_options()));
    for (name, opts) in batch_option_sets {
        let expected: Vec<String> = docs.iter().map(|d| tree_html(d, &opts)).collect();

        for &threads in &[1usize, 2, 4, 8] {
            let pool = ParallelPool::new(PoolConfig::new().threads(threads));
            let (got, stats) = pool
                .render_batch_with_stats(&docs, &opts)
                .expect("render_batch");
            assert_eq!(got.len(), expected.len());
            for (idx, (a, b)) in got.iter().zip(&expected).enumerate() {
                assert_eq!(a, b, "batch doc {idx} mismatch ({name}, threads={threads})");
            }
            if threads > 1 {
                assert_eq!(stats.tier, ExecutionTier::Batch);
                assert!(
                    stats.shards_emitted > docs.len(),
                    "expected spec.txt to split into multiple Stage-3 shards in batch: {stats:?}"
                );
            }
        }
    }

    // Input-size limit checked before parallel dispatch (`render_batch` fails
    // fast; `try_render_batch` reports per-doc errors while rendering others).
    let mut limited = Options::new();
    limited.max_input_bytes(1024);
    let pool = ParallelPool::new(PoolConfig::new().threads(4));
    assert!(pool.to_html(SPEC_TXT, &limited).is_err());
    assert!(pool.render_batch(&docs, &limited).is_err());

    let per_doc = pool.try_render_batch(&docs, &limited);
    assert_eq!(per_doc.len(), docs.len());
    assert!(per_doc[17].is_err(), "oversized spec.txt must fail");
    assert_eq!(
        per_doc[0].as_ref().expect("small doc succeeds"),
        &tree_html(&docs[0], &limited)
    );
}

#[test]
fn pr61_regressions_and_canonical_gfm_helper_match_tree_in_tier1_and_tier2() {
    struct EchoHighlighter;
    impl CodeHighlighter for EchoHighlighter {
        fn highlight(&self, _code: &str, language: &str) -> Option<String> {
            Some(format!("<hl lang=\"{language}\"/>"))
        }
    }

    let regressions = "\
[[a](b)[x]](c)\n\n\
[[a](b)[x]][r]\n\n\
[r]: /c\n\n\
```a&#10;b\ncode\n```\n\n\
```a&#12;b\ncode\n```\n\n\
```a\x0Cb\ncode\n```\n\n\
```a&NewLine;b\ncode\n```\n\n\
```a&#9;b\ncode\n```\n\n\
```a&#11;b\ncode\n```\n\n\
```a&#13;b\ncode\n```\n\n\
```language-a&#10;b\ncode\n```\n\n";

    // Build padded Tier 1 (~80 KiB) and Tier 2 (~300 KiB) documents embedding
    // the PR #61 regressions across multiple chunks.
    let mut tier1_doc = String::with_capacity(96 * 1024);
    tier1_doc.push_str(regressions);
    tier1_doc.push_str(&build_large_mixed_doc(80 * 1024));
    tier1_doc.push_str(regressions);

    let mut tier2_doc = String::with_capacity(320 * 1024);
    tier2_doc.push_str(regressions);
    tier2_doc.push_str(&build_large_mixed_doc(300 * 1024));
    tier2_doc.push_str(regressions);

    let pool = ParallelPool::new(PoolConfig::new().threads(4));
    #[allow(unused_mut)]
    let mut option_sets = vec![("cm", Options::new())];
    #[cfg(feature = "native-gfm")]
    option_sets.push(("gfm_helper", zmark_parallel::gfm_options()));

    for (label, opts) in option_sets {
        let expected1 = tree_html(&tier1_doc, &opts);
        let (got1, stats1) = pool
            .to_html_with_stats(&tier1_doc, &opts)
            .expect("tier1 regressions");
        assert_eq!(got1, expected1, "Tier 1 mismatch ({label})");
        assert_eq!(
            stats1.tier,
            ExecutionTier::Tier1LeafParallel,
            "expected Tier 1 ({label})"
        );

        let expected2 = tree_html(&tier2_doc, &opts);
        let (got2, stats2) = pool
            .to_html_with_stats(&tier2_doc, &opts)
            .expect("tier2 regressions");
        assert_eq!(got2, expected2, "Tier 2 mismatch ({label})");
        assert_eq!(
            stats2.tier,
            ExecutionTier::Tier2SpeculativeChunked,
            "expected Tier 2 ({label})"
        );
    }

    // Highlighter path falls back to serial and still matches the tree oracle,
    // receiving the decoded language `a` on info string `a&#10;b`.
    let mut hl_opts = Options::new();
    hl_opts.highlighter(Arc::new(EchoHighlighter));
    let expected_hl = tree_html(&tier1_doc, &hl_opts);
    let (got_hl, stats_hl) = pool
        .to_html_with_stats(&tier1_doc, &hl_opts)
        .expect("highlighter fallback");
    assert_eq!(got_hl, expected_hl);
    assert_eq!(stats_hl.tier, ExecutionTier::Serial);
    assert!(
        got_hl.contains("<hl lang=\"a\"/>"),
        "expected highlighter to receive decoded language `a` on `a&#10;b`"
    );

    // Delegating spoof wrapper around canonical `tables()` must be rejected
    // by both Tier 1 and Tier 2, falling back to `ExecutionTier::Serial` and
    // preserving its own non-table output.
    #[cfg(feature = "native-gfm")]
    {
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

        for (label, doc) in [("tier1", &tier1_doc), ("tier2", &tier2_doc)] {
            let expected = tree_html(doc, &spoof_opts);
            let (got, stats) = pool
                .to_html_with_stats(doc, &spoof_opts)
                .expect("spoof fallback");
            assert_eq!(got, expected, "spoof delegate parity mismatch ({label})");
            assert_eq!(
                stats.tier,
                ExecutionTier::Serial,
                "delegating spoof wrapper must fall back to Serial ({label})"
            );
            assert!(
                !got.contains("<table>"),
                "delegating spoof wrapper must preserve non-table behavior ({label})"
            );
        }
    }
}

#[cfg(feature = "native-gfm")]
#[test]
fn all_32_gfm_masks_match_tree_in_tier1_tier2_forced_cuts_and_batch() {
    let unit = "\
# Section

| ~~s~~ | www.x.co | a@b.co | <title>t</title> |
| :--- | :---: | ---: | --- |
| a\\|b | *em* | `code` | a&#64;b.co |

- [x] ~~done~~ and www.x.co
- [ ] <script>x</script> and [ref][r0]

> <textarea>raw</textarea>
> ~*a*~ and ~~strike~~

```rust
let x = 1;
```

";
    let mut doc = String::with_capacity(48 * 1024);
    while doc.len() < 40 * 1024 {
        doc.push_str(unit);
    }
    doc.push_str("[r0]: /ref&amp;0 \"Title &amp; 0\"\n");

    // Pick forced line-start cuts inside the document (including inside table/quote/fence).
    let line_starts: Vec<usize> = doc
        .match_indices('\n')
        .map(|(i, _)| i + 1)
        .filter(|&i| i > 0 && i < doc.len())
        .collect();
    let forced_cuts = [
        line_starts[line_starts.len() / 4],
        line_starts[line_starts.len() / 2],
        line_starts[(line_starts.len() * 3) / 4],
    ];

    let pool = ParallelPool::new(
        PoolConfig::new()
            .threads(4)
            .tier1_min_bytes(4 * 1024)
            .tier2_min_bytes(16 * 1024)
            .batch_split_min_bytes(8 * 1024),
    );
    let tier1_pool = ParallelPool::new(
        PoolConfig::new()
            .threads(4)
            .tier1_min_bytes(4 * 1024)
            .tier2_min_bytes(usize::MAX),
    );
    let batch_docs = [&doc[..1024], doc.as_str(), unit];

    for mask in 0u8..=31 {
        let mut opts = Options::new();
        for bit in 0..5 {
            if (mask & (1u8 << bit)) != 0 {
                let ext = match bit {
                    0 => zmark_ext::tables(),
                    1 => zmark_ext::strikethrough(),
                    2 => zmark_ext::autolink(),
                    3 => zmark_ext::tasklist(),
                    4 => zmark_ext::tagfilter(),
                    _ => unreachable!(),
                };
                opts.extension(ext);
            }
        }
        let expected = tree_html(&doc, &opts);

        // Tier 1
        let (t1_html, t1_stats) = tier1_pool
            .to_html_with_stats(&doc, &opts)
            .expect("tier1 ok");
        assert_eq!(t1_html, expected, "Tier 1 mismatch for mask={mask:#07b}");
        assert_eq!(
            t1_stats.tier,
            ExecutionTier::Tier1LeafParallel,
            "expected Tier 1 activation for mask={mask:#07b}"
        );

        // Tier 2 with forced cuts
        let (t2_html, t2_stats) = pool
            .to_html_with_forced_cuts(&doc, &opts, &forced_cuts)
            .expect("tier2 forced ok");
        assert_eq!(
            t2_html, expected,
            "Tier 2 forced-cuts mismatch for mask={mask:#07b}"
        );
        assert_eq!(
            t2_stats.tier,
            ExecutionTier::Tier2SpeculativeChunked,
            "expected Tier 2 activation for mask={mask:#07b}"
        );

        // Batch
        let (batch_out, batch_stats) = pool
            .render_batch_with_stats(&batch_docs, &opts)
            .expect("batch ok");
        assert_eq!(
            batch_stats.tier,
            ExecutionTier::Batch,
            "expected Batch activation for mask={mask:#07b}"
        );
        assert_eq!(
            batch_out[1], expected,
            "Batch large doc mismatch for mask={mask:#07b}"
        );
        assert_eq!(
            batch_out[2],
            tree_html(unit, &opts),
            "Batch small doc mismatch for mask={mask:#07b}"
        );
    }
}

#[test]
fn stateful_failing_highlighter_is_rejected_from_workers_and_matches_tree() {
    use std::sync::Mutex;

    struct StatefulHighlighter {
        calls: Arc<Mutex<Vec<(String, String)>>>,
        error: Mutex<Option<String>>,
    }

    impl CodeHighlighter for StatefulHighlighter {
        fn highlight(&self, code: &str, lang: &str) -> Option<String> {
            self.calls
                .lock()
                .unwrap()
                .push((lang.to_owned(), code.to_owned()));
            match lang {
                "rust" => Some(format!("<hl>{code}</hl>")),
                "fail" => {
                    let mut slot = self.error.lock().unwrap();
                    slot.get_or_insert_with(|| "parallel-serial-boom".to_owned());
                    None
                }
                _ => None,
            }
        }

        fn take_error(&self) -> Option<String> {
            self.error.lock().unwrap().take()
        }
    }

    let mut doc = String::from(
        "| ~~s~~ | a@b.co |\n| - | - |\n| 1 | 2 |\n\n```rust\nlet x = 1;\n```\n\n```fail\n<bad>\n```\n\n```rust\nthis block exceeds the twenty byte highlight limit\n```\n\n",
    );
    while doc.len() < 72 * 1024 {
        doc.push_str("Plain padding paragraph with *emphasis* and `code`.\n\n");
    }

    let pool = ParallelPool::new(
        PoolConfig::new()
            .threads(4)
            .tier1_min_bytes(1024)
            .tier2_min_bytes(8 * 1024),
    );

    #[allow(unused_mut)]
    let mut masks: Vec<u8> = vec![0];
    #[cfg(feature = "native-gfm")]
    masks.extend([0b0_0001, 0b0_0110, 0b1_1111]);

    for mask in masks {
        let tree_calls = Arc::new(Mutex::new(Vec::new()));
        let par_calls = Arc::new(Mutex::new(Vec::new()));

        let build = |calls: Arc<Mutex<Vec<(String, String)>>>| {
            let mut opts = Options::new();
            #[cfg(feature = "native-gfm")]
            for bit in 0..5 {
                if (mask & (1u8 << bit)) != 0 {
                    let ext = match bit {
                        0 => zmark_ext::tables(),
                        1 => zmark_ext::strikethrough(),
                        2 => zmark_ext::autolink(),
                        3 => zmark_ext::tasklist(),
                        4 => zmark_ext::tagfilter(),
                        _ => unreachable!(),
                    };
                    opts.extension(ext);
                }
            }
            opts.max_highlight_bytes(20);
            opts.highlighter(Arc::new(StatefulHighlighter {
                calls,
                error: Mutex::new(None),
            }));
            opts
        };

        let tree_opts = build(Arc::clone(&tree_calls));
        let expected = tree_html(&doc, &tree_opts);
        let expected_err = tree_opts.code_highlighter().and_then(|h| h.take_error());

        let par_opts = build(Arc::clone(&par_calls));
        let (got, stats) = pool
            .to_html_with_stats(&doc, &par_opts)
            .expect("parallel serial fallback ok");
        let got_err = par_opts.code_highlighter().and_then(|h| h.take_error());

        assert_eq!(
            stats.tier,
            ExecutionTier::Serial,
            "CodeHighlighter MUST stay off parallel worker threads (mask={mask:#07b})"
        );
        assert_eq!(got, expected, "HTML mismatch (mask={mask:#07b})");
        assert_eq!(
            *par_calls.lock().unwrap(),
            *tree_calls.lock().unwrap(),
            "single-invocation count/order mismatch (mask={mask:#07b})"
        );
        assert_eq!(
            got_err, expected_err,
            "error latch mismatch (mask={mask:#07b})"
        );
    }
}

#[test]
fn to_html_into_reuses_capacity_without_reallocating_and_matches_to_html() {
    let small_doc = "# Small\n\nParagraph with *emphasis* and `code`.\n";
    let tier1_doc = SPEC_TXT;
    let tier2_doc = build_large_mixed_doc(320 * 1024);

    let pool = ParallelPool::new(PoolConfig::new().threads(4));
    #[allow(unused_mut)]
    let mut option_sets = vec![("cm", Options::new()), ("safe", Options::safe())];
    #[cfg(feature = "native-gfm")]
    option_sets.push(("gfm", gfm_options()));

    for (name, opts) in &option_sets {
        for (tier_label, doc, expected_tier) in [
            ("serial", small_doc, ExecutionTier::Serial),
            ("tier1", tier1_doc, ExecutionTier::Tier1LeafParallel),
            (
                "tier2",
                tier2_doc.as_str(),
                ExecutionTier::Tier2SpeculativeChunked,
            ),
        ] {
            let expected = pool.to_html(doc, opts).expect("to_html");
            assert_eq!(expected, tree_html(doc, opts));

            let mut out = String::from("stale prefix that must be cleared");
            let first_stats = pool
                .to_html_into_with_stats(doc, opts, &mut out)
                .expect("warmup to_html_into");
            assert_eq!(out, expected, "warmup mismatch ({name}, {tier_label})");
            assert_eq!(first_stats.tier, expected_tier);

            let warm_ptr = out.as_ptr();
            let warm_cap = out.capacity();
            assert!(warm_cap >= expected.len());

            for round in 0..8 {
                pool.to_html_into(doc, opts, &mut out)
                    .expect("repeated to_html_into");
                assert_eq!(
                    out, expected,
                    "round {round} mismatch ({name}, {tier_label})"
                );
                assert_eq!(
                    out.as_ptr(),
                    warm_ptr,
                    "to_html_into reallocated buffer on round {round} ({name}, {tier_label})"
                );
                assert_eq!(
                    out.capacity(),
                    warm_cap,
                    "to_html_into changed capacity on round {round} ({name}, {tier_label})"
                );
            }
        }
    }

    // InputTooLarge clears caller buffer without leaving stale HTML.
    let mut limited = Options::new();
    limited.max_input_bytes(16);
    let mut out = String::from("stale");
    assert!(pool.to_html_into(tier1_doc, &limited, &mut out).is_err());
    assert!(out.is_empty());
}

#[test]
fn to_html_chunks_into_recycles_shard_capacities_and_supports_external_vectored_io() {
    use std::io::{self, IoSlice, Write};

    fn write_chunks_vectored<W: Write>(chunks: &[String], writer: &mut W) -> io::Result<()> {
        let mut idx = 0usize;
        let mut offset = 0usize;
        let mut slices: Vec<IoSlice<'_>> = Vec::with_capacity(chunks.len());
        while idx < chunks.len() {
            if offset >= chunks[idx].len() {
                idx += 1;
                offset = 0;
                continue;
            }
            slices.clear();
            slices.push(IoSlice::new(&chunks[idx].as_bytes()[offset..]));
            for chunk in &chunks[idx + 1..] {
                if !chunk.is_empty() {
                    slices.push(IoSlice::new(chunk.as_bytes()));
                }
            }
            match writer.write_vectored(&slices) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "vectored write made zero progress",
                    ));
                }
                Ok(mut written) => {
                    while idx < chunks.len() && written > 0 {
                        let rem = chunks[idx].len() - offset;
                        if written >= rem {
                            written -= rem;
                            idx += 1;
                            offset = 0;
                        } else {
                            offset += written;
                            written = 0;
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    struct PartialInterruptedWriter {
        buf: Vec<u8>,
        step: usize,
        max_per_call: usize,
    }

    impl Write for PartialInterruptedWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.write_vectored(&[IoSlice::new(buf)])
        }

        fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
            self.step += 1;
            if self.step % 5 == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "simulated eintr",
                ));
            }
            let mut budget = self.max_per_call;
            let mut written = 0usize;
            for slice in bufs {
                if budget == 0 {
                    break;
                }
                let take = slice.len().min(budget);
                self.buf.extend_from_slice(&slice[..take]);
                written += take;
                budget -= take;
            }
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let small_doc = "# Small\n\nOne *two*.\n";
    let tier1_doc = SPEC_TXT;
    let tier2_doc = build_large_mixed_doc(320 * 1024);

    let pool = ParallelPool::new(PoolConfig::new().threads(4));
    #[allow(unused_mut)]
    let mut option_sets = vec![("cm", Options::new())];
    #[cfg(feature = "native-gfm")]
    option_sets.push(("gfm", gfm_options()));

    for (name, opts) in &option_sets {
        for (tier_label, doc, expected_tier) in [
            ("serial", small_doc, ExecutionTier::Serial),
            ("tier1", tier1_doc, ExecutionTier::Tier1LeafParallel),
            (
                "tier2",
                tier2_doc.as_str(),
                ExecutionTier::Tier2SpeculativeChunked,
            ),
        ] {
            let expected = pool.to_html(doc, opts).expect("to_html");
            let mut chunks: Vec<String> = vec!["stale".to_owned(), "chunk".to_owned()];

            let stats0 = pool
                .to_html_chunks_into_with_stats(doc, opts, &mut chunks)
                .expect("warmup chunks");
            assert_eq!(stats0.tier, expected_tier);
            assert_eq!(
                chunks.concat(),
                expected,
                "warmup chunks mismatch ({name}, {tier_label})"
            );

            // Second call stabilizes shard capacities if warmup recycled stale small strings.
            pool.to_html_chunks_into(doc, opts, &mut chunks)
                .expect("stabilize chunks");
            assert_eq!(chunks.concat(), expected);

            let vec_ptr = chunks.as_ptr();
            let vec_cap = chunks.capacity();
            let shard_ptrs: Vec<(*const u8, usize)> =
                chunks.iter().map(|s| (s.as_ptr(), s.capacity())).collect();

            for round in 0..8 {
                let stats = pool
                    .to_html_chunks_into_with_stats(doc, opts, &mut chunks)
                    .expect("warm chunks_into");
                assert_eq!(stats.tier, expected_tier);
                assert_eq!(chunks.concat(), expected);
                assert_eq!(
                    chunks.as_ptr(),
                    vec_ptr,
                    "outer Vec reallocated on round {round} ({name}, {tier_label})"
                );
                assert_eq!(
                    chunks.capacity(),
                    vec_cap,
                    "outer Vec changed capacity on round {round} ({name}, {tier_label})"
                );
                let got_ptrs: Vec<(*const u8, usize)> =
                    chunks.iter().map(|s| (s.as_ptr(), s.capacity())).collect();
                assert_eq!(
                    got_ptrs, shard_ptrs,
                    "shard buffers reallocated on round {round} ({name}, {tier_label})"
                );
            }

            // Stream owned chunks through an external partial/EINTR vectored writer.
            let mut sink = PartialInterruptedWriter {
                buf: Vec::with_capacity(expected.len()),
                step: 0,
                max_per_call: 4093,
            };
            write_chunks_vectored(&chunks, &mut sink).expect("vectored write");
            assert_eq!(
                sink.buf,
                expected.as_bytes(),
                "vectored write mismatch ({name}, {tier_label})"
            );
        }
    }

    // InputTooLarge clears caller chunk vec.
    let mut limited = Options::new();
    limited.max_input_bytes(16);
    let mut chunks = vec!["stale".to_owned()];
    assert!(
        pool.to_html_chunks_into(tier1_doc, &limited, &mut chunks)
            .is_err()
    );
    assert!(chunks.is_empty());
}

#[test]
fn monolithic_root_lists_and_alternating_lists_quotes_shard_and_match_tree() {
    // 1. Monolithic tight & loose root lists (ordered start=7 and unordered/tasklist)
    // with nested lists and blockquotes inside depth-1 items.
    let mut tight_ol = String::with_capacity(96 * 1024);
    for i in 0..900usize {
        let n = 7 + i;
        let pad = " ".repeat(format!("{n}. ").len());
        if i % 15 == 0 {
            tight_ol.push_str(&format!(
                "{n}. Item {i} with *em* and nested list:\n{pad}- nested a\n{pad}- nested b\n"
            ));
        } else if i % 15 == 7 {
            tight_ol.push_str(&format!(
                "{n}. Item {i} with quote:\n{pad}> quoted **bold**\n"
            ));
        } else {
            tight_ol.push_str(&format!(
                "{n}. Item {i} plain *text* `code` [link](https://example.com/{i})\n"
            ));
        }
    }

    let mut loose_ul = String::with_capacity(96 * 1024);
    for i in 0..900usize {
        if i % 10 == 0 {
            loose_ul.push_str(&format!(
                "- [x] Task {i} ~~done~~\n\n  > quote inside loose item\n\n  - tight child 1\n  - tight child 2\n\n"
            ));
        } else {
            loose_ul.push_str(&format!(
                "- [ ] Task {i} with https://example.com/{i} and `code`\n\n"
            ));
        }
    }

    let pool_t1 = ParallelPool::new(
        PoolConfig::new()
            .threads(4)
            .tier1_min_bytes(8 * 1024)
            .tier2_min_bytes(usize::MAX),
    );
    #[allow(unused_mut)]
    let mut cases: Vec<(&str, &str, Options)> = vec![
        ("tight_ol_cm", &tight_ol, Options::new()),
        ("loose_ul_cm", &loose_ul, Options::new()),
    ];
    #[cfg(feature = "native-gfm")]
    cases.push(("loose_tasklist_gfm", &loose_ul, gfm_options()));

    for (label, doc, opts) in &cases {
        let expected = tree_html(doc, opts);
        let (got, stats) = pool_t1.to_html_with_stats(doc, opts).expect("tier1 list");
        assert_eq!(got, expected, "{label} mismatch");
        assert_eq!(stats.tier, ExecutionTier::Tier1LeafParallel);
        assert_eq!(
            stats.shards_emitted, 4,
            "{label} should shard depth-1 root list across 4 threads: {stats:?}"
        );
        let mut chunks = Vec::new();
        let cstats = pool_t1
            .to_html_chunks_into_with_stats(doc, opts, &mut chunks)
            .expect("chunks list");
        assert_eq!(cstats.shards_emitted, 4);
        assert_eq!(chunks.concat(), expected, "{label} chunks mismatch");
    }

    // 2. Regression: alternating root lists and blockquotes where
    // every blank line is followed by `-` or `>` must stay on Tier 2 without
    // false downgrade to Tier 1.
    let unit = "\
- item one with *emphasis* and `code`
- item two with **strong** text
  - nested item

> quoted paragraph line one
> quoted paragraph line two

";
    let mut lists_quotes = String::with_capacity(300 * 1024);
    while lists_quotes.len() < 280 * 1024 {
        lists_quotes.push_str(unit);
    }
    let opts = Options::new();
    let expected_lq = tree_html(&lists_quotes, &opts);
    let pool_t2 = ParallelPool::new(PoolConfig::new().threads(4));
    let (got_lq, stats_lq) = pool_t2
        .to_html_with_stats(&lists_quotes, &opts)
        .expect("lists_quotes tier2");
    assert_eq!(got_lq, expected_lq);
    assert_eq!(
        stats_lq.tier,
        ExecutionTier::Tier2SpeculativeChunked,
        "lists_quotes must NOT false-downgrade to Tier 1: {stats_lq:?}"
    );
    assert!(stats_lq.chunks_created >= 4);
    assert!(
        stats_lq.repaired_bytes * 20 < lists_quotes.len(),
        "lists_quotes repair should remain tiny: {stats_lq:?}"
    );
}
