//! The raw HTML policy and the nesting limit with built-in extensions
//! registered (decision 0054).

use zmark_core::basic_html::render_with;
use zmark_core::extension::{Options, RawHtml};
use zmark_core::parser::parse_with;

fn render(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

fn with(names: &[&str]) -> Options {
    let mut options = Options::new();
    for name in names {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    options
}

#[test]
fn escape_and_omit_take_over_from_the_tag_filter() {
    let src = "<script>x</script>\n\na <style>b</style> <b>c</b>\n";
    let mut options = with(&["tagfilter"]);
    assert_eq!(
        render(src, &options),
        "&lt;script>x&lt;/script>\n<p>a &lt;style>b&lt;/style> <b>c</b></p>\n"
    );
    options.raw_html(RawHtml::Escape);
    assert_eq!(
        render(src, &options),
        "&lt;script&gt;x&lt;/script&gt;\n<p>a &lt;style&gt;b&lt;/style&gt; &lt;b&gt;c&lt;/b&gt;</p>\n"
    );
    options.raw_html(RawHtml::Omit);
    assert_eq!(
        render(src, &options),
        "<!-- raw HTML omitted -->\n<p>a <!-- raw HTML omitted -->b<!-- raw HTML omitted --> <!-- raw HTML omitted -->c<!-- raw HTML omitted --></p>\n"
    );
}

#[test]
fn raw_html_inside_extension_nodes_follows_the_policy() {
    let mut options = with(&["gfm"]);
    options.raw_html(RawHtml::Escape);
    assert_eq!(
        render("| a |\n|---|\n| <b>x</b> |\n\n~~<i>s</i>~~\n", &options),
        "<table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td>&lt;b&gt;x&lt;/b&gt;</td>\n</tr>\n</tbody>\n</table>\n<p><del>&lt;i&gt;s&lt;/i&gt;</del></p>\n"
    );
}

#[test]
fn generated_markup_is_not_raw_html() {
    let mut options = with(&["gfm", "math", "wiki_links", "highlight"]);
    options.raw_html(RawHtml::Omit);
    let html = render(
        "- [x] done\n\n==m== $x$ [[Home]] ~~s~~ www.example.com\n",
        &options,
    );
    assert!(!html.contains("raw HTML omitted"), "{html}");
}

#[test]
fn a_block_holding_extension_counts_toward_the_limit() {
    let mut options = with(&["description_lists"]);
    options.max_nesting(1);
    let html = render("Term\n: > quoted\n", &options);
    assert!(html.contains("&gt; quoted"), "{html}");
    assert!(!html.contains("<blockquote>"), "{html}");
    let mut options = with(&["description_lists"]);
    options.max_nesting(0);
    let html = render("Term\n: details\n", &options);
    assert_eq!(html, "<p>Term\n: details</p>\n");
}

#[test]
fn footnote_definitions_count_toward_the_limit() {
    let mut options = with(&["footnotes"]);
    options.max_nesting(1);
    let html = render("x[^1]\n\n[^1]: > note\n", &options);
    assert!(!html.contains("<blockquote>"), "{html}");
}
