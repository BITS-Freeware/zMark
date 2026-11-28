//! The micromark differential: every case in `tests/micromark/cases.jsonl`
//! rendered by zMark and compared byte for byte against the HTML that the
//! pinned micromark (see `tools/micromark/package.json`) compiles from
//! its parse events.
//!
//! zMark is pinned to cmark, cmark-gfm and comrak, so it is expected to
//! differ from micromark in places. Every difference is recorded in
//! `tests/micromark/differences.json`: each case names a group, and each
//! group carries a label and the reason (decision 0052). The test holds
//! both directions: a differing case must be listed, and a listed case
//! must still differ, so the list stays exactly the set of differences.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{Extension, Options};
use zmark_core::parser::parse_with;

const CASES: &str = include_str!("micromark/cases.jsonl");
const DIFFERENCES: &str = include_str!("micromark/differences.json");

/// The labels a difference may carry.
const LABELS: [&str; 5] = [
    // Both outputs are valid readings of the specification.
    "interpretation",
    // The extension's semantics differ between implementations; zMark
    // follows its reference (cmark-gfm or comrak).
    "extension",
    // zMark reproduces a quirk of its reference implementation on
    // purpose; micromark does not have it.
    "reference-quirk",
    // micromark differs from the specification or the reference.
    "micromark-bug",
    // zMark is wrong. A difference with this label is a bug to fix, so
    // the test fails while one is listed.
    "zmark-bug",
];

fn options_for(names: &[Value]) -> Options {
    let mut options = Options::new();
    let mut seen: Vec<String> = Vec::new();
    for name in names {
        let name = name.as_str().expect("an option is a built-in name");
        let extensions: Vec<Arc<dyn Extension>> =
            zmark_ext::by_name(name).unwrap_or_else(|| panic!("{name} is a built-in"));
        for extension in extensions {
            if !seen.iter().any(|known| known == extension.name()) {
                seen.push(extension.name().to_owned());
                options.extension(extension);
            }
        }
    }
    options
}

#[test]
fn every_difference_from_micromark_is_listed_with_its_reason() {
    let differences: Value = serde_json::from_str(DIFFERENCES).expect("differences.json is JSON");
    let groups = differences["groups"]
        .as_object()
        .expect("differences.json has groups");
    for (group, entry) in groups {
        let label = entry["label"].as_str().unwrap_or_default();
        assert!(
            LABELS.contains(&label),
            "group {group} has an unknown label {label:?}"
        );
        assert_ne!(label, "zmark-bug", "group {group} is a zMark bug to fix");
        assert!(
            entry["reason"]
                .as_str()
                .is_some_and(|reason| !reason.is_empty()),
            "group {group} gives a reason"
        );
    }
    let listed: BTreeMap<String, String> = differences["cases"]
        .as_object()
        .expect("differences.json has cases")
        .iter()
        .map(|(name, group)| {
            let group = group.as_str().expect("a case names its group").to_owned();
            assert!(
                groups.contains_key(&group),
                "case {name} names an unknown group {group}"
            );
            (name.clone(), group)
        })
        .collect();

    let mut unlisted = Vec::new();
    let mut agreeing = Vec::new();
    let mut seen = 0usize;
    for line in CASES.lines() {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        let name = case["name"].as_str().expect("a case has a name");
        let input = case["input"].as_str().expect("a case has input");
        let expected = case["html"].as_str().expect("a case has micromark's HTML");
        let options = options_for(case["options"].as_array().expect("a case has options"));
        let actual = render_with(&parse_with(input, &options), &options);
        seen += 1;
        match (actual == expected, listed.contains_key(name)) {
            (false, false) => unlisted.push(format!(
                "{name}\n  input:     {input:?}\n  micromark: {expected:?}\n  zmark:     {actual:?}"
            )),
            (true, true) => agreeing.push(name.to_owned()),
            _ => {}
        }
    }
    assert!(seen > 1700, "the corpus is complete ({seen} cases)");
    assert!(
        unlisted.is_empty(),
        "differences from micromark missing from differences.json:\n{}",
        unlisted.join("\n")
    );
    assert!(
        agreeing.is_empty(),
        "listed in differences.json but now agreeing with micromark: {agreeing:?}"
    );
}
