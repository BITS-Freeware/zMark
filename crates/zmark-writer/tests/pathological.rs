//! Pathological inputs for the CommonMark writer (M20): deep nesting
//! must be written without overflowing the stack, and every family must
//! write in time linear in its input, checked by comparing the time at
//! size n with the time at size 10n as the core's tests do.
//!
//! Each written result must read back as the same document: the HTML of
//! the written text equals the HTML of the source.

use std::time::{Duration, Instant};

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::{parse_document, parse_with};
use zmark_writer::{to_common_mark, to_common_mark_unverified, to_common_mark_with};

fn options(name: &str) -> Options {
    let mut options = Options::new();
    for extension in zmark_ext::by_name(name).expect("a built-in name") {
        options.extension(extension);
    }
    options
}

/// Writes `source` every way the writer can, and checks that each
/// written text renders the same HTML as the source.
fn round_trips(name: &str, source: &str, options: &Options) {
    let document = parse_with(source, options);
    let html = render_with(&document, options);
    let unverified = to_common_mark_unverified(&document, source, options);
    assert_eq!(
        render_with(&parse_with(&unverified, options), options),
        html,
        "{name}: the unverified text reads back differently"
    );
    // Verification compares trees, not HTML, so it may still copy a
    // block from the source (an unresolved footnote reference written
    // as text renders the same but parses to a different tree).
    let verified = to_common_mark_with(&document, source, options);
    assert_eq!(
        render_with(&parse_with(&verified, options), options),
        html,
        "{name}: the verified text reads back differently"
    );
    let plain = parse_document(source);
    let core = to_common_mark(&plain);
    assert_eq!(
        render_with(&parse_document(&core), &Options::new()),
        render_with(&plain, &Options::new()),
        "{name}: the core-only text reads back differently"
    );
}

/// The deep inputs, at a depth of 20,000 unless the family says less.
fn deep_inputs(depth: usize) -> Vec<(&'static str, String)> {
    let half = depth / 2;
    vec![
        ("block quotes", format!("{}a", "> ".repeat(depth))),
        ("bullet lists", format!("{}x", "- ".repeat(depth))),
        ("ordered lists", format!("{}x", "1. ".repeat(depth))),
        ("quotes in lists", format!("{}x", "- > ".repeat(half))),
        (
            "emphasis and strong",
            format!("{}b{}", "*a **a ".repeat(half), " a** a*".repeat(half)),
        ),
        (
            "strong touching strong",
            format!("{}a{}", "*".repeat(depth), "*".repeat(depth)),
        ),
        (
            "images in images",
            format!("{}x{}", "![a ".repeat(depth), "](u)".repeat(depth)),
        ),
        (
            "strikethrough and highlight",
            format!("{}b{}", "~~a ==a ".repeat(half), " a== a~~".repeat(half)),
        ),
        (
            "footnote definitions on one line",
            format!(
                "x[^0]\n\n{}y\n",
                (0..depth)
                    .map(|at| format!("[^{at}]: "))
                    .collect::<String>()
            ),
        ),
    ]
}

/// Deep trees are written without recursion: every family completes,
/// reads back the same, and stays within a bounded time.
#[test]
fn deep_nesting_is_written_without_overflow() {
    let start = Instant::now();
    let all = options("all");
    for (name, source) in deep_inputs(20_000) {
        round_trips(name, &source, &all);
    }
    assert!(
        start.elapsed() < Duration::from_secs(120),
        "deep nesting took too long"
    );
}

/// Deep footnote definitions and description lists, whose inputs grow
/// with the square of the depth (each level indents further).
#[test]
fn deep_extension_blocks_are_written_without_overflow() {
    let all = options("all");
    let mut lists = String::new();
    for depth in 0..1_000 {
        let indent = "  ".repeat(depth);
        lists.push_str(&format!("{indent}term\n{indent}: definition\n\n"));
    }
    round_trips("description lists", &lists, &all);
    let mut notes = String::from("x[^0]\n\n");
    for depth in 0..1_000 {
        let indent = "    ".repeat(depth);
        notes.push_str(&format!("{indent}[^{depth}]: a[^{}]\n\n", depth + 1));
    }
    round_trips("footnote definitions", &notes, &all);
}

fn timed(source: &str, options: &Options) -> Duration {
    let document = parse_with(source, options);
    let start = Instant::now();
    let _ = to_common_mark_with(&document, source, options);
    start.elapsed()
}

/// The core's linearity check: the best of five at n and at 10n, with
/// the same threshold of 25.
fn assert_linear(name: &str, small: &str, big: &str, options: &Options) {
    let mut best_small = Duration::MAX;
    let mut best_big = Duration::MAX;
    for _ in 0..5 {
        best_small = best_small.min(timed(small, options));
        best_big = best_big.min(timed(big, options));
    }
    let ratio = best_big.as_secs_f64() / best_small.as_secs_f64().max(1e-6);
    assert!(
        ratio < 25.0,
        "{name} looks superlinear: {best_small:?} at n vs {best_big:?} at 10n (ratio {ratio:.1})"
    );
}

const N: usize = 1_000;

/// Builds a family's input at a size.
type Build = fn(usize) -> String;

/// Writing scales linearly with depth and with breadth.
#[test]
fn writing_scales_linearly() {
    let all = options("all");
    let small: Vec<(&str, String)> = deep_inputs(N);
    let big: Vec<(&str, String)> = deep_inputs(10 * N);
    for ((name, small), (_, big)) in small.iter().zip(&big) {
        assert_linear(name, small, big, &all);
    }
    let wide: [(&str, Build); 6] = [
        ("many paragraphs", |n| "a *b* [c](d)\n\n".repeat(n)),
        ("many list items", |n| "- a\n".repeat(n)),
        ("many sibling lists", |n| "- a\n\n* b\n\n".repeat(n / 2)),
        ("many emphasis spans", |n| "*a* **b** ".repeat(n)),
        ("many links in one paragraph", |n| "[a](b) ".repeat(n)),
        ("many table rows", |n| {
            format!("| a | b |\n| - | - |\n{}", "| c | d |\n".repeat(n))
        }),
    ];
    for (name, build) in wide {
        assert_linear(name, &build(N), &build(10 * N), &all);
    }
}
