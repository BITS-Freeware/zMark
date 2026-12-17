//! Which extension a line goes to when a leaf extension block, such as
//! a table, is open (decision 0082). Another extension's block start
//! interrupts it, as a core block start does, and the open block's own
//! continuation comes last, as a paragraph's does. cmark-gfm 0.29.0.gfm.13
//! ends a table at a footnote definition the same way.

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

fn html(src: &str, extensions: &[std::sync::Arc<dyn zmark_core::extension::Extension>]) -> String {
    let mut options = Options::new();
    for extension in extensions {
        options.extension(extension.clone());
    }
    render_with(&parse_with(src, &options), &options)
}

const FOOTNOTE_UNDER_TABLE: &str = "| a |\n| - |\n| 1 |\n[^1]: note\n\nx[^1]\n";

/// What cmarkgfm 2024.11.20 (cmark-gfm 0.29.0.gfm.13) renders with the
/// table extension and footnotes on.
const FOOTNOTE_UNDER_TABLE_HTML: &str = "<table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td>1</td>\n</tr>\n</tbody>\n</table>\n<p>x<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a></sup></p>\n<section class=\"footnotes\" data-footnotes>\n<ol>\n<li id=\"fn-1\">\n<p>note <a href=\"#fnref-1\" class=\"footnote-backref\" data-footnote-backref data-footnote-backref-idx=\"1\" aria-label=\"Back to reference 1\">↩</a></p>\n</li>\n</ol>\n</section>\n";

/// A footnote definition on the line after a table row ends the table;
/// it used to become another row, and its reference stayed text.
#[test]
fn a_footnote_definition_ends_a_table() {
    assert_eq!(
        html(
            FOOTNOTE_UNDER_TABLE,
            &[zmark_ext::tables(), zmark_ext::footnotes()]
        ),
        FOOTNOTE_UNDER_TABLE_HTML
    );
}

/// Registration order does not decide it: the table is offered the line
/// last either way.
#[test]
fn registration_order_does_not_matter() {
    assert_eq!(
        html(
            FOOTNOTE_UNDER_TABLE,
            &[zmark_ext::footnotes(), zmark_ext::tables()]
        ),
        FOOTNOTE_UNDER_TABLE_HTML
    );
}

/// A line no other block starts still continues the table, a link
/// reference definition included, as in cmark-gfm.
#[test]
fn other_lines_stay_rows() {
    let out = html(
        "| a |\n| - |\n| 1 |\n[r]: /u\nplain\n",
        &[zmark_ext::tables(), zmark_ext::footnotes()],
    );
    assert!(out.contains("<td>[r]: /u</td>"), "{out}");
    assert!(out.contains("<td>plain</td>"), "{out}");
}
