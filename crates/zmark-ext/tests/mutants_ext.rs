//! Kill tests for the cargo-mutants survivors in `zmark-ext` that M20's
//! run found (decision 0040's policy; `docs/testing/results.md` records
//! the run).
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

#[test]
fn only_description_lists_take_a_preceding_paragraph() {
    // kills: crates/zmark-ext/src/deflists.rs:106:9: replace <impl Extension for DescriptionLists>::takes_preceding_paragraph -> bool with false
    // An incremental update reparses the paragraph before an edited
    // description list item, which may be its term.
    for &name in zmark_ext::BUILTIN_NAMES {
        let extensions = zmark_ext::by_name(name).expect("a built-in");
        assert_eq!(
            extensions[0].takes_preceding_paragraph(),
            name == "description_lists",
            "{name}"
        );
    }
}

#[test]
fn every_built_in_declares_its_kinds() {
    // kills: crates/zmark-ext/src/front_matter.rs:103:9: replace <impl Extension for FrontMatter>::kinds -> Vec<KindDecl> with vec![]
    // kills: crates/zmark-ext/src/wiki_links.rs:48:9: replace <impl Extension for WikiLinks>::kinds -> Vec<KindDecl> with vec![]
    // The declarations are what the exporters, the writer and the C
    // ABI read; an extension's nodes are only ever of its own kinds.
    let expected: [(&str, &[&str]); 13] = [
        ("tables", &["table", "table_row", "table_cell"]),
        ("strikethrough", &["strikethrough"]),
        ("autolink", &[]),
        ("tasklist", &[]),
        ("tagfilter", &[]),
        ("footnotes", &["footnote_definition", "footnote_reference"]),
        ("front_matter", &["front_matter"]),
        ("heading_identifiers", &[]),
        (
            "description_lists",
            &[
                "description_list",
                "description_item",
                "description_term",
                "description_details",
                "description_details_loose",
            ],
        ),
        ("math", &["math_inline", "math_display", "math_block"]),
        ("wiki_links", &["wiki_link"]),
        ("highlight", &["mark"]),
        ("smart_typography", &[]),
    ];
    for (name, kinds) in expected {
        let extensions = zmark_ext::by_name(name).expect("a built-in");
        let declared: Vec<String> = extensions[0]
            .kinds()
            .into_iter()
            .map(|decl| decl.kind)
            .collect();
        assert_eq!(declared, kinds, "{name}");
    }
}

#[test]
fn an_html_block_ending_a_definition_keeps_its_closing_tag() {
    // kills: crates/zmark-ext/src/footnotes.rs:543:52: replace && with || in Footnotes::write_item
    // Only a paragraph takes the backrefs inside it; raw HTML that
    // ends with `</p>` is not one (comrak 0.51.0 agrees).
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    let html = render_with(&parse_with("x[^1]\n\n[^1]: <p>y</p>\n", &options), &options);
    assert!(
        html.contains(
            "<li id=\"fn-1\">\n<p>y</p>\n<a href=\"#fnref-1\" class=\"footnote-backref\""
        ),
        "{html}"
    );
}

#[test]
fn footnotes_own_the_broken_reference_problems_they_record() {
    // kills: crates/zmark-ext/src/footnotes.rs:378:9: replace <impl Extension for Footnotes>::owns_problem -> bool with true
    // kills: crates/zmark-ext/src/footnotes.rs:378:9: replace <impl Extension for Footnotes>::owns_problem -> bool with false
    // An incremental update drops the problems the extension claims
    // before running its document pass again, and only those.
    let footnotes = zmark_ext::footnotes();
    let mut options = Options::new();
    options.extension(footnotes.clone());
    let document = parse_with("a[^x]\n", &options);
    assert_eq!(document.problems.len(), 1);
    assert!(footnotes.owns_problem(&document.problems[0]));
    let other =
        zmark_core::problems::Problem::new("nesting limit reached", document.problems[0].span);
    assert!(!footnotes.owns_problem(&other));
}

