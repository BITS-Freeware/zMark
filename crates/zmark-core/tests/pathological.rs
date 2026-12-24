//! Pathological inputs, ported from the reference implementation's
//! pathological test suite (`cmark/test/pathological_tests.py` at the
//! spec version). Each family must parse and render correctly, complete
//! within a bounded time, and — for the families where quadratic parsers
//! historically blew up — scale linearly, checked by comparing the time
//! at size n with the time at size 10n.

use std::time::{Duration, Instant};
use zmark_core::basic_html::render;
use zmark_core::parser::parse_document;

/// Asserts rendering scales linearly from the first input to the second,
/// ten times its size.
fn assert_linear(name: &str, input_at_n: &str, input_at_10n: &str) {
    let work = |input: &str| drop(render(&parse_document(input)));
    zmark_testing::assert_linear(name, || work(input_at_n), || work(input_at_10n));
}

/// Runs one family at n and 10n and asserts both its output counts and
/// its linear scaling.
fn check_family(
    name: &str,
    build: &dyn Fn(usize) -> String,
    count_of: &dyn Fn(&str) -> usize,
    expected: usize,
) {
    let small = build(1_000);
    let big = build(10_000);
    assert_eq!(
        count_of(&render(&parse_document(&big))),
        expected,
        "{name}: count"
    );
    assert_linear(name, &small, &big);
}

#[test]
fn emphasis_families_scale_linearly() {
    check_family(
        "nested strong emph",
        &|n| format!("{}b{}", "*a **a ".repeat(n), " a** a*".repeat(n)),
        &|out| out.matches("<strong>").count(),
        10_000,
    );
    check_family(
        "many emph closers with no openers",
        &|n| "a_ ".repeat(n),
        // The final run loses its trailing space to the subject rtrim.
        &|out| out.matches("a_").count(),
        10_000,
    );
    check_family(
        "many emph openers with no closers",
        &|n| "_a ".repeat(n),
        &|out| out.matches("_a").count(),
        10_000,
    );
    check_family(
        "many link closers with no openers",
        &|n| "a]".repeat(n),
        &|out| out.matches("a]").count(),
        10_000,
    );
    check_family(
        "many link openers with no closers",
        &|n| "[a".repeat(n),
        &|out| out.matches("[a").count(),
        10_000,
    );
    check_family(
        "mismatched openers and closers",
        &|n| "*a_ ".repeat(n),
        &|out| out.matches("*a_").count(),
        10_000,
    );
    check_family(
        "issue 389",
        &|n| format!("{}{}", "*a ".repeat(n), "_a*_ ".repeat(n)),
        &|out| out.matches("<em>a ").count(),
        10_000,
    );
    check_family(
        "openers and closers multiple of 3",
        &|n| format!("a**b{}", "c* ".repeat(n)),
        &|out| out.matches("c*").count(),
        10_000,
    );
    check_family(
        "link openers and emph closers",
        &|n| "[ a_".repeat(n),
        &|out| out.matches("[ a_").count(),
        10_000,
    );
    check_family(
        "pattern [ (]( repeated",
        &|n| "[ (](".repeat(n),
        &|out| out.matches("[ (](").count(),
        10_000,
    );
    check_family(
        "pattern ![[]() repeated",
        &|n| "![[]()".repeat(n),
        &|out| out.matches("<a href=\"\"></a>").count(),
        10_000,
    );
    check_family(
        "unclosed links A",
        &|n| "[a](<b".repeat(n),
        &|out| out.matches("[a](&lt;b").count(),
        10_000,
    );
    check_family(
        "unclosed links B",
        &|n| "[a](b".repeat(n),
        &|out| out.matches("[a](b").count(),
        10_000,
    );
    check_family(
        "nested brackets",
        &|n| format!("{}a{}", "[".repeat(n), "]".repeat(n)),
        &|out| out.matches("[").count(),
        10_000,
    );
}

/// One paragraph of many lines, each with its own inline node, maps
/// every node's span through the paragraph's per-line anchors. A
/// line-length lookup that scanned the anchor list per call showed as
/// quadratic here (the regression behind the corpus instruction-count
/// jump); the anchor lookup is binary now, so this scales linearly.
#[test]
fn unclosed_inline_html_openers_scale_linearly() {
    // An opener whose closer never comes is scanned to the end of the
    // text once; the openers after it must not each scan there again.
    // The CDATA family is the reference suite's "CDATA openers" case,
    // which took time quadratic in the count before the failed scan was
    // remembered.
    for (name, opener) in [
        ("CDATA openers", "<![CDATA["),
        ("comment openers", "<!-- "),
        ("declaration openers", "<!A "),
        ("processing instruction openers", "<? "),
    ] {
        check_family(
            name,
            &|n| format!("x{}", opener.repeat(n)),
            &|out| out.matches("&lt;").count(),
            10_000,
        );
    }
}

