//! The renderer's escaping helpers, which write into the output
//! directly (decision 0073).

use zmark_core::basic_html::{escape_href, escape_href_into, escape_html};

#[test]
fn hrefs_encode_every_byte_outside_the_safe_set() {
    assert_eq!(escape_href("/a b"), "/a%20b");
    assert_eq!(escape_href("/é"), "/%C3%A9");
    assert_eq!(escape_href("é"), "%C3%A9");
    assert_eq!(escape_href("x&y'z"), "x&amp;y&#x27;z");
    assert_eq!(escape_href("/ü/ö?q=ä#ß"), "/%C3%BC/%C3%B6?q=%C3%A4#%C3%9F");
    assert_eq!(escape_href("😀"), "%F0%9F%98%80");
    assert_eq!(escape_href(""), "");
}

/// The escape a byte at a time: every byte outside the safe set
/// percent-encoded, but `&` and `'` as entities.
fn href_a_byte_at_a_time(url: &str) -> String {
    let mut out = String::new();
    for byte in url.bytes() {
        match byte {
            b'&' => out.push_str("&amp;"),
            b'\'' => out.push_str("&#x27;"),
            byte if byte.is_ascii_alphanumeric() || b"-_.+!*(),%#@?=;:/$~".contains(&byte) => {
                out.push(char::from(byte));
            }
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Every ASCII byte and a two-byte character, alone and in runs of
/// safe bytes around the eight the escape reads at a time, at every
/// place in the run.
#[test]
fn hrefs_escape_as_a_byte_at_a_time_does() {
    let pieces = (0u8..0x80)
        .map(|byte| char::from(byte).to_string())
        .chain(["\u{e9}".to_owned()]);
    for piece in pieces {
        for len in 0..20 {
            for at in 0..=len {
                let url = format!("{}{piece}{}", "a".repeat(at), "b".repeat(len - at));
                assert_eq!(escape_href(&url), href_a_byte_at_a_time(&url), "{url:?}");
            }
        }
    }
}

#[test]
fn href_escaping_appends() {
    let mut out = String::from("<a href=\"");
    escape_href_into(&mut out, "/a b");
    assert_eq!(out, "<a href=\"/a%20b");
}

#[test]
fn images_escape_their_alt_text_piece_by_piece() {
    let doc = zmark_core::parser::parse_document("![a <b> & `c\"d` *e*](/u \"t&\")\n");
    assert_eq!(
        zmark_core::basic_html::render(&doc),
        format!(
            "<p><img src=\"/u\" alt=\"{}\" title=\"t&amp;\" /></p>\n",
            escape_html("a <b> & c\"d e")
        )
    );
}
