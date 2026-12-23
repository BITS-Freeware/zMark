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

/// A reference has one to seven decimal digits, or one to six
/// hexadecimal ones, and its semicolon; a number that is no character
/// is U+FFFD.
#[test]
fn numeric_references_have_a_bounded_number_of_digits() {
    for (source, text) in [
        ("&#1;", "\u{1}"),
        ("&#0000065;", "A"),
        ("&#00000065;", "&#00000065;"),
        ("&#x000041;", "A"),
        ("&#X41;", "A"),
        ("&#x0000041;", "&#x0000041;"),
        ("&#1114111;", "\u{10ffff}"),
        ("&#1114112;", "\u{fffd}"),
        ("&#x10ffff;", "\u{10ffff}"),
        ("&#x110000;", "\u{fffd}"),
        ("&#0;", "\u{fffd}"),
        ("&#x0;", "\u{fffd}"),
        ("&#xd7ff;", "\u{d7ff}"),
        ("&#xd800;", "\u{fffd}"),
        ("&#xDFFF;", "\u{fffd}"),
        ("&#xe000;", "\u{e000}"),
        // Digits as far as the text goes, without a semicolon.
        ("&#65", "&#65"),
        ("&#x41", "&#x41"),
        ("&#x", "&#x"),
        ("&#", "&#"),
        ("&#;", "&#;"),
        ("&#x;", "&#x;"),
        ("&#99999999999999999999;", "&#99999999999999999999;"),
    ] {
        assert_eq!(text_of(source), text, "{source}");
    }
}

/// An autolink's address and its text both read character references,
/// each of them, with the text between and after them kept.
#[test]
fn an_autolink_reads_its_references() {
    let html =
        |source: &str| zmark_core::basic_html::render(&zmark_core::parser::parse_document(source));
    assert_eq!(
        html("<https://example.com/?a&amp;b&copy;c&d>"),
        "<p><a href=\"https://example.com/?a&amp;b%C2%A9c&amp;d\">https://example.com/?a&amp;b\u{a9}c&amp;d</a></p>\n"
    );
    assert_eq!(
        html("<a&b@example.com>"),
        "<p><a href=\"mailto:a&amp;b@example.com\">a&amp;b@example.com</a></p>\n"
    );
}