/// One long definition and many short references to it would write the
/// destination out once per reference, an output quadratic in the
/// input. The reference implementation gives the references of a
/// document a budget of expanded bytes, its own size or 100,000 when it
/// is smaller, and leaves a reference that would pass it as text.
#[test]
fn a_parse_reports_what_its_references_took() {
    for (source, taken) in [
        ("a\n", 0),
        ("[a]: /u\n\nb\n", 0),
        ("[a]: /u\n\n[a] [a][] [b][a]\n", 6),
        ("[a]: /u 'tt'\n\n> [a]\n", 4),
    ] {
        let doc = parse_document(source);
        assert_eq!(doc.reference_expansion, Some(taken), "{source:?}");
    }
}

#[test]
fn reference_expansion_is_bounded_by_the_document_size() {
    let destination = "u".repeat(1_024);
    let small = format!("[a]: /{destination}\n\n{}\n", "[a] ".repeat(16_000));
    assert!(small.len() < 100_000);
    let out = render(&parse_document(&small));
    // Each reference spends the destination's 1,025 bytes; 97 fit.
    assert_eq!(out.matches("<a href=").count(), 97);
    assert_eq!(out.matches("[a]").count(), 16_000 - 97);

    // A larger document's budget is its size.
    let big = format!("[a]: /{destination}\n\n{}\n", "[a] ".repeat(64_000));
    let fit = big.len() / 1_025;
    let out = render(&parse_document(&big));
    assert_eq!(out.matches("<a href=").count(), fit);

    // The title counts with the destination, and the budget is the
    // document's, not the paragraph's.
    let titled = format!(
        "[a]: /{destination} \"{}\"\n\n{}",
        "t".repeat(975),
        "[a]\n\n".repeat(200)
    );
    let out = render(&parse_document(&titled));
    assert_eq!(out.matches("<a href=").count(), 50);

    // A reference passed over is reported, with the reason.
    let document = parse_document(&small);
    assert!(
        document
            .problems
            .iter()
            .any(|problem| problem.message.contains("expansion limit"))
    );
}

#[test]
fn multiline_paragraph_span_mapping_scales_linearly() {
    check_family(
        "multiline paragraph spans",
        &|n| {
            let mut text = String::with_capacity(n * 16);
            for i in 0..n {
                text.push_str(&format!("word *x{i}* tail\n"));
            }
            text
        },
        &|out| out.matches("<em>").count(),
        10_000,
    );
}

/// Nested emphasis spanning thousands of lines in a quoted or CRLF
/// paragraph exercises `TextMap::map_span` with spans that cross many
/// anchors (under `Options::safe()`, which caps block nesting, not
/// inline emphasis). Fast-checking the first two lines and binary
/// searching the rest keeps this linear.
#[test]
fn multiline_nested_emphasis_span_mapping_scales_linearly() {
    let safe = zmark_core::extension::Options::safe();
    for (name, build) in [
        (
            "quoted nested emphasis spans",
            (|n: usize| format!("{}{}", "> *a\n".repeat(n), "> a*\n".repeat(n)))
                as fn(usize) -> String,
        ),
        (
            "crlf nested emphasis spans",
            (|n: usize| format!("{}{}", "*a\r\n".repeat(n), "a*\r\n".repeat(n)))
                as fn(usize) -> String,
        ),
    ] {
        let small = build(500);
        let big = build(5_000);
        let out = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&big, &safe),
            &safe,
        );
        assert_eq!(out.matches("<em>").count(), 5_000, "{name}");
        zmark_testing::assert_linear(
            name,
            || {
                drop(zmark_core::basic_html::render_with(
                    &zmark_core::parser::parse_with(&small, &safe),
                    &safe,
                ))
            },
            || {
                drop(zmark_core::basic_html::render_with(
                    &zmark_core::parser::parse_with(&big, &safe),
                    &safe,
                ))
            },
        );
    }
}

