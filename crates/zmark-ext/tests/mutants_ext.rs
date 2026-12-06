//! Kill tests for the cargo-mutants survivors in `zmark-ext` that M20's
//! run found (decision 0040's policy; `TESTING.md` records the run).
//!
//! Each test asserts the reference's behavior, checked against
//! cmark-gfm 0.29.0.gfm.13, and its `kills:` comment names the mutants
//! it catches.

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

fn gfm_html(src: &str) -> String {
    let mut options = Options::new();
    for extension in zmark_ext::by_name("gfm").expect("the GFM set") {
        options.extension(extension);
    }
    render_with(&parse_with(src, &options), &options)
}

#[test]
fn a_scheme_url_may_start_its_host_with_a_four_byte_character() {
    // kills: crates/zmark-ext/src/autolink.rs:45:9: delete match arm 0xF0..= 0xF4 in decode_char
    // The safety check reads the host's first character whole; a
    // letter outside the Basic Multilingual Plane is a host character.
    // (The domain scan itself steps byte by byte, as the reference's
    // does, so it stops at any character's second byte either way.)
    assert_eq!(
        gfm_html("http://\u{1d41a}b.com\n"),
        "<p><a href=\"http://%F0%9D%90%9Ab.com\">http://\u{1d41a}b.com</a></p>\n"
    );
}

#[test]
fn a_domain_scan_steps_over_a_backslash() {
    // kills: crates/zmark-ext/src/autolink.rs:105:45: replace < with == in check_domain
    // kills: crates/zmark-ext/src/autolink.rs:105:45: replace < with > in check_domain
    // kills: crates/zmark-ext/src/autolink.rs:105:52: replace - with / in check_domain
    // kills: crates/zmark-ext/src/autolink.rs:106:15: replace += with *= in check_domain
    // The reference's domain scan skips the byte after a backslash, so
    // it goes on to see the underscore in the second-to-last segment,
    // which rules the link out. The backslash sits past the line's
    // middle, where a halved bound would stop the scan at it instead.
    assert_eq!(
        gfm_html("www.abcdefghij\\x_y.com\n"),
        "<p>www.abcdefghij\\x_y.com</p>\n"
    );
}

#[test]
fn a_domain_scan_takes_a_backslash_two_bytes_from_the_end_as_it_is() {
    // kills: crates/zmark-ext/src/autolink.rs:105:45: replace < with <= in check_domain
    // kills: crates/zmark-ext/src/autolink.rs:105:52: replace - with + in check_domain
    // On the subject's last line the scan leaves the last byte out, so
    // a backslash just before it is not stepped over: the scan stops
    // there, never sees the underscore, and the link stands.
    assert_eq!(
        gfm_html("www.ab\\_\n"),
        "<p><a href=\"http://www.ab%5C\">www.ab\\</a>_</p>\n"
    );
}

#[test]
fn a_scheme_url_scan_leaves_the_last_byte_out() {
    // kills: crates/zmark-ext/src/autolink.rs:258:59: replace - with + in url_match
    // The host scan gets the line's length less the scheme's `://`,
    // so on the last line it stops before the trailing underscore.
    assert_eq!(
        gfm_html("http://a.b_\n"),
        "<p><a href=\"http://a.b\">http://a.b</a>_</p>\n"
    );
}

#[test]
fn an_email_at_the_end_of_its_text_leaves_no_empty_text_after_it() {
    // kills: crates/zmark-ext/src/autolink.rs:620:26: replace < with <= in Autolink::split_text_at_emails
    // The empty text before the link is the reference's zero-length
    // chunk; nothing follows the link.
    use zmark_core::node::Node;
    let mut options = Options::new();
    options.extension(zmark_ext::autolink());
    let document = parse_with("a@b.c\n", &options);
    let paragraph = document
        .arena
        .iter()
        .find(|&id| matches!(document.arena.kind(id), Node::Paragraph))
        .expect("a paragraph");
    let kinds: Vec<&str> = document
        .arena
        .children(paragraph)
        .iter()
        .map(|&id| document.arena.kind(id).kind_name())
        .collect();
    assert_eq!(kinds, ["text", "link"]);
}

