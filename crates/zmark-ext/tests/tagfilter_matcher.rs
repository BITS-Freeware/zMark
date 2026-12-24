//! Unit tests for the tagfilter matcher itself (`starts_with_listed_tag`
//! and its boundary class), exercised through the extension's public
//! `html_filter` hook. The spec file (`spec/tagfilter.md`) pins the
//! rendered output; these tests pin the matcher's branch decisions the
//! spec examples do not reach.

use zmark_core::extension::Extension;
use zmark_ext::tagfilter::Tagfilter;

/// Shorthand: does the filter reject this literal (returning true =
/// keep, so a blacklisted start returns false)?
fn keeps(literal: &[u8]) -> bool {
    Tagfilter.html_filter(literal)
}

/// Short and non-`<` literals never match: the length and first-byte
/// guards reject before any name comparison.
#[test]
fn short_and_plain_literals_pass_through() {
    assert!(keeps(b""), "an empty literal has no tag");
    assert!(keeps(b"<"), "lone < is under the 3-byte floor");
    assert!(keeps(b"<x"), "two bytes cannot carry a full name");
    assert!(keeps(b"xmp"), "no leading < means no tag");
    assert!(keeps(b" a < b"), "the < is not at the start");
}

/// The optional closing slash is part of the match.
#[test]
fn closing_slash_is_matched() {
    assert!(!keeps(b"</script>"), "a closing blacklisted tag filters");
    assert!(keeps(b"</span>"), "a closing unlisted tag passes");
    assert!(
        !keeps(b"</TITLE>x"),
        "the slash form is case-insensitive too"
    );
}

/// The name matches case-insensitively, in full, against every
/// blacklist entry.
#[test]
fn every_blacklist_entry_matches_case_insensitively() {
    for tag in [
        "title",
        "textarea",
        "style",
        "xmp",
        "iframe",
        "noembed",
        "noframes",
        "script",
        "plaintext",
    ] {
        let upper = format!("<{}/>", tag.to_ascii_uppercase());
        assert!(!keeps(upper.as_bytes()), "{tag} must filter in caps");
        let unclosed = format!("<{} ", tag);
        assert!(
            !keeps(unclosed.as_bytes()),
            "{tag} must filter unclosed-with-boundary"
        );
        assert!(
            keeps(format!("<{}", tag).as_bytes()),
            "{tag} with no boundary byte passes (the name-at-end rule)"
        );
    }
}

/// The reference's `is_tag` over the blacklist, written plainly: every
/// listed name tried in turn, a byte at a time.
fn reference_filters(literal: &[u8]) -> bool {
    const LISTED: [&str; 9] = [
        "title",
        "textarea",
        "style",
        "xmp",
        "iframe",
        "noembed",
        "noframes",
        "script",
        "plaintext",
    ];
    LISTED.iter().any(|tag| {
        if literal.len() < 3 || literal[0] != b'<' {
            return false;
        }
        let mut at = 1;
        if literal[at] == b'/' {
            at += 1;
        }
        for want in tag.bytes() {
            match literal.get(at) {
                Some(byte) if byte.to_ascii_lowercase() == want => at += 1,
                _ => return false,
            }
        }
        match literal.get(at) {
            Some(b' ' | b'\t' | b'\r' | b'\n' | b'>') => true,
            Some(b'/') => literal.get(at + 1) == Some(&b'>'),
            _ => false,
        }
    })
}