/// Checking `max_nesting` on every container open must not walk the
/// open stack each time: deep container stacks with a nesting limit set
/// scale linearly, and enforce the exact limit on quotes, list items,
/// and lazy continuation checks.
#[test]
fn max_nesting_deep_containers_scale_linearly() {
    let mut exact = zmark_core::extension::Options::new();
    exact.max_nesting(4);
    let out = zmark_core::basic_html::render_with(
        &zmark_core::parser::parse_with("> > > > > > a\n", &exact),
        &exact,
    );
    assert_eq!(out.matches("<blockquote>").count(), 4);
    assert!(out.contains("&gt; &gt; a"));
    let list_out = zmark_core::basic_html::render_with(
        &zmark_core::parser::parse_with("- - - - - - a\n", &exact),
        &exact,
    );
    assert_eq!(list_out.matches("<li>").count(), 4);
    // Lazy continuation failing at shallow depth still honors the limit
    // at that depth: inside 2 quotes (below limit 4), a 3rd `>` breaks
    // the lazy continuation; inside 4 quotes (at limit 4), a 5th `>`
    // cannot open a container so it continues lazily.
    let lazy_under = zmark_core::basic_html::render_with(
        &zmark_core::parser::parse_with("> > a\n> > > b\n", &exact),
        &exact,
    );
    assert_eq!(lazy_under.matches("<blockquote>").count(), 3);
    let lazy_at = zmark_core::basic_html::render_with(
        &zmark_core::parser::parse_with("> > > > a\n> > > > > b\n", &exact),
        &exact,
    );
    assert_eq!(lazy_at.matches("<blockquote>").count(), 4);
    assert!(lazy_at.contains("&gt; b"));

    let mut limited = zmark_core::extension::Options::new();
    limited.max_nesting(4_000);
    let small = format!("{}a\n", "> ".repeat(200));
    let big = format!("{}a\n", "> ".repeat(2_000));
    let out = zmark_core::basic_html::render_with(
        &zmark_core::parser::parse_with(&big, &limited),
        &limited,
    );
    assert_eq!(out.matches("<blockquote>").count(), 2_000);
    zmark_testing::assert_linear(
        "max_nesting deep containers",
        || {
            drop(zmark_core::basic_html::render_with(
                &zmark_core::parser::parse_with(&small, &limited),
                &limited,
            ))
        },
        || {
            drop(zmark_core::basic_html::render_with(
                &zmark_core::parser::parse_with(&big, &limited),
                &limited,
            ))
        },
    );
}

/// A line of nested list markers: each marker could also start a
/// thematic break, and scanning the rest of the line for one at every
/// marker was quadratic. The scanner now remembers the stretch of the
/// line a failed scan proved break-free, as the reference does.
#[test]
fn nested_list_markers_on_one_line_scale_linearly() {
    check_family(
        "nested list markers on one line",
        &|n| format!("{}x", "- ".repeat(n)),
        &|out| out.matches("<ul>").count(),
        10_000,
    );
    check_family(
        "nested list markers of alternating kinds",
        &|n| format!("{}x", "- * ".repeat(n / 2)),
        &|out| out.matches("<ul>").count(),
        10_000,
    );
}

/// Blank lines after a deeply nested list: every blank line walked every
/// open container, so n levels and n blank lines cost n² (48 KiB took
/// 4.75 seconds). A blank line after a blank line now stops at the list,
/// as the reference's guard does, at every list on the stack (decision
/// 0071). Each variant reaches the lists a different way.
#[test]
fn blank_lines_in_deep_lists_scale_linearly() {
    check_family(
        "empty lines after nested lists",
        &|n| format!("{}x\n{}", "- ".repeat(n), "\n".repeat(n)),
        &|out| out.matches("<ul>").count(),
        10_000,
    );
    check_family(
        "whitespace-only lines after nested lists",
        &|n| format!("{}x\n{}", "- ".repeat(n), " \n".repeat(n)),
        &|out| out.matches("<ul>").count(),
        10_000,
    );
    check_family(
        "empty quote lines after nested lists in a quote",
        &|n| format!("> {}x\n{}", "- ".repeat(n), ">\n".repeat(n)),
        &|out| out.matches("<ul>").count(),
        10_000,
    );
    check_family(
        "empty lines after nested ordered lists",
        &|n| format!("{}x\n{}", "1. ".repeat(n), "\n".repeat(n)),
        &|out| out.matches("<ol>").count(),
        10_000,
    );
    check_family(
        "empty lines in a fence in nested lists",
        &|n| format!("{}```\n{}", "- ".repeat(n), "\n".repeat(n)),
        &|out| out.matches("<ul>").count(),
        10_000,
    );
}