#[test]
fn every_built_in_declares_its_incremental_class() {
    // kills: crates/zmark-ext/src/lib.rs:33:9: replace <impl Extension for Strikethrough>::incremental -> zmark_core::extension::Incremental with Default::default()
    // kills: crates/zmark-ext/src/highlight.rs:37:9: replace <impl Extension for Highlight>::incremental -> zmark_core::extension::Incremental with Default::default()
    // kills: crates/zmark-ext/src/heading_identifiers.rs:78:9: replace <impl Extension for HeadingIdentifiers>::incremental -> zmark_core::extension::Incremental with Default::default()
    // kills: crates/zmark-ext/src/front_matter.rs:56:9: replace <impl Extension for FrontMatterWith>::incremental -> zmark_core::extension::Incremental with Default::default()
    // The class an update relies on (decision 0050). A built-in that
    // fell back to the default would still render correctly, but every
    // update with it registered would take a full parse.
    use zmark_core::extension::Incremental::{
        BlockLocal, BlockLocalPass, DocumentPass, WholeTreePass,
    };
    let expected = [
        ("tables", BlockLocal),
        ("strikethrough", BlockLocal),
        ("autolink", BlockLocalPass),
        ("tasklist", BlockLocal),
        ("tagfilter", BlockLocal),
        ("footnotes", DocumentPass),
        ("front_matter", BlockLocal),
        ("heading_identifiers", WholeTreePass),
        ("description_lists", BlockLocal),
        ("math", BlockLocal),
        ("wiki_links", BlockLocal),
        ("highlight", BlockLocal),
        ("smart_typography", BlockLocalPass),
    ];
    for (name, class) in expected {
        let extensions = zmark_ext::by_name(name).expect("a built-in");
        assert_eq!(extensions[0].incremental(), class, "{name}");
    }
    assert_eq!(
        zmark_ext::front_matter_with("+++").incremental(),
        BlockLocal,
        "front matter with its own delimiter"
    );
}

#[test]
fn a_table_records_its_column_alignments() {
    // kills: crates/zmark-ext/src/tables.rs:139:9: replace <impl Extension for Tables>::close with ()
    // The alignments travel on the table node for renderers other than
    // the HTML one, which reads them from the cells.
    use zmark_core::extension::AttrValue;
    use zmark_core::node::Node;
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    let document = parse_with("| a | b | c |\n| :- | - | -: |\n", &options);
    let aligns = document
        .arena
        .iter()
        .find_map(|id| match document.arena.kind(id) {
            Node::Extension(ext) if ext.kind == "table" => ext
                .attrs
                .iter()
                .find(|(name, _)| name == "aligns")
                .map(|(_, value)| value.clone()),
            _ => None,
        });
    assert_eq!(aligns, Some(AttrValue::Str("left,,right".to_owned())));
}

#[test]
fn an_unescaped_pipe_maps_to_the_pipe() {
    // kills: crates/zmark-ext/src/tables.rs:380:32: replace + with * in unescape_pipes
    // kills: crates/zmark-ext/src/tables.rs:380:32: replace + with - in unescape_pipes
    // A cell's `\|` becomes `|`, whose source byte is the pipe, so a
    // text that ends with it ends after the pipe.
    use zmark_core::node::Node;
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    let source = "| a |\n| - |\n| x\\| |\n";
    let document = parse_with(source, &options);
    let span = document
        .arena
        .iter()
        .find_map(|id| match document.arena.kind(id) {
            Node::Text(text) if text.as_ref() == "x|" => Some(document.arena.span(id)),
            _ => None,
        })
        .expect("the cell's text");
    assert_eq!(&source[span.start..span.end], "x\\|");
}

#[test]
fn a_delimiter_row_may_end_with_a_pipe_and_spaces() {
    // kills: crates/zmark-ext/src/tables.rs:428:23: replace += with -= in scan_delimiter_row
    assert_eq!(
        gfm_html("| a |\n|-|  \n| b |\n"),
        "<table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td>b</td>\n</tr>\n</tbody>\n</table>\n"
    );
}

#[test]
fn footnote_labels_collapse_unicode_whitespace_as_comrak_does() {
    // kills: crates/zmark-ext/src/footnotes.rs:752:16: delete ! in normalize_preserve
    // Footnotes follow comrak (decision 0018), whose label match
    // collapses each run of Unicode whitespace to one space: a no-break
    // space is a separator, not nothing.
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    let html = |src: &str| render_with(&parse_with(src, &options), &options);
    assert_eq!(
        html("x[^a\u{a0}b]\n\n[^ab]: note\n"),
        "<p>x[^a\u{a0}b]</p>\n"
    );
    assert!(
        html("x[^a\u{a0}\u{3000}b]\n\n[^a\u{2003}b]: note\n").contains("footnote-ref"),
        "a run of whitespace matches one"
    );
}
