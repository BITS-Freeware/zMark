//! Fuzz target: the JSON tree and mdast exports. The first byte picks
//! the extension set (every built-in, the GFM set, or none); the rest
//! is the document. Both exports write their JSON from work stacks; the
//! text must be valid JSON, equal byte for byte to what `serde_json`
//! writes from the same tree, compact and pretty, and must read back
//! to the same value at any depth.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    let mut options = Options::new();
    let set = match pick % 3 {
        0 => Some("all"),
        1 => Some("gfm"),
        _ => None,
    };
    if let Some(set) = set {
        for extension in zmark_ext::by_name(set).expect("the bundle exists") {
            options.extension(extension);
        }
    }
    let source = String::from_utf8_lossy(rest);
    let document = parse_with(&source, &options);

    let value = zmark_json::to_value(&document, &source);
    let compact = zmark_json::to_json(&document, &source, false);
    assert_eq!(
        compact,
        serde_json::to_string(&value).expect("a value serializes")
    );
    let pretty = zmark_json::to_json(&document, &source, true);
    assert_eq!(
        pretty,
        serde_json::to_string_pretty(&value).expect("a value serializes")
    );
    let parsed = read_back(&compact).expect("the tree is JSON");
    assert_eq!(parsed, value, "the tree reads back as a different value");

    let mdast = zmark_mdast::to_mdast(&source, &document);
    let compact = zmark_mdast::to_json(&mdast, false);
    assert_eq!(
        compact,
        serde_json::to_string(&mdast).expect("mdast serializes")
    );
    let pretty = zmark_mdast::to_json(&mdast, true);
    assert_eq!(
        pretty,
        serde_json::to_string_pretty(&mdast).expect("mdast serializes")
    );
    read_back(&compact).expect("the mdast is JSON");
});

/// Parses `json` however deep it nests, as the exports write it:
/// `serde_json`'s reader stops at 128 levels by default, and an input
/// of a few kilobytes nests deeper, so the limit is off and the stack
/// grows on the heap as the reader goes down.
fn read_back(json: &str) -> serde_json::Result<serde_json::Value> {
    let mut reader = serde_json::Deserializer::from_str(json);
    reader.disable_recursion_limit();
    let reader = serde_stacker::Deserializer::new(&mut reader);
    serde::Deserialize::deserialize(reader)
}
