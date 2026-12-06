//! Every HTML5 named character reference decodes to the code points the
//! WHATWG list gives it, read straight from the vendored list the packed
//! table is generated from (decision 0068), and names that are not on
//! the list stay literal text.

use zmark_core::node::Node;
use zmark_core::parse_document;

/// The vendored list's entries: each name without the `&` and `;`, and
/// its code points. The file has one entry per line.
fn entries() -> Vec<(String, Vec<u32>)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/data/entities.json"
    );
    let text = std::fs::read_to_string(path).expect("the vendored entity list");
    let mut out = Vec::new();
    for line in text
        .lines()
        .filter(|line| line.trim_start().starts_with("\"&"))
    {
        let name = line.trim_start()[2..].split('"').next().expect("a name");
        let points = line
            .split("[")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .expect("code points");
        let points = points
            .split(',')
            .map(|point| point.trim().parse().expect("a code point"))
            .collect();
        out.push((name.trim_end_matches(';').to_owned(), points));
    }
    out
}

/// The text a paragraph of `source` holds.
fn text_of(source: &str) -> String {
    let document = parse_document(source);
    let mut text = String::new();
    for id in document.arena.iter() {
        if let Node::Text(piece) = document.arena.kind(id) {
            text.push_str(piece.as_ref());
        }
    }
    text
}

#[test]
fn every_listed_name_decodes_to_its_code_points() {
    let entries = entries();
    assert!(entries.len() > 2000, "{} entries", entries.len());
    for (name, points) in entries {
        let expected: String = points
            .iter()
            .map(|&point| char::from_u32(point).unwrap())
            .collect();
        assert_eq!(text_of(&format!("&{name};")), expected, "&{name};");
    }
}

#[test]
fn unlisted_and_near_miss_names_stay_literal() {
    for source in [
        "&amp", "&Amp;", "&AEli;", "&AEligx;", "&zwnjx;", "&a;", "&Zz;", "&zzzz;",
    ] {
        assert_eq!(text_of(source), source, "{source}");
    }
    // The first and last names in byte order decode.
    assert_eq!(text_of("&AElig;"), "\u{c6}");
    assert_eq!(text_of("&zwnj;"), "\u{200c}");
}
