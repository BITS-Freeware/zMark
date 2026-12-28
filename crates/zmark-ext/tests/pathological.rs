//! Pathological inputs for the built-in extensions (M20), held to the
//! core's rule in `zmark-core/tests/pathological.rs`: each family must
//! render correctly and scale linearly, checked by comparing the time at
//! size n with the time at size 10n.
//!
//! Every family runs twice for scaling: with only its own built-in, and
//! with `all`, so an interaction between built-ins cannot hide a
//! quadratic path. The output count is checked with the family's own
//! built-in, where it is exact.

use std::time::{Duration, Instant};

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

fn options(name: &str) -> Options {
    let mut options = Options::new();
    for extension in zmark_ext::by_name(name).expect("a built-in name") {
        options.extension(extension);
    }
    options
}

fn html(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

/// Asserts rendering scales linearly from `small` to `big`, ten times its
/// size.
fn assert_linear(name: &str, small: &str, big: &str, options: &Options) {
    let work = |source: &str| drop(html(source, options));
    zmark_testing::assert_linear(name, || work(small), || work(big));
}

/// One family: its built-in, how to build the input at a size, what to
/// count in the output at 10n, and the count expected there.
struct Family {
    name: &'static str,
    builtin: &'static str,
    build: fn(usize) -> String,
    needle: &'static str,
    expected: usize,
}

const N: usize = 1_000;

fn check(families: &[Family]) {
    let all = options("all");
    let miscounted: Vec<String> = families
        .iter()
        .filter_map(|family| {
            let big = (family.build)(10 * N);
            let count = html(&big, &options(family.builtin))
                .matches(family.needle)
                .count();
            (count != family.expected).then(|| {
                format!(
                    "{}: {count} of {:?}, expected {}",
                    family.name, family.needle, family.expected
                )
            })
        })
        .collect();
    assert_eq!(miscounted, Vec::<String>::new());
    for family in families {
        let own = options(family.builtin);
        let small = (family.build)(N);
        let big = (family.build)(10 * N);
        assert_linear(family.name, &small, &big, &own);
        assert_linear(&format!("{} (all)", family.name), &small, &big, &all);
    }
}

#[test]
fn tables_scale_linearly() {
    check(&[
        Family {
            name: "a wide table",
            builtin: "tables",
            build: |n| {
                format!(
                    "{}|\n{}|\n{}|\n",
                    "| a ".repeat(n),
                    "|---".repeat(n),
                    "| b ".repeat(n)
                )
            },
            needle: "<th>",
            expected: 10 * N,
        },
        Family {
            name: "a long table",
            builtin: "tables",
            build: |n| format!("| a | b |\n|---|---|\n{}", "| c | d |\n".repeat(n)),
            needle: "<tr>",
            expected: 10 * N + 1,
        },
        Family {
            // The first row is the header (its cells read `---`) and the
            // second its delimiter row, as in cmark-gfm; every later row
            // is a body row.
            name: "many delimiter-row lookalikes",
            builtin: "tables",
            build: |n| "|---|---|\n".repeat(n),
            needle: "<td>",
            expected: 2 * (10 * N - 2),
        },
        Family {
            // Mismatched-column delimiter lines decline and mark each
            // paragraph visited; visited state must stay O(1) per
            // paragraph rather than growing a document-wide list.
            name: "many mismatched table headers",
            builtin: "tables",
            build: |n| "a\n|-|-|\n\n".repeat(n),
            needle: "<p>",
            expected: 10 * N,
        },
    ]);
}

#[test]
fn strikethrough_and_highlight_scale_linearly() {
    check(&[
        Family {
            name: "many strikethrough openers with no closers",
            builtin: "strikethrough",
            build: |n| "~~a ".repeat(n),
            needle: "<del>",
            expected: 0,
        },
        Family {
            name: "many strikethrough spans",
            builtin: "strikethrough",
            build: |n| "~~a~~ ".repeat(n),
            needle: "<del>",
            expected: 10 * N,
        },
        Family {
            name: "many highlight openers with no closers",
            builtin: "highlight",
            build: |n| "==a ".repeat(n),
            needle: "<mark>",
            expected: 0,
        },
        Family {
            name: "many highlight spans",
            builtin: "highlight",
            build: |n| "==a== ".repeat(n),
            needle: "<mark>",
            expected: 10 * N,
        },
        // With every built-in on, both bytes are transparent to the
        // flanking walk, so each run once walked over all the others.
        Family {
            name: "highlight and strikethrough runs side by side",
            builtin: "highlight",
            build: |n| "=~".repeat(2 * n),
            needle: "<mark>",
            expected: 0,
        },
        Family {
            name: "highlight and strikethrough runs in one long word",
            builtin: "strikethrough",
            build: |n| format!("a{}b", "==~~".repeat(n)),
            needle: "<del>",
            expected: 5 * N - 1,
        },
    ]);
}

#[test]
fn autolinks_scale_linearly() {
    check(&[
        Family {
            name: "many www candidates",
            builtin: "autolink",
            build: |n| "www.a.b ".repeat(n),
            needle: "<a ",
            expected: 10 * N,
        },
        Family {
            // cmark-gfm's domain check links each `www.` that has text
            // after it, as `www` with the period trimmed, and not the
            // last, which ends the paragraph.
            name: "many bare www prefixes",
            builtin: "autolink",
            build: |n| "www. ".repeat(n),
            needle: "<a ",
            expected: 10 * N - 1,
        },
        Family {
            name: "many email candidates",
            builtin: "autolink",
            build: |n| "a@b.c ".repeat(n),
            needle: "<a ",
            expected: 10 * N,
        },
        Family {
            name: "many at signs with no domain",
            builtin: "autolink",
            build: |n| "a@ ".repeat(n),
            needle: "<a ",
            expected: 0,
        },
        Family {
            // Each `w` after a space fires the trigger, which reads the
            // rest of its line; that read must not scan the line.
            name: "many www triggers on one line",
            builtin: "autolink",
            build: |n| "w ".repeat(n),
            needle: "<a ",
            expected: 0,
        },
        Family {
            name: "many scheme candidates on one line",
            builtin: "autolink",
            build: |n| "x:// ".repeat(n),
            needle: "<a ",
            expected: 0,
        },
        Family {
            name: "many scheme links on one line",
            builtin: "autolink",
            build: |n| "http://a.b ".repeat(n),
            needle: "<a ",
            expected: 10 * N,
        },
        Family {
            // Strikethrough splits the text into many nodes, which the
            // email pass first merges back into one run.
            name: "many text nodes between email addresses",
            builtin: "gfm",
            build: |n| "~~a a@b.c ".repeat(n),
            needle: "mailto:",
            expected: 10 * N,
        },
        Family {
            name: "one link with a long run of open parentheses",
            builtin: "autolink",
            build: |n| format!("www.a.b/{}", "(".repeat(n)),
            needle: "<a ",
            expected: 1,
        },
        Family {
            name: "one link with a long run of close parentheses",
            builtin: "autolink",
            build: |n| format!("www.a.b/{}", ")".repeat(n)),
            needle: "<a ",
            expected: 1,
        },
    ]);
}

#[test]
fn smart_typography_scales_linearly() {
    check(&[
        Family {
            name: "many unmatched double quotes",
            builtin: "smart_typography",
            build: |n| "\"a ".repeat(n),
            needle: "\u{201c}",
            expected: 10 * N,
        },
        Family {
            // An unmatched single quote is an apostrophe.
            name: "many unmatched single quotes",
            builtin: "smart_typography",
            build: |n| "'a ".repeat(n),
            needle: "\u{2019}",
            expected: 10 * N,
        },
        Family {
            name: "many dash runs",
            builtin: "smart_typography",
            build: |n| "a--b---c ".repeat(n),
            needle: "\u{2014}",
            expected: 10 * N,
        },
        Family {
            name: "one long run of hyphens",
            builtin: "smart_typography",
            build: |n| format!("a{}b", "-".repeat(3 * n)),
            needle: "\u{2014}",
            expected: 10 * N,
        },
        Family {
            name: "many ellipses",
            builtin: "smart_typography",
            build: |n| "a... ".repeat(n),
            needle: "\u{2026}",
            expected: 10 * N,
        },
    ]);
}

#[test]
fn math_and_wiki_links_scale_linearly() {
    check(&[
        Family {
            name: "many unclosed dollar signs",
            builtin: "math",
            build: |n| "$a ".repeat(n),
            needle: "data-math-style",
            expected: 0,
        },
        Family {
            name: "one long run of dollar signs",
            builtin: "math",
            build: |n| "$".repeat(n) + "a",
            needle: "data-math-style",
            expected: 0,
        },
        Family {
            name: "one long math block",
            builtin: "math",
            build: |n| format!("$$\n{}$$\n", "a \\$$\n".repeat(n)),
            needle: "data-math-style",
            expected: 1,
        },
        Family {
            name: "many math fences",
            builtin: "math",
            build: |n| "$$\n".repeat(n),
            needle: "data-math-style",
            expected: 5 * N,
        },
        Family {
            name: "many fences that close a paragraph's span",
            builtin: "math",
            build: |n| "a $$ b\n$$\n".repeat(n),
            needle: "data-math-style",
            expected: 10 * N,
        },
        Family {
            name: "many inline formulas",
            builtin: "math",
            build: |n| "$a$ ".repeat(n),
            needle: "data-math-style",
            expected: 10 * N,
        },
        Family {
            name: "many unclosed wiki-link openers",
            builtin: "wiki_links",
            build: |n| "[[a ".repeat(n),
            needle: "<a ",
            expected: 0,
        },
        Family {
            name: "many wiki links",
            builtin: "wiki_links",
            build: |n| "[[a]] ".repeat(n),
            needle: "<a ",
            expected: 10 * N,
        },
    ]);
}

#[test]
fn footnotes_scale_linearly() {
    check(&[
        Family {
            name: "many references to one definition",
            builtin: "footnotes",
            build: |n| format!("{}\n\n[^a]: note\n", "x[^a] ".repeat(n)),
            needle: "data-footnote-ref>",
            expected: 10 * N,
        },
        Family {
            name: "many definitions, each referenced",
            builtin: "footnotes",
            build: |n| {
                let mut text = String::new();
                for i in 0..n {
                    text.push_str(&format!("x[^{i}]\n"));
                }
                text.push('\n');
                for i in 0..n {
                    text.push_str(&format!("[^{i}]: note {i}\n"));
                }
                text
            },
            needle: "<li id=\"fn-",
            expected: 10 * N,
        },
        Family {
            name: "many references with no definition",
            builtin: "footnotes",
            build: |n| "x[^missing] ".repeat(n),
            needle: "data-footnote-ref>",
            expected: 0,
        },
    ]);
}

#[test]
fn block_built_ins_scale_linearly() {
    check(&[
        Family {
            name: "many headings with the same text",
            builtin: "heading_identifiers",
            build: |n| "# a\n".repeat(n),
            needle: " id=\"",
            expected: 10 * N,
        },
        Family {
            name: "headings whose text collides with earlier suffixes",
            builtin: "heading_identifiers",
            build: |n| {
                let mut text = String::new();
                for i in 0..n / 2 {
                    text.push_str(&format!("# a-{i}\n# a\n"));
                }
                text
            },
            needle: " id=\"",
            expected: 10 * N,
        },
        Family {
            name: "a long description list",
            builtin: "description_lists",
            build: |n| "term\n: definition\n\n".repeat(n),
            needle: "<dt>",
            expected: 10 * N,
        },
        Family {
            // The first marker line is a paragraph; the second steals it
            // as the one term, and every later one adds a definition.
            name: "many marker lines with no term",
            builtin: "description_lists",
            build: |n| ": a\n\n".repeat(n),
            needle: "<dd>",
            expected: 10 * N - 1,
        },
        Family {
            name: "a long task list",
            builtin: "tasklist",
            build: |n| "- [ ] a\n- [x] b\n".repeat(n / 2),
            needle: "type=\"checkbox\"",
            expected: 10 * N,
        },
        Family {
            name: "many filtered tags",
            builtin: "tagfilter",
            build: |n| "<script>".repeat(n),
            needle: "&lt;script>",
            expected: 10 * N,
        },
        Family {
            name: "front matter that never closes",
            builtin: "front_matter",
            build: |n| format!("---\n{}", "a: b\n".repeat(n)),
            needle: "<hr />",
            expected: 1,
        },
    ]);
}

/// Deeply nested description lists render without overflowing the
/// stack, in bounded time. Their input grows with the square of the
/// depth (each level indents further), so this is a completion check,
/// as the core's deep nesting is, not a scaling one.
#[test]
fn deep_description_lists_complete() {
    let start = Instant::now();
    let options = options("description_lists");
    let mut text = String::new();
    for depth in 0..1_000 {
        let indent = "  ".repeat(depth);
        text.push_str(&format!("{indent}term\n{indent}: definition\n\n"));
    }
    // Each level sits inside the previous definition: 1,000 nested lists.
    let out = html(&text, &options);
    assert_eq!(out.matches("<dl>").count(), 1_000);
    assert_eq!(out.matches("<dt>term</dt>").count(), 1_000);
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "deep description lists took too long"
    );
}

