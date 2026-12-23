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

/// The conformance kit's block containers, whose blocks the writer copies.
fn options_of_containers() -> Options {
    let manifest = include_str!("../../../conformance/behavior/block-containers/extension.toml");
    let manifest = zmark_ext_loader::manifest::parse(manifest).expect("the manifest parses");
    let mut options = Options::new();
    options.extension(zmark_ext_loader::compile::compile(manifest));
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

/// Asserts writing scales linearly from `small` to `big`, ten times its
/// size.
fn assert_linear(name: &str, small: &str, big: &str, options: &Options) {
    let (small_doc, big_doc) = (parse_with(small, options), parse_with(big, options));
    let write = |document, source| drop(to_common_mark_with(document, source, options));
    zmark_testing::assert_linear(name, || write(&small_doc, small), || write(&big_doc, big));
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

/// Lines the source leaves bare under many containers: as many of the
/// one as of the other. Written with every container's prefix, each
/// text would be as long as the product of the two.
fn bare_lines(n: usize) -> Vec<(&'static str, String)> {
    let quotes = "> ".repeat(n);
    let bullets = "- ".repeat(n);
    let notes: String = (0..n).map(|at| format!("[^{at}]: ")).collect();
    let definitions: String = (0..n).map(|at| format!("[l{at}]: u\n")).collect();
    vec![
        (
            "lazy lines in quotes",
            format!("{quotes}{}", "a\n".repeat(n)),
        ),
        (
            "lazy lines in lists",
            format!("{bullets}{}", "a\n".repeat(n)),
        ),
        (
            "lazy lines in both",
            format!("{}{}", "- > ".repeat(n / 2), "*a* b\\\n".repeat(n) + "c\n"),
        ),
        (
            "lazy lines of what opens a block elsewhere",
            format!(
                "{bullets}{}",
                "&#50;. a\n12&#41; b\n&#35; c\n&#45;\n<b\nc>\n<b> d\n".repeat(n / 8)
            ),
        ),
        (
            "lazy lines under a setext underline",
            format!("{quotes}{}{quotes}===\n", "a  \n".repeat(n)),
        ),
        (
            "blank lines of a code block in lists",
            format!("{bullets}```\n{}", "\n".repeat(n)),
        ),
        (
            "blank lines of raw HTML in lists",
            format!("{bullets}<pre>\n{}", "\n".repeat(n)),
        ),
        (
            "blank lines of code in quoted lists",
            format!("{}```\n{}", "> - ".repeat(n / 2), "> \n".repeat(n)),
        ),
        (
            "definitions in lists",
            format!("{bullets}{definitions}\n[l1]"),
        ),
        (
            "lazy lines in footnotes",
            format!("x[^0]\n\n{notes}{}", "a\n".repeat(n)),
        ),
        (
            "lazy lines of a described term",
            format!("{quotes}{}{quotes}: d\n", "a\n".repeat(n)),
        ),
    ]
}

/// Past an allowance, a line that can stand without its containers'
/// prefix does: the text stays in proportion to its source and still
/// reads back the same (decision 0094).
#[test]
fn lines_left_bare_do_not_multiply_the_prefixes() {
    let all = options("all");
    for (name, source) in bare_lines(4_000) {
        round_trips(name, &source, &all);
        let document = parse_with(&source, &all);
        for written in [
            to_common_mark(&parse_document(&source)),
            to_common_mark_unverified(&document, &source, &all),
            to_common_mark_with(&document, &source, &all),
        ] {
            assert!(
                written.len() < 10 * source.len() + 128 * 1024,
                "{name}: {} bytes written from {}",
                written.len(),
                source.len()
            );
        }
    }
}

/// The allowance is 64 KiB and eight bytes for each of the source's.
/// Within it every line has its containers' prefix; past it the lines
/// that can do without go bare.
#[test]
fn lines_go_bare_past_the_allowance_and_not_before() {
    let quotes = "> ".repeat(100);
    // The source has 200 + 2n bytes, and the prefixes 200n.
    let source = |lines: usize| format!("{quotes}{}", "a\n".repeat(lines));
    let write = |source: &str| to_common_mark(&parse_document(source));
    assert_eq!(write(&source(350)), format!("{quotes}a\n").repeat(350));
    let written = write(&source(400));
    let bare = written.lines().position(|line| line == "a");
    assert!(bare.is_some_and(|at| (350..400).contains(&at)), "{bare:?}");
}

/// Past the allowance the first of the definitions before a description
/// keeps its prefix, which puts it in its containers, and the ones after
/// it go bare.
#[test]
fn definitions_before_a_description_go_bare_after_the_first() {
    let all = options("all");
    let quotes = "> ".repeat(100);
    let source = format!(
        "{quotes}{}{quotes}***\n{quotes}[a]: /u\n{quotes}[b]: /v\n{quotes}: c\n",
        "a\n".repeat(400)
    );
    round_trips("definitions before a description", &source, &all);
    let written = to_common_mark_unverified(&parse_with(&source, &all), &source, &all);
    assert!(written.contains(&format!("\n{quotes}[a]: /u\n[b]: /v\n{quotes}: c\n")));
}

/// The same for a block copied from the source: past the allowance a line
/// the source leaves bare is written as it stands there, and the others
/// keep their containers' prefixes.
#[test]
fn copied_lines_go_bare_only_where_the_source_leaves_them_bare() {
    let options = options_of_containers();
    let quotes = "> ".repeat(100);
    // As many bytes and markers, spaced another way.
    let uneven = format!("{}>>  ", "> ".repeat(98));
    let copied = |lines: usize| {
        format!(
            "{quotes}::: frame\n{quotes}a\n{}{quotes}\n{uneven}b\n{quotes}:::\n",
            "c\n".repeat(lines)
        )
    };
    let write = |source: &str| {
        round_trips("copied lines", source, &options);
        to_common_mark_unverified(&parse_with(source, &options), source, &options)
    };
    let short = write(&copied(350));
    assert_eq!(short.matches(&format!("{quotes}c\n")).count(), 350);
    let long = write(&copied(500));
    let bare = long.lines().filter(|&line| line == "c").count();
    assert!((80..120).contains(&bare), "{bare} bare lines");
    let blank = quotes.trim_end();
    assert!(
        long.contains(&format!("\nc\n{blank}\n{quotes}b\n{quotes}:::\n"))
            || long.contains(&format!("\nc\n{quotes}\n{quotes}b\n{quotes}:::\n")),
        "{}",
        &long[long.len() - 1000..]
    );
}

/// And the time stays in proportion too.
#[test]
fn lines_left_bare_are_written_in_linear_time() {
    let all = options("all");
    for ((name, small), (_, big)) in bare_lines(N).iter().zip(&bare_lines(10 * N)) {
        assert_linear(name, small, big, &all);
    }
}

/// Definitions among the blocks of one item, and definitions under many
/// items, are each looked at a fixed number of times.
#[test]
fn definitions_in_items_scale_linearly() {
    let all = options("all");
    let families: [(&str, Build); 2] = [
        ("definitions between an item's blocks", |n| {
            let pairs: String = (0..n)
                .map(|at| format!("\n  [l{at}]: u\n\n  b\n"))
                .collect();
            format!("- a\n{pairs}")
        }),
        ("definitions under nested items", |n| {
            let definitions: String = (0..n).map(|at| format!("[l{at}]: u\n")).collect();
            format!("{}{definitions}", "- ".repeat(n))
        }),
    ];
    for (name, build) in families {
        round_trips(name, &build(300), &all);
        assert_linear(name, &build(N), &build(10 * N), &all);
    }
}
