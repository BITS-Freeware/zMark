//! `to_json` writes its JSON from a work stack instead of through a
//! `serde_json::Value`. These tests hold it to the Value path byte for
//! byte on every cross-binding case, compact and pretty, and check that
//! nesting far deeper than any recursion could take serializes.

use serde_json::Value;
use zmark_core::extension::Options;
use zmark_core::parser::{parse_document, parse_with};
use zmark_json::{to_json, to_value};

#[test]
fn matches_the_value_path_on_every_cross_binding_case() {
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
        let document = parse_with(source, &options);
        let value = to_value(&document, source);
        assert_eq!(
            to_json(&document, source, false),
            serde_json::to_string(&value).unwrap(),
            "compact, case {}",
            case["name"]
        );
        assert_eq!(
            to_json(&document, source, true),
            serde_json::to_string_pretty(&value).unwrap(),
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
fn deep_nesting_serializes() {
    for source in [
        format!("{}a", "> ".repeat(50_000)),
        format!("{}x", "- ".repeat(50_000)),
        format!("{}b{}", "*a **a ".repeat(25_000), " a** a*".repeat(25_000)),
    ] {
        // Compact: pretty output indents every line by its depth, so
        // its size grows with the square of the nesting.
        let document = parse_document(&source);
        let json = to_json(&document, &source, false);
        assert!(json.starts_with('{') && json.ends_with('}'));
    }
    let source = format!("{}a", "> ".repeat(2_000));
    let json = to_json(&parse_document(&source), &source, true);
    assert_eq!(json.matches("\"block_quote\"").count(), 2_000);
}