/// Deeply nested footnote definitions render without overflowing the
/// stack: each nested definition renders inside the one holding them,
/// and the rendering of one used to recurse into the next. The input
/// grows with the square of the depth, so this is a completion check.
#[test]
fn deep_footnote_definitions_complete() {
    let start = Instant::now();
    let options = options("footnotes");
    let mut text = String::from("x[^0]\n\n");
    for depth in 0..1_000 {
        let indent = "    ".repeat(depth);
        text.push_str(&format!("{indent}[^{depth}]: a\n\n"));
    }
    let out = html(&text, &options);
    assert_eq!(out.matches("<li id=\"fn-").count(), 1_000);
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "deep footnote definitions took too long"
    );
}

/// Deep nesting with every built-in registered: the core renders deep
/// trees iteratively, and so must every built-in's tree pass (the email
/// pass of the autolink extension recursed, and overflowed the stack).
#[test]
fn deep_nesting_with_every_built_in_completes() {
    let start = Instant::now();
    let all = options("all");
    let out = html(&format!("{}a@b.c", "> ".repeat(20_000)), &all);
    assert_eq!(out.matches("<blockquote>").count(), 20_000);
    assert_eq!(out.matches("mailto:").count(), 1);
    let out = html(&format!("{}x", "- ".repeat(20_000)), &all);
    assert_eq!(out.matches("<ul>").count(), 20_000);
    let out = html(
        &format!("{}b{}", "*a **a ".repeat(10_000), " a** a*".repeat(10_000)),
        &all,
    );
    assert_eq!(out.matches("<strong>").count(), 10_000);
    // A heading's identifier walks its inline text, as deep as the
    // emphasis nests.
    let out = html(
        &format!(
            "# {}b{}",
            "*a **a ".repeat(10_000),
            " a** a*".repeat(10_000)
        ),
        &all,
    );
    assert!(out.starts_with("<h1 id=\"a-a-a-a"), "{}", &out[..40]);
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "deep nesting took too long"
    );
}
