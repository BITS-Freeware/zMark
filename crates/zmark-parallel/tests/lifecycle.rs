//! Pool lifecycle, spin/park stress, concurrent callers,
//! highlighter/extension serial exclusion, panic recovery, and re-entrancy
//! tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use zmark_core::extension::{CodeHighlighter, Extension, Options};
use zmark_parallel::{ExecutionTier, ParallelPool, PoolConfig};

/// Stateful counter highlighter: verifies strict serial exclusion (decision 0101)
/// (always called in deterministic document order `0, 1, 2, ...`, never
/// concurrently or speculatively!).
struct CountingHighlighter {
    calls: AtomicUsize,
}

impl CodeHighlighter for CountingHighlighter {
    fn highlight(&self, _code: &str, language: &str) -> Option<String> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        Some(format!("HL:{language}:{n}"))
    }
}

/// Panicking highlighter used to verify unwind safety and pool health after
/// recovery.
struct PanickingHighlighter;

impl CodeHighlighter for PanickingHighlighter {
    fn highlight(&self, _code: &str, _language: &str) -> Option<String> {
        panic!("intentional highlighter panic");
    }
}

/// Re-entrant highlighter that calls back into a `ParallelPool` (testing both
/// `A -> A` and `A -> B -> A` re-entry without deadlocking!).
struct ReentrantHighlighter {
    pool_a: Arc<ParallelPool>,
    pool_b: Option<Arc<ParallelPool>>,
}

impl CodeHighlighter for ReentrantHighlighter {
    fn highlight(&self, code: &str, _language: &str) -> Option<String> {
        let inner_opts = Options::new();
        let a = self.pool_a.to_html(code, &inner_opts).expect("reentrant A");
        if let Some(b) = &self.pool_b {
            let b_html = b.to_html(code, &inner_opts).expect("reentrant B");
            assert_eq!(a, b_html);
        }
        Some(a)
    }
}

struct DummyCustomExt;

impl Extension for DummyCustomExt {
    fn name(&self) -> &'static str {
        "dummy-custom-ext"
    }
}

#[test]
fn park_and_wake_zero_spin_stress_has_no_lost_wakeups() {
    let pool = ParallelPool::try_new(
        PoolConfig::new()
            .threads(4)
            .max_spin_us(0)
            .tier1_min_bytes(64),
    )
    .expect("pool creation");
    let doc = "# Heading\n\nParagraph 1.\n\nParagraph 2.\n\nParagraph 3.\n\nParagraph 4.\n";
    let opts = Options::new();
    let expected = zmark_core::to_html(doc, &opts).expect("serial");

    for _ in 0..200 {
        let (got, stats) = pool.to_html_with_stats(doc, &opts).expect("zero-spin");
        assert_eq!(got, expected);
        assert_eq!(stats.tier, ExecutionTier::Tier1LeafParallel);
    }
}

#[test]
fn concurrent_callers_sharing_arc_pool_produce_exact_html() {
    let pool = Arc::new(ParallelPool::new(
        PoolConfig::new().threads(4).tier1_min_bytes(64),
    ));
    let doc = "# A\n\nOne *two* three.\n\n# B\n\nFour **five** six.\n\n# C\n\n`seven`\n";
    let expected = zmark_core::to_html(doc, &Options::new()).expect("serial");

    let mut handles = Vec::new();
    for _ in 0..4 {
        let p = Arc::clone(&pool);
        let exp = expected.clone();
        handles.push(thread::spawn(move || {
            let opts = Options::new();
            for _ in 0..50 {
                let got = p.to_html(doc, &opts).expect("concurrent");
                assert_eq!(got, exp);
            }
        }));
    }
    for h in handles {
        h.join().expect("caller thread succeeded");
    }
}

#[test]
fn highlighters_and_custom_extensions_fall_back_serially_and_recover_from_panic() {
    let pool = ParallelPool::new(
        PoolConfig::new()
            .threads(4)
            .tier1_min_bytes(32)
            .tier2_min_bytes(64),
    );
    let doc = "```rust\na\n```\n\n```rust\nb\n```\n\n```rust\nc\n```\n\n```rust\nd\n```\n";

    // 1. Stateful counting highlighter executes strictly serially in order.
    let mut opts_hl = Options::new();
    opts_hl.highlighter(Arc::new(CountingHighlighter {
        calls: AtomicUsize::new(0),
    }));
    let (got, stats) = pool.to_html_with_stats(doc, &opts_hl).expect("hl doc");
    assert_eq!(stats.tier, ExecutionTier::Serial);
    assert_eq!(stats.fallback_bytes, doc.len());
    assert!(got.contains("HL:rust:0"));
    assert!(got.contains("HL:rust:1"));
    assert!(got.contains("HL:rust:2"));
    assert!(got.contains("HL:rust:3"));

    // 2. Arbitrary custom extension executes serially in both single-doc & batch.
    let mut opts_ext = Options::new();
    opts_ext.extension(Arc::new(DummyCustomExt));
    let (_, ext_stats) = pool.to_html_with_stats(doc, &opts_ext).expect("ext doc");
    assert_eq!(ext_stats.tier, ExecutionTier::Serial);
    let (_, batch_ext_stats) = pool
        .render_batch_with_stats(&[doc, doc], &opts_ext)
        .expect("ext batch");
    assert_eq!(batch_ext_stats.tier, ExecutionTier::Serial);

    // 3. Panicking highlighter unwinds cleanly without poisoning the pool.
    let mut opts_panic = Options::new();
    opts_panic.highlighter(Arc::new(PanickingHighlighter));
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = pool.to_html(doc, &opts_panic);
    }));
    assert!(res.is_err(), "expected panic propagation");

    // Pool MUST remain 100% healthy and parallel after the panic!
    let (after, after_stats) = pool
        .to_html_with_stats(doc, &Options::new())
        .expect("post-panic");
    assert_eq!(after, zmark_core::to_html(doc, &Options::new()).unwrap());
    assert_eq!(after_stats.tier, ExecutionTier::Tier1LeafParallel);
}

