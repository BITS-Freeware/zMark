//! The hooks an application's own syntax and markup need (decision
//! 0061): the `id_prefix` option on heading identifiers and footnotes,
//! rendering any node kind through `render_kind`, and whole inline
//! spans claimed by a trigger with `emit_node`.
//!
//! Each test extension here stands for a kind of application
//! behavior — tags, link rewriting, transclusion, a raw HTML
//! allowlist, a house footnote style — written only against the
//! public extension API, the way an adopter writes it.

use std::sync::Arc;

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    AttrValue, CoreNode, ExtNode, Extension, InlineTriggerCtx, KindDecl, OptionValue, Options,
    OverrideChildren, RawHtml, RenderedChild,
};
use zmark_core::parser::parse_with;

fn html(source: &str, options: &Options) -> String {
    let document = parse_with(source, options);
    render_with(&document, options)
}

fn attr<'a>(node: &'a CoreNode<'_>, name: &str) -> Option<&'a AttrValue> {
    node.attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

fn attr_str<'a>(node: &'a CoreNode<'_>, name: &str) -> Option<&'a str> {
    match attr(node, name) {
        Some(AttrValue::Str(text)) => Some(text),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The id prefix option.
// ---------------------------------------------------------------------------

#[test]
fn heading_ids_take_the_prefix_after_deduplication() {
    let mut options = Options::new();
    options.extension(zmark_ext::heading_identifiers());
    options
        .set_extension_option(
            "heading_identifiers",
            "id_prefix",
            OptionValue::String("user-content-".into()),
        )
        .unwrap();
    assert_eq!(
        html("# Hello\n\n# Hello\n", &options),
        "<h1 id=\"user-content-hello\">Hello</h1>\n<h1 id=\"user-content-hello-1\">Hello</h1>\n"
    );
}

#[test]
fn heading_ids_without_the_option_are_unchanged() {
    let mut options = Options::new();
    options.extension(zmark_ext::heading_identifiers());
    assert_eq!(html("# Hello\n", &options), "<h1 id=\"hello\">Hello</h1>\n");
}

#[test]
fn a_heading_id_prefix_is_escaped_as_an_attribute() {
    let mut options = Options::new();
    options.extension(zmark_ext::heading_identifiers());
    options
        .set_extension_option(
            "heading_identifiers",
            "id_prefix",
            OptionValue::String("a\"<".into()),
        )
        .unwrap();
    assert_eq!(html("# x\n", &options), "<h1 id=\"a&quot;&lt;x\">x</h1>\n");
}

#[test]
fn footnote_ids_and_hrefs_take_the_prefix() {
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    options
        .set_extension_option(
            "footnotes",
            "id_prefix",
            OptionValue::String("user-content-".into()),
        )
        .unwrap();
    let out = html("a[^1] b[^1]\n\n[^1]: note\n", &options);
    assert!(
        out.contains("<a href=\"#user-content-fn-1\" id=\"user-content-fnref-1\""),
        "{out}"
    );
    assert!(out.contains("id=\"user-content-fnref-1-2\""), "{out}");
    assert!(out.contains("<li id=\"user-content-fn-1\">"), "{out}");
    assert!(
        out.contains("<a href=\"#user-content-fnref-1\" class=\"footnote-backref\""),
        "{out}"
    );
    assert!(
        out.contains("<a href=\"#user-content-fnref-1-2\" class=\"footnote-backref\""),
        "{out}"
    );
    assert!(!out.contains("\"#fn-") && !out.contains("\"fn-"), "{out}");
}

#[test]
fn footnotes_without_the_option_are_unchanged() {
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    let out = html("a[^1]\n\n[^1]: note\n", &options);
    assert!(
        out.contains("<a href=\"#fn-1\" id=\"fnref-1\" data-footnote-ref>1</a>"),
        "{out}"
    );
    assert!(out.contains("<li id=\"fn-1\">"), "{out}");
}

// ---------------------------------------------------------------------------
// Whole inline spans claimed by a trigger.
// ---------------------------------------------------------------------------

/// `#name` tags: the trigger claims the whole tag as one node.
struct Tags;

impl Extension for Tags {
    fn name(&self) -> &str {
        "tags"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "tag".into(),
            container: false,
            inline_text: false,
            attrs: vec!["name".into()],
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"#"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let rest = ctx.rest_of_line();
        let name_len = rest[1..]
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'-')
            .count();
        if name_len == 0 {
            return;
        }
        let name = String::from_utf8_lossy(&rest[1..=name_len]).into_owned();
        ctx.emit_node(
            1 + name_len,
            "tag",
            vec![("name".into(), AttrValue::Str(name))],
        );
    }

    fn render(&self, node: &ExtNode, _children: &[RenderedChild<'_>], out: &mut String) {
        if node.kind != "tag" {
            return;
        }
        if let Some((_, AttrValue::Str(name))) = node.attrs.first() {
            out.push_str("<a class=\"tag\" href=\"/tags/");
            out.push_str(name);
            out.push_str("\">#");
            out.push_str(name);
            out.push_str("</a>");
        }
    }
}

#[test]
fn a_trigger_claims_a_whole_span_as_one_node() {
    let mut options = Options::new();
    options.extension(Arc::new(Tags));
    assert_eq!(
        html("see #todo and *#done* but # alone\n", &options),
        "<p>see <a class=\"tag\" href=\"/tags/todo\">#todo</a> and \
         <em><a class=\"tag\" href=\"/tags/done\">#done</a></em> but # alone</p>\n"
    );
}

#[test]
fn a_claimed_span_spans_its_source_bytes() {
    let mut options = Options::new();
    options.extension(Arc::new(Tags));
    let document = parse_with("a #tag b\n", &options);
    let paragraph = document.arena.children(document.root)[0];
    let tag = document.arena.children(paragraph)[1];
    let span = document.arena.span(tag);
    assert_eq!((span.start, span.end), (2, 6));
}

// ---------------------------------------------------------------------------
// Rendering any node kind.
// ---------------------------------------------------------------------------

/// Rewrites links to `.md` files to page addresses; every other link
/// declines and renders as usual.
struct MdLinks;

impl Extension for MdLinks {
    fn name(&self) -> &str {
        "md-links"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["link".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let Some(page) = attr_str(node, "destination").and_then(|url| url.strip_suffix(".md"))
        else {
            return false;
        };
        out.push_str("<a href=\"/pages/");
        out.push_str(&zmark_core::basic_html::escape_href(page));
        out.push_str("\">");
        while children.render_next(out) {}
        out.push_str("</a>");
        true
    }
}

#[test]
fn a_kind_hook_rewrites_some_links_and_declines_others() {
    let mut options = Options::new();
    options.extension(Arc::new(MdLinks));
    assert_eq!(
        html(
            "[a *b*](notes/x.md) [c](https://example.com \"t\")\n",
            &options
        ),
        "<p><a href=\"/pages/notes/x\">a <em>b</em></a> \
         <a href=\"https://example.com\" title=\"t\">c</a></p>\n"
    );
}

/// A paragraph that is a single `/Folder/Title` path renders as an
/// embed; any other paragraph declines.
struct Transclusion;

impl Extension for Transclusion {
    fn name(&self) -> &str {
        "transclusion"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["paragraph".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        if children.kinds() != ["text"] {
            return false;
        }
        let mut text = String::new();
        children.render_next(&mut text);
        let is_path =
            text.starts_with('/') && text.len() > 1 && !text.contains(char::is_whitespace);
        if !is_path {
            return false;
        }
        assert_eq!(attr(node, "tight"), Some(&AttrValue::Bool(false)));
        out.push_str("<div class=\"embed\" data-path=\"");
        out.push_str(&text);
        out.push_str("\"></div>\n");
        true
    }
}

#[test]
fn a_paragraph_hook_reads_its_content_before_deciding() {
    let mut options = Options::new();
    options.extension(Arc::new(Transclusion));
    assert_eq!(
        html(
            "/Folder/Title\n\n/Folder/Title and more\n\ntext\n/Folder/Title\n",
            &options
        ),
        "<div class=\"embed\" data-path=\"/Folder/Title\"></div>\n\
         <p>/Folder/Title and more</p>\n<p>text\n/Folder/Title</p>\n"
    );
}

/// Lets `<b>` and `</b>` through and escapes every other piece of raw
/// HTML: an allowlist the host owns.
struct Allowlist;

impl Extension for Allowlist {
    fn name(&self) -> &str {
        "allowlist"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["inline_html".into(), "html_block".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let Some(literal) = attr_str(node, "literal") else {
            return false;
        };
        if node.kind == "inline_html" && (literal == "<b>" || literal == "</b>") {
            out.push_str(literal);
        } else {
            out.push_str(&zmark_core::basic_html::escape_html(literal));
        }
        true
    }
}

#[test]
fn a_raw_html_hook_owns_the_allowlist_under_allow() {
    let mut options = Options::new();
    options.extension(Arc::new(Allowlist));
    assert_eq!(
        html("<b>x</b> <i>y</i>\n\n<script>z</script>\n", &options),
        "<p><b>x</b> &lt;i&gt;y&lt;/i&gt;</p>\n&lt;script&gt;z&lt;/script&gt;\n"
    );
}

#[test]
fn the_raw_html_policy_wins_over_a_raw_html_hook() {
    let mut options = Options::new();
    options.extension(Arc::new(Allowlist));
    options.raw_html(RawHtml::Omit);
    assert_eq!(
        html("<b>x</b>\n", &options),
        "<p><!-- raw HTML omitted -->x<!-- raw HTML omitted --></p>\n"
    );
}

/// Renders footnote references in a house style, reading the
/// attributes the built-in footnotes extension set.
struct HouseFootnotes;

impl Extension for HouseFootnotes {
    fn name(&self) -> &str {
        "house-footnotes"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["footnote_reference".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let (Some(name), Some(AttrValue::Int(ix))) = (attr_str(node, "name"), attr(node, "ix"))
        else {
            return false;
        };
        out.push_str(&format!("<sup><a href=\"#note-{name}\">{ix}</a></sup>"));
        true
    }
}

#[test]
fn a_kind_hook_renders_another_extensions_kind() {
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    options.extension(Arc::new(HouseFootnotes));
    let out = html("a[^x]\n\n[^x]: note\n", &options);
    assert!(
        out.starts_with("<p>a<sup><a href=\"#note-x\">1</a></sup></p>\n"),
        "{out}"
    );
    // The definitions still render at the end, as the built-in does.
    assert!(out.contains("<li id=\"fn-x\">"), "{out}");
}

/// Wraps lists in a classed element and leaves the items to the
/// built-in renderer.
struct ClassedLists;

impl Extension for ClassedLists {
    fn name(&self) -> &str {
        "classed-lists"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["list".into(), "heading".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        match node.kind {
            "list" => {
                let tag = if attr(node, "ordered") == Some(&AttrValue::Bool(true)) {
                    "ol"
                } else {
                    "ul"
                };
                out.push_str(&format!("<{tag} class=\"list\">\n"));
                while children.render_next(out) {}
                out.push_str(&format!("</{tag}>\n"));
                true
            }
            "heading" => {
                // A heading another extension claimed arrives with that
                // extension's attributes after its own data.
                let (Some(AttrValue::Int(level)), Some(id)) =
                    (attr(node, "level"), attr_str(node, "id"))
                else {
                    return false;
                };
                out.push_str(&format!("<h{level} id=\"{id}\" class=\"h\">"));
                while children.render_next(out) {}
                out.push_str(&format!("</h{level}>\n"));
                true
            }
            _ => false,
        }
    }
}

#[test]
fn a_list_hook_pulls_its_items_through_the_built_in_renderer() {
    let mut options = Options::new();
    options.extension(Arc::new(ClassedLists));
    assert_eq!(
        html("- a\n- b\n\n1. c\n", &options),
        "<ul class=\"list\">\n<li>a</li>\n<li>b</li>\n</ul>\n\
         <ol class=\"list\">\n<li>c</li>\n</ol>\n"
    );
}

#[test]
fn a_kind_hook_sees_a_claimed_heading_first() {
    let mut options = Options::new();
    options.extension(zmark_ext::heading_identifiers());
    options.extension(Arc::new(ClassedLists));
    assert_eq!(
        html("## A *b*\n", &options),
        "<h2 id=\"a-b\" class=\"h\">A <em>b</em></h2>\n"
    );
}

#[test]
fn kind_hooks_change_nothing_they_do_not_list() {
    let source = "# T\n\n> q\n\n- a\n\n```\nc\n```\n\n<div>h</div>\n\n[l](u) `s`\n";
    let mut plain = Options::new();
    plain.extension(zmark_ext::heading_identifiers());
    let mut hooked = Options::new();
    hooked.extension(zmark_ext::heading_identifiers());
    hooked.extension(Arc::new(MdLinks));
    hooked.extension(Arc::new(Transclusion));
    assert_eq!(html(source, &plain), html(source, &hooked));
}

/// Numbers code spans in document order, the way endnotes or a house
/// footnote style count: a node rendered twice would count twice.
#[derive(Default)]
struct Numbered {
    count: std::sync::Mutex<usize>,
}

impl Extension for Numbered {
    fn name(&self) -> &str {
        "numbered"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["code_span".into()]
    }

    fn begin_render(&self) {
        *self.count.lock().unwrap() = 0;
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let mut count = self.count.lock().unwrap();
        *count += 1;
        out.push_str(&format!(
            "<code data-n=\"{count}\">{}</code>",
            attr_str(node, "literal").unwrap_or_default()
        ));
        true
    }
}

/// Pulls every child of the containers it lists, then declines, as a
/// hook that inspects content before deciding does.
struct Inspector;

impl Extension for Inspector {
    fn name(&self) -> &str {
        "inspector"
    }

    fn render_kinds(&self) -> Vec<String> {
        [
            "paragraph",
            "blockquote",
            "list",
            "item",
            "emphasis",
            "link",
        ]
        .map(String::from)
        .to_vec()
    }

    fn render_kind(
        &self,
        _node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        _out: &mut String,
    ) -> bool {
        let mut scratch = String::new();
        while children.render_next(&mut scratch) {}
        false
    }
}

#[test]
fn a_declining_hook_does_not_render_its_children_twice() {
    let source = "a `x` *b `y`* [l `z`](u)\n\n> q `w`\n>\n> - i `v`\n> - j\n\n\
                  1. loose `u`\n\n2. two\n\n   para `t`\n";
    let mut counted = Options::new();
    counted.extension(Arc::new(Numbered::default()));
    let mut inspected = Options::new();
    inspected.extension(Arc::new(Inspector));
    inspected.extension(Arc::new(Inspector2));
    inspected.extension(Arc::new(Numbered::default()));
    let expected = html(source, &counted);
    assert!(expected.contains("data-n=\"7\">t<"), "{expected}");
    assert_eq!(html(source, &inspected), expected);
}

/// A second hook for the same kinds that pulls the children again:
/// the second pull reuses the first rendering.
struct Inspector2;

impl Extension for Inspector2 {
    fn name(&self) -> &str {
        "inspector-2"
    }

    fn render_kinds(&self) -> Vec<String> {
        Inspector.render_kinds()
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        Inspector.render_kind(node, children, out)
    }
}

/// Wraps images in a figure with the alt text as its caption; links
/// decline.
struct Figures;

impl Extension for Figures {
    fn name(&self) -> &str {
        "figures"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["link".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        if attr(node, "image") != Some(&AttrValue::Bool(true)) {
            return false;
        }
        let alt = zmark_core::basic_html::escape_html(attr_str(node, "alt").unwrap_or_default());
        out.push_str(&format!(
            "<figure><img src=\"{}\" alt=\"{alt}\" /><figcaption>{alt}</figcaption></figure>",
            zmark_core::basic_html::escape_href(attr_str(node, "destination").unwrap_or_default())
        ));
        true
    }
}

#[test]
fn a_link_hook_tells_images_from_links() {
    let mut options = Options::new();
    options.extension(Arc::new(Figures));
    assert_eq!(
        html("![a *cat*](c.png) [l](u)\n", &options),
        "<p><figure><img src=\"c.png\" alt=\"a cat\" /><figcaption>a cat</figcaption></figure> \
         <a href=\"u\">l</a></p>\n"
    );
}

// ---------------------------------------------------------------------------
// Children first: hooked nodes nest without growing the call stack.
// ---------------------------------------------------------------------------

/// Renders every block quote as an `aside`, pulling its children.
struct Asides;

impl Extension for Asides {
    fn name(&self) -> &str {
        "asides"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["blockquote".into()]
    }

    fn render_kind(
        &self,
        _node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        out.push_str("<aside>\n");
        while children.render_next(out) {}
        out.push_str("</aside>\n");
        true
    }
}

/// Runs `work` on a thread with a small stack, so a walk that recursed
/// once per level would overflow it at the depths these tests use.
fn on_small_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(work)
        .expect("spawn the test thread")
        .join()
        .expect("the walk completes")
}

/// A hook pulled its children through a nested render, so each hooked
/// level of nesting took a level of the call stack, and 50,000 nested
/// quotes with a block quote hook overflowed it. The children now
/// render through the work stack before the node is offered.
#[test]
fn hooked_nodes_nest_without_recursion() {
    let out = on_small_stack(|| {
        let mut options = Options::new();
        options.extension(Arc::new(Asides));
        html(&format!("{}a\n", "> ".repeat(50_000)), &options)
    });
    assert_eq!(out.matches("<aside>").count(), 50_000);
    assert!(out.contains("<aside>\n<p>a</p>\n</aside>"));
}

/// Claimed items render through their extension's override, which
/// pulled children the same nested way: task list items nested 1,000
/// deep overflowed a small stack.
#[test]
fn claimed_items_nest_without_recursion() {
    let out = on_small_stack(|| {
        let mut options = Options::new();
        for extension in zmark_ext::by_name("gfm").expect("a built-in name") {
            options.extension(extension);
        }
        let source: String = (0..1_000)
            .map(|depth| format!("{}- [ ] a\n", "  ".repeat(depth)))
            .collect();
        html(&source, &options)
    });
    assert_eq!(out.matches("type=\"checkbox\"").count(), 1_000);
}

/// Numbers block quotes in the order its hook sees them.
#[derive(Default)]
struct NumberedQuotes {
    count: std::sync::Mutex<usize>,
}

impl Extension for NumberedQuotes {
    fn name(&self) -> &str {
        "numbered-quotes"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["blockquote".into()]
    }

    fn begin_render(&self) {
        *self.count.lock().unwrap() = 0;
    }

    fn render_kind(
        &self,
        _node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let n = {
            let mut count = self.count.lock().unwrap();
            *count += 1;
            *count
        };
        out.push_str(&format!("<blockquote data-n=\"{n}\">\n"));
        while children.render_next(out) {}
        out.push_str("</blockquote>\n");
        true
    }
}

/// Children first sets the order hooks see nodes in: a hooked node's
/// descendants are offered before it, so a quote inside a quote is
/// numbered first. Quotes that do not nest still come in document
/// order.
#[test]
fn a_hooked_nodes_children_are_offered_before_it() {
    let mut options = Options::new();
    options.extension(Arc::new(NumberedQuotes::default()));
    assert_eq!(
        html(
            "> > a

> b
",
            &options
        ),
        "<blockquote data-n=\"2\">\n<blockquote data-n=\"1\">\n<p>a</p>\n</blockquote>\n</blockquote>\n\
         <blockquote data-n=\"3\">\n<p>b</p>\n</blockquote>\n"
    );
}
