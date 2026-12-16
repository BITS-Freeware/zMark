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