#[test]
fn reentrant_pool_calls_never_deadlock() {
    let pool_a = Arc::new(ParallelPool::new(
        PoolConfig::new().threads(4).tier1_min_bytes(16),
    ));
    let pool_b = Arc::new(ParallelPool::new(
        PoolConfig::new().threads(2).tier1_min_bytes(16),
    ));

    let mut opts = Options::new();
    opts.highlighter(Arc::new(ReentrantHighlighter {
        pool_a: Arc::clone(&pool_a),
        pool_b: Some(Arc::clone(&pool_b)),
    }));

    let doc = "```md\n*nested* **markdown**\n```\n";
    let html = pool_a.to_html(doc, &opts).expect("reentrant call");
    assert!(html.contains("<em>nested</em> <strong>markdown</strong>"));
}

#[test]
fn pool_config_heuristics_and_drop_lifecycle() {
    assert!(PoolConfig::new().resolved_threads() >= 1);
    assert!(PoolConfig::batch().resolved_threads() >= 1);
    assert_eq!(PoolConfig::new().threads(0).resolved_threads(), 1);
    assert_eq!(PoolConfig::new().threads(3).resolved_threads(), 3);

    for t in [1usize, 2, 4, 8] {
        for spin in [0u32, 50] {
            let pool = ParallelPool::try_new(PoolConfig::new().threads(t).max_spin_us(spin))
                .expect("spawn");
            assert_eq!(pool.thread_count(), t);
            let html = pool.to_html("*ok*", &Options::new()).expect("render");
            assert_eq!(html, "<p><em>ok</em></p>\n");
            drop(pool);
        }
    }
}

#[test]
fn repeated_create_render_subset_and_drop_lifecycle_stress() {
    let two_block_doc = format!(
        "# First\n\n{}\n\n# Second\n\n{}\n",
        "word ".repeat(64),
        "word ".repeat(64)
    );
    let opts = Options::new();
    let expected = zmark_core::to_html(&two_block_doc, &opts).expect("serial");

    for round in 0..16 {
        let spin = if round % 2 == 0 { 0 } else { 50 };
        let pool = ParallelPool::try_new(
            PoolConfig::new()
                .threads(6)
                .max_spin_us(spin)
                .tier1_min_bytes(64),
        )
        .expect("spawn");
        // Document with 2 top-level blocks wakes only a subset of the 6-thread pool.
        let (got, stats) = pool
            .to_html_with_stats(&two_block_doc, &opts)
            .expect("subset tier1");
        assert_eq!(got, expected);
        assert_eq!(stats.tier, ExecutionTier::Tier1LeafParallel);
        drop(pool);
    }
}

#[test]
fn batch_resolves_as_ref_once_before_locking_and_never_deadlocks_on_reentry() {
    struct StatefulReentrantDoc {
        pool: Arc<ParallelPool>,
        calls: AtomicUsize,
        first: String,
        second_oversized: String,
    }

    impl AsRef<str> for StatefulReentrantDoc {
        fn as_ref(&self) -> &str {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            // Re-enter the SAME pool inside `AsRef<str>`: would deadlock if
            // `dispatch_lock` were held when `as_ref()` is invoked!
            let inner = self
                .pool
                .to_html("*reentrant*", &Options::new())
                .expect("reentrant render inside AsRef");
            assert_eq!(inner, "<p><em>reentrant</em></p>\n");
            if n == 0 {
                &self.first
            } else {
                &self.second_oversized
            }
        }
    }

    let pool = Arc::new(ParallelPool::new(
        PoolConfig::new().threads(4).tier1_min_bytes(32),
    ));
    let docs: Vec<StatefulReentrantDoc> = (0..6)
        .map(|i| StatefulReentrantDoc {
            pool: Arc::clone(&pool),
            calls: AtomicUsize::new(0),
            first: format!("# Doc {i}\n\nHello *world* {i}.\n"),
            second_oversized: "x".repeat(4096),
        })
        .collect();

    let mut opts = Options::new();
    opts.max_input_bytes(256);

    let out = pool.render_batch(&docs, &opts).expect("batch render");
    assert_eq!(out.len(), docs.len());
    for (i, (doc, got)) in docs.iter().zip(&out).enumerate() {
        assert_eq!(
            doc.calls.load(Ordering::SeqCst),
            1,
            "AsRef::as_ref must be called exactly once for doc {i}"
        );
        assert_eq!(
            got,
            &zmark_core::to_html(&doc.first, &opts).expect("serial")
        );
    }

    // Also verify `try_render_batch` resolves each `AsRef<str>` exactly once.
    let docs2: Vec<StatefulReentrantDoc> = (0..4)
        .map(|i| StatefulReentrantDoc {
            pool: Arc::clone(&pool),
            calls: AtomicUsize::new(0),
            first: format!("Item {i}\n"),
            second_oversized: "y".repeat(4096),
        })
        .collect();
    let res2 = pool.try_render_batch(&docs2, &opts);
    assert_eq!(res2.len(), docs2.len());
    for (i, (doc, got)) in docs2.iter().zip(&res2).enumerate() {
        assert_eq!(
            doc.calls.load(Ordering::SeqCst),
            1,
            "try_render_batch must call AsRef::as_ref exactly once for doc {i}"
        );
        assert_eq!(
            got.as_ref().expect("ok"),
            &zmark_core::to_html(&doc.first, &opts).expect("serial")
        );
    }
}