#[test]
fn the_footnote_pass_starts_again_from_the_parse() {
    // kills: crates/zmark-ext/src/footnotes.rs:686:5: replace payload_remove with ()
    // kills: crates/zmark-ext/src/footnotes.rs:692:40: replace != with == in payload_remove
    // An update runs the pass again over nodes an earlier run wrote to
    // (decision 0056). With the definition gone, the reference it
    // resolved must come out broken, its label kept.
    use zmark_core::extension::TreeCtx;
    let footnotes = zmark_ext::footnotes();
    let mut options = Options::new();
    options.extension(footnotes.clone());
    let source = "x[^1]\n\n[^1]: a\n";
    let mut document = parse_with(source, &options);
    let root = document.root;
    let first = document.arena.children(root)[0];
    document.arena.set_children(root, vec![first]);
    footnotes.post_process(&mut TreeCtx::new(
        &mut document.arena,
        root,
        source,
        &options,
        &mut document.problems,
    ));
    assert_eq!(render_with(&document, &options), "<p>x[^1]</p>\n");
}

#[test]
fn a_tasklist_scan_reads_no_byte_past_the_line() {
    // kills: crates/zmark-ext/src/tasklist.rs:122:13: replace < with <= in scan_tasklist
    // kills: crates/zmark-ext/src/tasklist.rs:132:23: replace < with <= in scan_tasklist
    // kills: crates/zmark-ext/src/tasklist.rs:138:31: replace > with == in scan_tasklist
    // kills: crates/zmark-ext/src/tasklist.rs:156:13: replace < with <= in scan_box_after
    // The scanner is public, so any line reaches it: one that is all
    // spaces, ends in its digits or its marker's spaces, or holds only
    // a digit is no task item.
    use zmark_ext::tasklist::scan_tasklist;
    for line in [&b"   "[..], b"12", b"1", b"- ", b"-"] {
        assert!(!scan_tasklist(line), "{line:?}");
    }
    assert!(scan_tasklist(b"- [ ] a"));
    assert!(scan_tasklist(b"12. [x] a"));
}

#[test]
fn a_tasklist_marker_is_digits_and_one_character_that_is_no_line_end() {
    // kills: crates/zmark-ext/src/tasklist.rs:135:30: replace - with + in scan_tasklist
    // kills: crates/zmark-ext/src/tasklist.rs:138:44: replace || with && in scan_tasklist
    // kills: crates/zmark-ext/src/tasklist.rs:138:63: replace - with + in scan_tasklist
    // kills: crates/zmark-ext/src/tasklist.rs:138:63: replace - with / in scan_tasklist
    // The reference's `[0-9]+ .` takes any one character but a line
    // feed after the digits, wherever the digits start.
    use zmark_ext::tasklist::scan_tasklist;
    assert!(!scan_tasklist(b"1\n [ ] x"));
    assert!(!scan_tasklist(b"  1xyz [ ] a"));
    assert!(scan_tasklist(b"  1) [ ] a"));
}

#[test]
fn a_heading_identifier_takes_the_text_of_extension_nodes() {
    // kills: crates/zmark-ext/src/heading_identifiers.rs:203:13: delete match arm Node::Extension(_) in collect_text
    let mut options = Options::new();
    options.extension(zmark_ext::heading_identifiers());
    options.extension(zmark_ext::strikethrough());
    assert_eq!(
        render_with(&parse_with("# a ~~b~~\n", &options), &options),
        "<h1 id=\"a-b\">a <del>b</del></h1>\n"
    );
}

/// A loaded (not built-in) extension whose `%…%` spans hold inline
/// content: smart typography treats its nodes as literal.
struct Keep;

impl zmark_core::extension::Extension for Keep {
    fn name(&self) -> &str {
        "keep"
    }