/// Deeply nested containers must render without overflowing the stack:
/// the parser's inline post-pass and the renderer are iterative.
/// Lines deep inside indented containers: every container on a line
/// looked for the line's next non-space byte, and each look scanned the
/// whole indentation again, so a line cost the square of its depth.
/// Input of the same size at thirty times the depth has fewer lines and
/// nodes, so it must not take longer: it measures below 1x, and the
/// quadratic scan measured 6.5x.
#[test]
fn deep_indentation_costs_the_same_at_any_depth() {
    fn input(depth: usize, size: usize) -> String {
        let mut text = String::new();
        for level in 0..depth {
            text.push_str(&"  ".repeat(level));
            text.push_str("- a\n");
        }
        let indent = "  ".repeat(depth);
        while text.len() < size {
            text.push_str(&indent);
            text.push_str("b\n");
        }
        text
    }
    let shallow = input(10, 1_000_000);
    let deep = input(300, 1_000_000);
    assert_eq!(render(&parse_document(&deep)).matches("<li>").count(), 300);
    let work = |input: &str| drop(render(&parse_document(input)));
    let (first, second) = (|| work(&shallow), || work(&deep));
    zmark_testing::assert_takes_at_most(3.0, "300 levels against 10", first, second);
}

#[test]
fn deep_nesting_completes() {
    let start = Instant::now();

    // Nested block quotes.
    let out = render(&parse_document(&format!("{}a", "> ".repeat(5_000))));
    assert_eq!(out.matches("<blockquote>").count(), 5_000);

    // The reference suite's deeply nested lists: 500 two-space levels.
    let list_input: String = (0..500)
        .map(|i| format!("{}* a\n", "  ".repeat(i)))
        .collect();
    let out = render(&parse_document(&list_input));
    assert_eq!(out.matches("<ul>").count(), 500);

    // Empty lines in deeply nested lists, at the reference suite's
    // depth; `blank_lines_in_deep_lists_scale_linearly` checks the cost.
    let out = render(&parse_document(&format!(
        "{}x\n{}",
        "- ".repeat(30_000),
        "\n".repeat(30_000)
    )));
    assert_eq!(out.matches("<ul>").count(), 30_000);

    // Emphasis in a deep blockquote; the asterisks pair off the way the
    // reference implementation's does (every second one closes an `<em>`).
    let out = render(&parse_document(&format!(
        "{}a*{}",
        ">".repeat(10_000),
        "a*".repeat(10_000)
    )));
    assert!(out.contains("<p>"));
    assert_eq!(out.matches("<em>").count(), 5_000);

    assert!(
        start.elapsed() < Duration::from_secs(60),
        "deep nesting took too long"
    );
}

/// Assorted fixed pathological inputs from the reference suite.
#[test]
fn fixed_pathological_cases() {
    // The hard link/emph case from the reference suite.
    assert_eq!(
        render(&parse_document("**x [a*b**c*](d)")),
        "<p>**x <a href=\"d\">a<em>b**c</em></a></p>\n"
    );

    // NUL bytes become replacement characters in the output, as the
    // reference implementation's does.
    let out = render(&parse_document("abc\u{0}de\u{0}"));
    assert_eq!(out, "<p>abc\u{FFFD}de\u{FFFD}</p>\n");

    // Increasing backtick runs: code span scanning must not rescan.
    // The deadline only catches gross superlinearity or a hang: the
    // suite's tests run in parallel threads on shared runners, so an
    // absolute wall-clock bound has to tolerate minutes of scheduler
    // starvation. Quadratic rescanning is caught by the scaling suite.
    let input: String = (1..2_000).map(|k| format!("e{}`", "`".repeat(k))).collect();
    let start = Instant::now();
    let out = render(&parse_document(&input));
    assert!(out.starts_with("<p>"), "{out}");
    assert!(start.elapsed() < Duration::from_secs(120));

    // An unclosed comment run stays literal.
    let out = render(&parse_document(&format!("</{}", "<!--".repeat(10_000))));
    assert!(out.contains("&lt;/"));
    assert_eq!(out.matches("&lt;!--").count(), 10_000);

    // Reference definitions are stored in a keyed map, so hash-collision
    // label sets cannot degrade lookup.
    let mut defs = String::new();
    for i in 0..2_000 {
        defs.push_str(&format!("[x{i}]: /u{i}\n\n[x{i}]\n\n"));
    }
    let start = Instant::now();
    let out = render(&parse_document(&defs));
    assert_eq!(out.matches("<a href=").count(), 2_000);
    // Hang detector only; see the note above about shared runners.
    assert!(start.elapsed() < Duration::from_secs(120));
}
