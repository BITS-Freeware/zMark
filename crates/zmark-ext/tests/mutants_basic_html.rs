//! Kill tests for `crates/zmark-core/src/basic_html.rs` renderer
//! mutants whose behavior only appears when an extension is
//! registered: an HTML filter (the `push_filtered` path) or a kind
//! hook (decision 0061).
//!
//! Each test asserts the correct behavior first; the `kills:` comment
//! names the mutants that this test catches.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::basic_html::render_with;
use zmark_core::extension::{CoreNode, Extension, Options, OverrideChildren};
use zmark_core::parser::parse_with;
use zmark_ext::tagfilter;

fn html(source: &str, options: &Options) -> String {
    render_with(&parse_with(source, options), options)
}

/// A kind hook over `kinds` that counts its offers and either declines
/// or wraps the node's children in `<x>`.
struct Hook {
    name: &'static str,
    kinds: &'static [&'static str],
    render: bool,
    offers: Arc<AtomicUsize>,
}

impl Hook {
    fn new(name: &'static str, kinds: &'static [&'static str], render: bool) -> Hook {
        Hook {
            name,
            kinds,
            render,
            offers: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl Extension for Hook {
    fn name(&self) -> &str {
        self.name
    }

    fn render_kinds(&self) -> Vec<String> {
        self.kinds.iter().map(|&kind| kind.to_owned()).collect()
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        self.offers.fetch_add(1, Ordering::Relaxed);
        if !self.render {
            return false;
        }
        out.push_str(&format!("<x k=\"{}\">", node.kind));
        while children.render_next(out) {}
        out.push_str("</x>\n");
        true
    }
}

#[test]
fn tagfilter_escapes_disallowed_tag_starts() {
    // kills: crates/zmark-core/src/basic_html.rs:116:21 (< with ==),
    // :121:28 (+ with -, + with *), :128:24 (+ with -) in push_filtered
    let mut options = Options::new();
    options.extension(tagfilter());
    let doc = parse_with("a <xmp>b</xmp>\n", &options);
    assert_eq!(
        render_with(&doc, &options),
        "<p>a &lt;xmp>b&lt;/xmp></p>\n",
        "each disallowed tag start's '<' must become &lt;, in order, once"
    );
}

#[test]
fn dangerous_link_urls_are_suppressed() {
    // kills: crates/zmark-core/src/basic_html.rs:553:9 (is_dangerous_url -> false),
    // the scheme-list || -> && mutants, the == -> != and && -> || in has_prefix,
    // and the !is_empty && !is_dangerous_url && -> || pair in inline_child
    let options = Options::new();
    assert_eq!(
        render_with(
            &parse_with("[a](javascript:alert(1))\n", &options),
            &options
        ),
        "<p><a href=\"\">a</a></p>\n",
        "a javascript: destination must leave an empty href"
    );
}

#[test]
fn safe_data_image_urls_are_kept() {
    // kills: crates/zmark-core/src/basic_html.rs:557:29: replace >= with < in is_dangerous_url
    let options = Options::new();
    assert_eq!(
        render_with(
            &parse_with("![i](data:image/png;base64,AAAA)\n", &options),
            &options
        ),
        "<p><img src=\"data:image/png;base64,AAAA\" alt=\"i\" /></p>\n",
        "the allow-listed image data schemes must keep their src"
    );
}

#[test]
fn short_and_plain_urls_render_normally() {
    // kills: crates/zmark-core/src/basic_html.rs:554:66: replace == with != in is_dangerous_url
    // and the && -> || in has_prefix (a short url must not panic).
    let options = Options::new();
    assert_eq!(
        render_with(&parse_with("[a](x)\n", &options), &options),
        "<p><a href=\"x\">a</a></p>\n"
    );
    assert_eq!(
        render_with(
            &parse_with("[a](https://example.com)\n", &options),
            &options
        ),
        "<p><a href=\"https://example.com\">a</a></p>\n"
    );
}

#[test]
fn image_alt_text_includes_code_spans() {
    // kills: crates/zmark-core/src/basic_html.rs:538:17: delete match arm Node::CodeSpan(text) in plain_text
    let options = Options::new();
    assert_eq!(
        render_with(&parse_with("![a `b` c](x)\n", &options), &options),
        "<p><img src=\"x\" alt=\"a b c\" /></p>\n",
        "the alt text must include the code span's text"
    );
}

#[test]
fn every_dangerous_scheme_is_suppressed_in_links_and_images() {
    // kills: crates/zmark-core/src/basic_html.rs:504:45 and :504:48 (the
    // image url gate in inline_child), plus any scheme-list flips in
    // is_dangerous_url. Exact renders, because escape_href percent-encodes
    // the raw url and a substring check would not see it.
    let options = Options::new();
    for (kind, template, empty) in [
        ("link", "[a]({url})\n", "<p><a href=\"\">a</a></p>\n"),
        (
            "image",
            "![i]({url})\n",
            "<p><img src=\"\" alt=\"i\" /></p>\n",
        ),
    ] {
        for url in [
            "javascript:alert(1)",
            "vbscript:run",
            "file:///etc/hosts",
            "data:text/html,hi",
        ] {
            let src = template.replace("{url}", url);
            assert_eq!(
                render_with(&parse_with(&src, &options), &options),
                empty,
                "{kind} destination {url} must be suppressed"
            );
        }
    }
    assert_eq!(
        render_with(
            &parse_with("![i](data:image/gif;base64,AA)\n", &options),
            &options
        ),
        "<p><img src=\"data:image/gif;base64,AA\" alt=\"i\" /></p>\n",
        "the allow-listed image data schemes must keep their src"
    );

    assert_eq!(
        render_with(
            &parse_with("[a](https://example.com/docs/page)\n", &options),
            &options
        ),
        "<p><a href=\"https://example.com/docs/page\">a</a></p>\n",
        "a safe url keeps its href"
    );
    // kills: crates/zmark-core/src/basic_html.rs:560:40 (&& -> ||) and
    // :560:61 (== -> !=) in is_dangerous_url: under 560:40 any data:image/
    // suffix passes the extension check, under 560:61 a non-allowed
    // extension flips the per-extension compare; both keep the svg src
    // that pristine must suppress.
    assert_eq!(
        render_with(
            &parse_with("![i](data:image/svg+xml;base64,AA)\n", &options),
            &options
        ),
        "<p><img src=\"\" alt=\"i\" /></p>\n",
        "svg image data urls are outside the allow-list and must be suppressed"
    );
}

// Survivor rationale (equivalent mutants, verified by inspection):
// - :116:21 `<` -> `<=` in push_filtered: the loop runs over an empty
//   literal on the non-extension path, so the off-by-one cannot execute.
// - :225:13 delete Node::Document arm / :247:13 delete Node::Item arm:
//   the guards above the match make these arms unreachable in the block
//   renderer (documents and items route through their own entry points).
// - :318:13 delete Node::Text arm: the catch-all `_ => {}` below it is
//   behaviorally identical for Text (block-level text renders nothing);
//   a run-6 catch was a timing flake, converged reruns miss it.
//   (caught-once flake; see TESTING.md convergence notes)

#[test]
fn every_extension_listing_a_kind_is_offered_it_once() {
    // kills: crates/zmark-core/src/basic_html.rs `!indices.contains(&index)`
    // with the `!` deleted, in kind_hooks
    let twice = Hook::new("twice", &["paragraph", "paragraph"], false);
    let offers = Arc::clone(&twice.offers);
    let mut options = Options::new();
    options.extension(Arc::new(twice));
    options.extension(Arc::new(Hook::new("second", &["paragraph"], true)));
    // The first declines, so the second renders; a kind listed twice by
    // one extension is still offered to it once.
    assert_eq!(html("a\n", &options), "<x k=\"paragraph\">a</x>\n");
    assert_eq!(offers.load(Ordering::Relaxed), 1);
}

#[test]
fn a_declined_item_keeps_its_tight_rendering() {
    // kills: crates/zmark-core/src/basic_html.rs the Node::Item arm deleted
    // in hooked_child_mode
    let mut options = Options::new();
    options.extension(Arc::new(Hook::new("items", &["item"], false)));
    assert_eq!(
        html("- a\n- b\n", &options),
        "<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n"
    );
}

/// An item an extension moved out of its list renders as a loose item
/// (the renderer's rule for an item in a block's place). A hook that
/// declines it must leave that rendering as it is, inside a tight item
/// too.
#[test]
fn a_declined_item_out_of_its_list_renders_loose() {
    // kills: crates/zmark-core/src/basic_html.rs:493:13: delete match arm Node::Item(_) in Renderer<'_>::hooked_child_mode
    let render = |options: &Options| {
        let mut document = parse_with("- a\n- b\n", options);
        let list = document.arena.children(document.root)[0];
        let items = document.arena.children(list).to_vec();
        let mut inner = document.arena.children(items[0]).to_vec();
        inner.push(items[1]);
        document.arena.set_children(items[0], inner);
        document.arena.set_children(list, vec![items[0]]);
        render_with(&document, options)
    };
    let plain = render(&Options::new());
    assert_eq!(plain, "<ul>\n<li>a\n<li>\n<p>b</p>\n</li>\n</li>\n</ul>\n");
    let mut hooked = Options::new();
    hooked.extension(Arc::new(Hook::new("items", &["item"], false)));
    assert_eq!(render(&hooked), plain);
}

/// A hook that renders items, showing the `tight` it was offered.
struct TightItems;

impl Extension for TightItems {
    fn name(&self) -> &str {
        "tight_items"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["item".to_owned()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let tight = node
            .attrs
            .iter()
            .find(|(name, _)| name == "tight")
            .map(|(_, value)| format!("{value:?}"));
        out.push_str(&format!("<li t=\"{}\">", tight.unwrap_or_default()));
        while children.render_next(out) {}
        out.push_str("</li>\n");
        true
    }
}

#[test]
fn an_item_out_of_its_list_is_offered_as_a_loose_item() {
    // kills: crates/zmark-core/src/basic_html.rs:713:46: replace && with || in Renderer<'_>::block
    let mut options = Options::new();
    options.extension(Arc::new(TightItems));
    let mut document = parse_with("- a\n- b\n", &options);
    let list = document.arena.children(document.root)[0];
    let items = document.arena.children(list).to_vec();
    let mut inner = document.arena.children(items[0]).to_vec();
    inner.push(items[1]);
    document.arena.set_children(items[0], inner);
    document.arena.set_children(list, vec![items[0]]);
    assert_eq!(
        render_with(&document, &options),
        "<ul>\n<li t=\"Bool(true)\">a\n<li t=\"Bool(false)\">\n<p>b</p>\n</li>\n</li>\n</ul>\n"
    );
}

#[test]
fn a_hooked_inline_text_extension_block_renders_its_children_inline() {
    // kills: crates/zmark-core/src/basic_html.rs the Node::Extension arm
    // deleted, and `inline || kind_is_inline_text` with `&&`, in
    // hooked_child_mode
    let mut options = Options::new();
    options.extension(zmark_ext::deflists());
    options.extension(Arc::new(Hook::new("terms", &["description_term"], true)));
    assert_eq!(
        html("Term *a*\n: details\n", &options),
        "<dl>\n<x k=\"description_term\">Term <em>a</em></x>\n<dd>details</dd>\n</dl>\n"
    );
}

#[test]
fn a_hooked_block_starts_on_its_own_line() {
    // kills: crates/zmark-core/src/basic_html.rs `tight && paragraph` with
    // `||` in offer_block_kind
    let mut options = Options::new();
    options.extension(Arc::new(Hook::new(
        "blocks",
        &["paragraph", "blockquote"],
        true,
    )));
    // A loose item's paragraph, and a tight item's quote, each start
    // after a newline; only a tight paragraph follows `<li>` directly.
    assert_eq!(
        html("- a\n\n- b\n", &options),
        "<ul>\n<li>\n<x k=\"paragraph\">a</x>\n</li>\n<li>\n<x k=\"paragraph\">b</x>\n</li>\n</ul>\n"
    );
    assert_eq!(
        html("- > q\n", &options),
        "<ul>\n<li>\n<x k=\"blockquote\">\n<x k=\"paragraph\">q</x>\n</x>\n</li>\n</ul>\n"
    );
}
