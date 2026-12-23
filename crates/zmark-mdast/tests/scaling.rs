//! The export of a small document cannot take long: its time grows with
//! the document. Each shape here once cost the square or the cube of its
//! length, or is a neighbor of one that did.

use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_testing::assert_linear;

fn assert_exports_linearly(name: &str, make: impl Fn(usize) -> String) {
    let options = Options::new();
    let (small, big) = (make(300), make(3000));
    let documents = (parse_with(&small, &options), parse_with(&big, &options));
    assert_linear(
        name,
        || drop(zmark_mdast::to_mdast(&small, &documents.0)),
        || drop(zmark_mdast::to_mdast(&big, &documents.1)),
    );
}

#[test]
fn lists_before_bare_quote_marks_scale_linearly() {
    // Every list asks which of the lines after it are its own.
    assert_exports_linearly("nested lists, then quote marks", |n| {
        format!("> {}a\n{}", "- ".repeat(n), ">\n".repeat(n))
    });
    assert_exports_linearly("nested lists and quotes, then quote marks", |n| {
        format!(
            "{}a\n{}",
            "> - ".repeat(n),
            format!("{}\n", ">".repeat(n)).repeat(10)
        )
    });
}

#[test]
fn lists_on_one_long_line_scale_linearly() {
    assert_exports_linearly("nested lists on a long line", |n| {
        format!("{}{}", "- ".repeat(n), "a ".repeat(n))
    });
    assert_exports_linearly("nested lists on a long line in a quote", |n| {
        format!("> {}{}\n>\n\nb", "- ".repeat(n), "a ".repeat(n))
    });
}

#[test]
fn definitions_deep_inside_scale_linearly() {
    // Lazy lines keep the definitions in the deepest quote, and every
    // one of them has to find it.
    assert_exports_linearly("definitions in nested quotes", |n| {
        format!("{}[a]: /u\n{}", "> ".repeat(n), "[a]: /u\n".repeat(n))
    });
    assert_exports_linearly("definitions beside wide containers", |n| {
        "- a\n\n[a]: /u\n\n".repeat(n)
    });
}
