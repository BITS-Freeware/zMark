//! The cmark-gfm differential (M20): every case in the repository's
//! `tests/cmark-gfm/cases.jsonl` rendered by zMark and compared byte for
//! byte against the HTML of the pinned cmark-gfm (see
//! `tools/cmark-gfm/`), with the GFM extensions on. The cases are
//! generated documents and the fuzz seed corpora.
//!
//! cmark-gfm is the reference of the GFM extensions, but it implements
//! CommonMark 0.29 where zMark implements 0.31.2, so they differ in
//! places. Every difference is recorded in
//! `tests/cmark-gfm/differences.json` (decision 0064): each case names
//! its group (or groups, when it differs for several reasons), and each
//! group carries a label and the reason, as decision 0052 records the
//! micromark differences. Each case was reduced to its causes one at a
//! time (`tools/cmark-gfm/triage.py`), and each cause checked against
//! the specifications, cmark 0.31.2 and commonmark.js 0.31.2. The test
//! holds both directions: a differing
//! case must be listed, and a listed case must still differ, so the list
//! stays exactly the set of differences.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{Extension, Options};
use zmark_core::parser::parse_with;

/// A file of the corpus, which lives outside the crate so the published
/// crate does not carry it.
fn corpus(name: &str) -> String {
    let path = format!(
        "{}/../../tests/cmark-gfm/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// The labels a difference may carry.
const LABELS: [&str; 7] = [
    // Both outputs are valid readings of the specification.
    "interpretation",
    // cmark-gfm follows CommonMark 0.29 where a later version of the
    // specification changed the rule; zMark follows 0.31.2.
    "spec-version",
    // zMark follows cmark 0.31.2, the CommonMark reference
    // implementation, where it departs from the specification's text
    // (decision 0016); cmark-gfm's older base does not.
    "reference-quirk",
    // The extension's semantics differ; zMark follows another reference
    // on purpose (comrak, GitHub), as its decision records say.
    "extension",
    // cmark-gfm differs from the specification it implements (CommonMark
    // 0.29 and the GFM specification) and from cmark 0.31.2.
    "cmark-gfm-bug",
    // cmark-gfm and cmark 0.31.2 both break the specification's text
    // where commonmark.js follows it; zMark follows the specification
    // (decision 0066).
    "reference-bug",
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
fn every_difference_from_cmark_gfm_is_listed_with_its_reason() {
    let differences: Value =
        serde_json::from_str(&corpus("differences.json")).expect("differences.json is JSON");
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
    // A case names its group, or every group when it differs for more
    // than one reason.
    let listed: BTreeMap<String, Vec<String>> = differences["cases"]
        .as_object()
        .expect("differences.json has cases")
        .iter()
        .map(|(name, entry)| {
            let named: Vec<String> = match entry {
                Value::String(group) => vec![group.clone()],
                Value::Array(list) => list
                    .iter()
                    .map(|group| group.as_str().expect("a group is a name").to_owned())
                    .collect(),
                _ => panic!("case {name} names its group or groups"),
            };
            assert!(!named.is_empty(), "case {name} names a group");
            for group in &named {
                assert!(
                    groups.contains_key(group),
                    "case {name} names an unknown group {group}"
                );
            }
            (name.clone(), named)
        })
        .collect();

    let mut unlisted = Vec::new();
    let mut agreeing = Vec::new();
    let mut seen = 0usize;
    for line in corpus("cases.jsonl").lines() {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        let name = case["name"].as_str().expect("a case has a name");
        let input = case["input"].as_str().expect("a case has input");
        let expected = case["html"].as_str().expect("a case has cmark-gfm's HTML");
        let options = options_for(case["options"].as_array().expect("a case has options"));
        let actual = render_with(&parse_with(input, &options), &options);
        seen += 1;
        match (actual == expected, listed.contains_key(name)) {
            (false, false) => unlisted.push(format!(
                "{name}\n  input:     {input:?}\n  cmark-gfm: {expected:?}\n  zmark:     {actual:?}"
            )),
            (true, true) => agreeing.push(name.to_owned()),
            _ => {}
        }
    }
    assert!(seen > 3500, "the corpus is complete ({seen} cases)");
    assert!(
        unlisted.is_empty(),
        "differences from cmark-gfm missing from differences.json:\n{}",
        unlisted.join("\n")
    );
    assert!(
        agreeing.is_empty(),
        "listed in differences.json but now agreeing with cmark-gfm: {agreeing:?}"
    );
}

#[test]
fn one_call_gfm_matches_tree_across_entire_cmark_gfm_corpus() {
    let mut session = zmark_core::Session::new();
    let gfm_opts = options_for(&[Value::String("gfm".to_owned())]);
    let mut checked = 0usize;
    #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
    let before = session.native_gfm_call_count();
    for line in corpus("cases.jsonl").lines() {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        let name = case["name"].as_str().expect("a case has a name");
        let input = case["input"].as_str().expect("a case has input");
        let expected = render_with(&parse_with(input, &gfm_opts), &gfm_opts);
        let actual = session
            .to_html(input, &gfm_opts)
            .expect("no input limit set");
        assert_eq!(actual, expected, "cmark-gfm corpus case {name}: {input:?}");
        checked += 1;
    }
    assert!(checked > 3500, "expected full corpus ({checked})");
    #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
    assert!(
        session.native_gfm_call_count() - before >= checked,
        "every cmark-gfm corpus case must run on native GFM"
    );
}
