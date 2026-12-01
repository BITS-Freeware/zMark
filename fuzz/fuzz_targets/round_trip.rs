//! Fuzz target: the CommonMark writer's round trip with extensions on.
//! The first byte picks the extension set (every built-in, the GFM set,
//! or none); the rest is the document. Writing the parsed document back
//! must give text that parses to the same HTML, and writing that text
//! again must give the same text.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_writer::to_common_mark_with;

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
    let first = parse_with(&source, &options);
    let html = render_with(&first, &options);
    let written = to_common_mark_with(&first, &source, &options);
    let second = parse_with(&written, &options);
    assert_eq!(
        render_with(&second, &options),
        html,
        "the written document renders differently\nsource: {source:?}\nwritten: {written:?}"
    );
    let again = to_common_mark_with(&second, &written, &options);
    assert_eq!(again, written, "writing is not idempotent\nsource: {source:?}");
});
