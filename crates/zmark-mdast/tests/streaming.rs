//! The export builds and serializes the tree without recursing. These
//! tests hold `to_json` to `serde_json` on the same tree, byte for byte,
//! on every cross-binding case, compact and pretty, and check that
//! nesting far deeper than any recursion could take exports.

use serde_json::Value;
use zmark_core::extension::Options;
use zmark_core::parser::{parse_document, parse_with};
use zmark_mdast::{to_json, to_mdast};

#[test]
fn matches_serde_json_on_every_cross_binding_case() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/bindings/cases.jsonl"
    );
    let cases = std::fs::read_to_string(path).expect("the cross-binding corpus must exist");
    let mut compared = 0;
    for line in cases.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        let source = case["source"].as_str().expect("a case has a source");
        let mut options = Options::new();
        for name in case["options"].as_array().into_iter().flatten() {
            let name = name.as_str().expect("an option is a name");
            for extension in zmark_ext::by_name(name).expect("a built-in name") {
                options.extension(extension);
            }
        }
        let mdast = to_mdast(source, &parse_with(source, &options));
        assert_eq!(
            to_json(&mdast, false),
            serde_json::to_string(&mdast).unwrap(),
            "compact, case {}",
            case["name"]
        );
        assert_eq!(
            to_json(&mdast, true),
            serde_json::to_string_pretty(&mdast).unwrap(),
            "pretty, case {}",
            case["name"]
        );
        compared += 1;
    }
    assert!(
        compared >= 1000,
        "the corpus must be intact, found {compared}"
    );
}

#[test]
fn deep_nesting_exports() {
    for (source, kind, at_least) in [
        (
            format!("{}a", "> ".repeat(50_000)),
            "\"blockquote\"",
            50_000,
        ),
        (format!("{}x", "- ".repeat(50_000)), "\"listItem\"", 50_000),
        (
            format!("{}b{}", "*a **a ".repeat(25_000), " a** a*".repeat(25_000)),
            "\"strong\"",
            25_000,
        ),
        // Links cannot nest: the innermost bracket pair links, and the
        // rest stays text. Images nest, and flatten into one `alt`.
        (
            format!("{}a{}", "[".repeat(50_000), "](b)".repeat(50_000)),
            "\"link\"",
            1,
        ),
        (
            format!("{}a{}", "![".repeat(50_000), "](b)".repeat(50_000)),
            "\"image\"",
            1,
        ),
    ] {
        let mdast = to_mdast(&source, &parse_document(&source));
        // Compact: pretty output indents every line by its depth, so
        // its size grows with the square of the nesting.
        let json = to_json(&mdast, false);
        assert!(json.matches(kind).count() >= at_least, "{kind}");
    }
}