    fn kinds(&self) -> Vec<zmark_core::extension::KindDecl> {
        vec![zmark_core::extension::KindDecl {
            kind: "keep".to_owned(),
            container: false,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"%"
    }

    fn inline_trigger(&self, ctx: &mut zmark_core::extension::InlineTriggerCtx<'_, '_, '_, '_>) {
        let run = ctx.scan_run();
        if run.can_open || run.can_close {
            ctx.push_delim(&run, zmark_core::extension::Name::from_static("keep"));
        }
    }

    fn render(
        &self,
        _node: &zmark_core::extension::ExtNode,
        children: &[zmark_core::extension::RenderedChild<'_>],
        out: &mut String,
    ) {
        out.push_str("<span class=\"keep\">");
        for child in children {
            out.push_str(&child.html);
        }
        out.push_str("</span>");
    }
}

#[test]
fn smart_typography_leaves_loaded_nodes_as_written() {
    // kills: crates/zmark-ext/src/smart_typography.rs:93:5: replace is_replaced_source -> bool with false
    // kills: crates/zmark-ext/src/smart_typography.rs:93:5: delete ! in is_replaced_source
    // kills: crates/zmark-ext/src/smart_typography.rs:152:9: replace <impl Extension for SmartTypography>::post_process with ()
    // kills: crates/zmark-ext/src/smart_typography.rs:163:17: replace || with && in <impl Extension for SmartTypography>::post_process
    // A loaded extension's content follows its own rules: the dashes
    // and quotes the triggers made inside it go back to the source's
    // characters, while the prose around it keeps them.
    let mut options = Options::new();
    options.extension(zmark_ext::smart_typography());
    options.extension(std::sync::Arc::new(Keep));
    assert_eq!(
        render_with(
            &parse_with("%a--b \"c\"% and \"d\"--e\n", &options),
            &options
        ),
        "<p><span class=\"keep\">a--b &quot;c&quot;</span> and \u{201c}d\u{201d}\u{2013}e</p>\n"
    );
}

#[test]
fn smart_typography_leaves_math_alone() {
    // Math content is source: the triggers never see it.
    let mut options = Options::new();
    options.extension(zmark_ext::smart_typography());
    options.extension(zmark_ext::math());
    assert_eq!(
        render_with(
            &parse_with("$a--b \"c\"$ and \"d\"--e\n", &options),
            &options
        ),
        "<p><span data-math-style=\"inline\">a--b &quot;c&quot;</span> and \u{201c}d\u{201d}\u{2013}e</p>\n"
    );
}

#[test]
fn smart_typography_restores_only_what_it_replaced() {
    // kills: crates/zmark-ext/src/smart_typography.rs:93:5: replace is_replaced_source -> bool with true
    // kills: crates/zmark-ext/src/smart_typography.rs:94:9: replace && with || in is_replaced_source
    // An en dash written as a character reference is the source's own
    // character: a loaded extension's node keeps it.
    let mut options = Options::new();
    options.extension(zmark_ext::smart_typography());
    options.extension(std::sync::Arc::new(Keep));
    assert_eq!(
        render_with(&parse_with("%a&ndash;b%\n", &options), &options),
        "<p><span class=\"keep\">a\u{2013}b</span></p>\n"
    );
}

#[test]
fn smart_typography_treats_other_built_ins_as_prose() {
    // kills: crates/zmark-ext/src/smart_typography.rs:155:21: replace != with == in <impl Extension for SmartTypography>::post_process
    let mut options = Options::new();
    options.extension(zmark_ext::smart_typography());
    options.extension(zmark_ext::tables());
    options.extension(zmark_ext::math());
    assert_eq!(
        render_with(&parse_with("| \"a\"--b |\n| - |\n", &options), &options),
        "<table>\n<thead>\n<tr>\n<th>\u{201c}a\u{201d}\u{2013}b</th>\n</tr>\n</thead>\n</table>\n"
    );
}

#[test]
fn smart_typography_skips_no_bytes_in_the_flanking_walk() {
    // kills: crates/zmark-ext/src/smart_typography.rs:117:9: replace <impl Extension for SmartTypography>::inline_skip_bytes -> &[u8] with Vec::leak(vec![1])
    // The character before the closer is the control character, not
    // the space before it, so the closer is right-flanking (cmark
    // 0.31.2 --smart agrees).
    let mut options = Options::new();
    options.extension(zmark_ext::smart_typography());
    assert_eq!(
        render_with(&parse_with("*a \u{1}*\n", &options), &options),
        "<p><em>a \u{1}</em></p>\n"
    );
}

/// Every node of a table, as kind and span, in document order.
fn table_spans(source: &str) -> Vec<String> {
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    let document = parse_with(source, &options);
    let mut out = Vec::new();
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        let label = match document.arena.kind(id) {
            zmark_core::node::Node::Extension(ext) => ext.kind.to_string(),
            zmark_core::node::Node::Text(text) => format!("text {text:?}"),
            zmark_core::node::Node::Paragraph => "paragraph".to_owned(),
            zmark_core::node::Node::Document => "document".to_owned(),
            other => format!("{other:?}"),
        };
        let span = document.arena.span(id);
        out.push(format!("{label} {}-{}", span.start, span.end));
        stack.extend(document.arena.children(id).iter().rev());
    }
    out
}

#[test]
fn a_header_after_a_line_join_maps_its_first_byte_to_the_source() {
    // kills: crates/zmark-ext/src/tables.rs:230:65: replace + with * in Tables::try_header
    // The header line's leading spaces are not paragraph text; its
    // first cell's text starts at the `a`, not at the line's start.
    assert_eq!(
        table_spans("pre\n  a | b\n--- | ---\n"),
        [
            "document 0-22",
            "paragraph 0-3",
            "text \"pre\" 0-3",
            "table 6-21",
            "table_row 6-11",
            "table_cell 6-7",
            "text \"a\" 6-7",
            "table_cell 10-11",
            "text \"b\" 10-11",
        ]
    );
}

#[test]
fn an_escaped_pipe_maps_to_the_pipe() {
    // kills: crates/zmark-ext/src/tables.rs:374:32: replace + with * in unescape_pipes
    // The `|` that `\|` unescapes to came from the pipe byte.
    assert_eq!(
        table_spans("| \\| |\n| - |\n"),
        [
            "document 0-13",
            "table 0-12",
            "table_row 0-6",
            "table_cell 2-4",
            "text \"|\" 3-4",
        ]
    );
}

/// The digit rules that keep prices from opening inline math do not
/// apply to display math.
#[test]
fn display_math_may_touch_a_digit() {
    let mut options = Options::new();
    options.extension(zmark_ext::math());
    for (source, display) in [("$$1+1$$", "1+1"), ("5$$x$$", "x")] {
        let html = render_with(&parse_with(source, &options), &options);
        assert!(html.contains("display") && html.contains(display), "{html}");
    }
}

/// Emphasis looks through a highlight's equals signs at the character
/// past them, as it looks through strikethrough's tildes, and takes no
/// equals sign as text when the extension is off.
#[test]
fn emphasis_looks_through_a_highlight() {
    let mut options = Options::new();
    options.extension(zmark_ext::highlight());
    let source = "a*==b==*c";
    assert_eq!(
        render_with(&parse_with(source, &options), &options),
        "<p>a<em><mark>b</mark></em>c</p>\n"
    );
    let plain = Options::new();
    assert_eq!(
        render_with(&parse_with(source, &plain), &plain),
        "<p>a*==b==*c</p>\n"
    );
}

/// An ordered marker is digits and one more character, then a space.
#[test]
fn a_task_box_needs_a_whole_ordered_marker_before_it() {
    use zmark_ext::tasklist::scan_tasklist;
    for (line, found) in [
        ("1. [x] a", true),
        ("12) [ ] a", true),
        ("1  [x] a", true),
        ("1 [x] a", false),
        ("12 [x] a", true),
        (". [x] a", false),
        ("1.[x] a", false),
        ("1.", false),
        ("1", false),
    ] {
        assert_eq!(scan_tasklist(line.as_bytes()), found, "{line:?}");
    }
}

#[test]
fn tasklist_does_not_claim_later_lines_or_non_bracket_content() {
    let mut options = Options::new();
    options.extension(zmark_ext::tasklist());
    // A later line inside a list item that matches `scan_tasklist` on
    // the raw line must neither turn the item into a task item nor
    // consume three bytes off the line's content.
    assert_eq!(
        render_with(
            &parse_with("- item1\n\n  1a [x] hello\n", &options),
            &options
        ),
        "<ul>\n<li>\n<p>item1</p>\n<p>1a [x] hello</p>\n</li>\n</ul>\n"
    );
    // Even an initially blank list item must not be claimed on a later
    // line whose content does not start with `[`.
    assert_eq!(
        render_with(&parse_with("-\n  1a [x] hello\n", &options), &options),
        "<ul>\n<li>1a [x] hello</li>\n</ul>\n"
    );
    // An item whose link reference definition dissolved leaves no
    // children behind, yet is not a fresh item on later lines (and the
    // blank line after the definition makes the list loose).
    assert_eq!(
        render_with(
            &parse_with("- [a]: /u\n\n  1a [x] hello\n", &options),
            &options
        ),
        "<ul>\n<li>\n<p>1a [x] hello</p>\n</li>\n</ul>\n"
    );
    assert_eq!(
        render_with(
            &parse_with("- [a]: /u\n\n  [x] hello\n", &options),
            &options
        ),
        "<ul>\n<li>\n<p>[x] hello</p>\n</li>\n</ul>\n"
    );
    // Genuine nested task items still work.
    assert_eq!(
        render_with(
            &parse_with("- item1\n\n  - [x] nested\n", &options),
            &options
        ),
        "<ul>\n<li>\n<p>item1</p>\n<ul>\n<li><input type=\"checkbox\" checked=\"\" disabled=\"\" /> nested</li>\n</ul>\n</li>\n</ul>\n"
    );
}