/// The matcher agrees with the reference on every listed name, every
/// prefix of one, and every other first letter, in either case, with
/// and without the closing slash, before every kind of byte that may
/// end a name or not.
#[test]
fn agrees_with_the_reference_matcher() {
    let names = [
        "title",
        "textarea",
        "style",
        "xmp",
        "iframe",
        "noembed",
        "noframes",
        "script",
        "plaintext",
    ];
    let mut stems: Vec<String> = Vec::new();
    for name in names {
        for len in 0..=name.len() {
            stems.push(name[..len].to_owned());
            stems.push(name[..len].to_ascii_uppercase());
        }
    }
    for letter in (b'a'..=b'z').chain(b'A'..=b'Z').chain(*b"0!?") {
        stems.push(format!("{}x", char::from(letter)));
    }
    stems.push("\u{e9}x".to_owned());
    let ends: [&[u8]; 13] = [
        b"", b" ", b"\t", b"\r", b"\n", b"\x0b", b"\x0c", b">", b"/", b"/>", b"x", b"_", b"> y",
    ];
    let mut checked = 0;
    let factory = zmark_ext::tagfilter::tagfilter();
    for stem in &stems {
        for slash in ["", "/"] {
            for end in ends {
                let mut literal = format!("<{slash}{stem}").into_bytes();
                literal.extend_from_slice(end);
                let expected = !reference_filters(&literal);
                assert_eq!(
                    keeps(&literal),
                    expected,
                    "{:?}",
                    String::from_utf8_lossy(&literal)
                );
                assert_eq!(
                    factory.html_filter(&literal),
                    expected,
                    "factory {:?} (native-gfm={})",
                    String::from_utf8_lossy(&literal),
                    cfg!(all(feature = "native-gfm", not(target_family = "wasm")))
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 4_000, "only {checked} literals were compared");
}

/// A name that diverges from a blacklist entry passes: the mismatch
/// can fall in the middle or at the last letter, and a longer literal
/// that merely starts like a blacklisted name (e.g. `<small`) passes
/// because the boundary byte decides, not the name.
#[test]
fn lookalike_names_pass_through() {
    assert!(keeps(b"<scrip>"), "a truncated name is a different tag");
    assert!(keeps(b"<styles>"), "extra letters make a different tag");
    assert!(
        keeps(b"<small>"),
        "<small starts like <s(tyle) but is not it"
    );
    assert!(keeps(b"<tittle>"), "one letter off in the middle passes");
    assert!(keeps(b"<titl>"), "a shorter name passes");
}

/// The byte after the name decides: whitespace (the reference's
/// `cmark_isspace` class), `>` and `/>` filter; other bytes do not.
#[test]
fn boundary_byte_decides() {
    assert!(!keeps(b"<script "), "trailing space is a boundary");
    assert!(!keeps(b"<script\t"), "tab is a boundary");
    assert!(!keeps(b"<script\r"), "carriage return is a boundary");
    assert!(!keeps(b"<script\n"), "line feed is a boundary");
    assert!(!keeps(b"<script>"), "> is a boundary");
    assert!(!keeps(b"<script/>"), "the self-closing form filters");
    assert!(
        keeps(b"<scriptx"),
        "a letter after the name is not a boundary"
    );
    assert!(
        keeps(b"<script_"),
        "underscore after the name is not a boundary"
    );
    // Vertical tab and form feed are NOT in the reference's boundary
    // class here (decision 0016), unlike the core's whitespace.
    assert!(keeps(b"<script\x0b"), "vertical tab is not a boundary");
    assert!(keeps(b"<script\x0c"), "form feed is not a boundary");
}

/// A literal that ends right after a complete name has no boundary
/// byte and does not filter.
#[test]
fn name_at_end_of_literal_passes() {
    assert!(keeps(b"<script"), "no boundary byte, no filter");
    assert!(keeps(b"</style"), "the same for the closing form");
}

/// The extension reports `filters_html`, and its name is `tagfilter`.
#[test]
fn surface() {
    assert!(Tagfilter.filters_html());
    assert_eq!(Tagfilter.name(), "tagfilter");
}

fn gfm_html(source: &str) -> String {
    let mut options = zmark_core::extension::Options::new();
    for extension in zmark_ext::by_name("gfm").expect("a built-in name") {
        options.extension(extension);
    }
    zmark_core::basic_html::render_with(&zmark_core::parser::parse_with(source, &options), &options)
}

/// Every `<` in inline raw HTML is checked, not only the node's start
/// as cmark-gfm does: a browser ends a comment at `--!>` and a
/// processing instruction or CDATA section at the first `>`, so a tag
/// that CommonMark keeps inside one inline node can be a real tag to
/// the browser.
#[test]
fn inline_raw_html_is_checked_at_every_tag_start() {
    // The browser runs these scripts; the filter escapes them.
    assert_eq!(
        gfm_html("a <!-- x --!> <script>alert(1)</script> --> b\n"),
        "<p>a <!-- x --!> &lt;script>alert(1)&lt;/script> --> b</p>\n"
    );
    assert_eq!(
        gfm_html("a <? x > <script>alert(1)</script> ?> b\n"),
        "<p>a <? x > &lt;script>alert(1)&lt;/script> ?> b</p>\n"
    );
    assert_eq!(
        gfm_html("a <![CDATA[ x > <script>alert(1)</script> ]]> b\n"),
        "<p>a <![CDATA[ x > &lt;script>alert(1)&lt;/script> ]]> b</p>\n"
    );
    // Inside a comment or an attribute value the escape changes nothing
    // a browser shows.
    assert_eq!(
        gfm_html("a <!-- <title> --> b\n"),
        "<p>a <!-- &lt;title> --> b</p>\n"
    );
    assert_eq!(
        gfm_html("a <span title=\"<script>\">b</span>\n"),
        "<p>a <span title=\"&lt;script>\">b</span></p>\n"
    );
    assert_eq!(gfm_html("a <title> b\n"), "<p>a &lt;title> b</p>\n");
    assert_eq!(
        gfm_html("<div>\n<!-- <title> --><script>\n</div>\n"),
        "<div>\n<!-- &lt;title> -->&lt;script>\n</div>\n"
    );
}
