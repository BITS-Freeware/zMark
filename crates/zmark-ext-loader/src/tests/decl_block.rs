//! Tests for the declarative block tier: `[[block_container]]`,
//! `[[replace]]` and `[[attribute_list]]` semantics, end to end through
//! the core parser and renderer.

use std::collections::BTreeMap;

use zmark_core::arena::NodeId;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{AttrValue, Options};
use zmark_core::parser::{Document, parse_with};
use zmark_ext_loader::compile::compile;
use zmark_ext_loader::types::{
    AttributeList, Behavior, BlockContainer, Extension as ManifestExtension, InlineSpan, KindEntry,
    Manifest, Replace,
};

/// A manifest's entry names, as the tests address them.
const NOTE: &str = "note_container";
const WARN: &str = "warn_container";
const QUOTE: &str = "quote_container";

/// One declared kind.
fn kind(name: &str, container: bool, inline_text: bool) -> KindEntry {
    KindEntry {
        kind: name.to_owned(),
        container,
        inline_text,
        attrs: Vec::new(),
    }
}

/// A `[[block_container]]` entry with the given kind, marker, name,
/// info template and EOF rule.
fn container(
    entry_kind: &str,
    marker: &str,
    name: &str,
    info_html: &str,
    unclosed_ok: bool,
) -> BlockContainer {
    let html = match entry_kind {
        NOTE => "<div class=\"note\">{children}</div>",
        WARN => "<aside class=\"warn\">{children}</aside>",
        _ => "<blockquote class=\"quote\">{info}{children}</blockquote>",
    };
    BlockContainer {
        kind: entry_kind.to_owned(),
        marker: marker.to_owned(),
        name: name.to_owned(),
        info_html: info_html.to_owned(),
        html: html.to_owned(),
        unclosed_ok,
    }
}

/// The default `:::note` entry.
fn note() -> BlockContainer {
    container(NOTE, ":::", "note", "", true)
}

/// A `[[replace]]` entry.
fn replace(from: &str, to: &str, once: bool) -> Replace {
    Replace {
        from: from.to_owned(),
        to: to.to_owned(),
        once,
    }
}

/// The `{:…}` attribute-list entry.
fn attr_list() -> AttributeList {
    AttributeList {
        kind: "attr_target".to_owned(),
        prefix: "{:".to_owned(),
        suffix: "}".to_owned(),
    }
}

/// The `==…==` inline span entry, for the inline attribute list.
fn highlight() -> InlineSpan {
    InlineSpan {
        kind: "hl".to_owned(),
        open: "==".to_owned(),
        close: "==".to_owned(),
        html: "<mark>{children}</mark>".to_owned(),
        can_open: true,
        can_close: true,
        multiline: true,
        math: false,
    }
}

/// A manifest with the given behavior entries over the test kinds.
fn manifest(behavior: Vec<Behavior>) -> Manifest {
    manifest_named("test", behavior)
}

/// A named manifest with the given behavior entries over the test kinds.
fn manifest_named(name: &str, behavior: Vec<Behavior>) -> Manifest {
    Manifest {
        extension: ManifestExtension {
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
            format: "1.0".to_owned(),
            description: String::new(),
            license: "MIT".to_owned(),
            homepage: None,
            hooks: Vec::new(),
            after: Vec::new(),
            conflicts: Vec::new(),
        },
        kinds: vec![
            kind(NOTE, true, false),
            kind(WARN, true, false),
            kind(QUOTE, true, false),
            kind("attr_target", false, false),
            kind("hl", false, true),
        ],
        options: BTreeMap::new(),
        behavior,
        wasm: None,
        host: false,
    }
}

/// Parses and renders `src` under the manifest.
fn html(src: &str, manifest: &Manifest) -> String {
    let mut options = Options::new();
    options.extension(compile(manifest.clone()));
    let document = parse_with(src, &options);
    render_with(&document, &options)
}

/// Parses `src` under the manifest, for tree-level assertions.
fn parsed<'a>(src: &'a str, manifest: &Manifest) -> Document<'a> {
    let mut options = Options::new();
    options.extension(compile(manifest.clone()));
    parse_with(src, &options)
}

/// Renders a document already parsed under `manifest`.
fn rendered(document: &Document<'_>, manifest: &Manifest) -> String {
    let mut options = Options::new();
    options.extension(compile(manifest.clone()));
    render_with(document, &options)
}

/// The first extension node of `kind` in the document.
fn find_extension<'a>(document: &Document<'a>, kind: &str) -> Option<NodeId> {
    let mut work = vec![document.root];
    while let Some(id) = work.pop() {
        if let zmark_core::node::Node::Extension(ext) = document.arena.kind(id) {
            if ext.kind == kind {
                return Some(id);
            }
        }
        work.extend(document.arena.children(id).iter().copied());
    }
    None
}

/// The string value of `name` on `id`, from the node or the arena.
fn attr<'a>(document: &'a Document<'_>, id: NodeId, name: &str) -> Option<&'a str> {
    match document.arena.kind(id) {
        zmark_core::node::Node::Extension(ext) => ext
            .attrs
            .iter()
            .find(|(attr_name, _)| attr_name == name)
            .and_then(|(_, value)| match value {
                AttrValue::Str(text) => Some(text.as_str()),
                _ => None,
            }),
        _ => match document.arena.attr(id, name) {
            Some(AttrValue::Str(text)) => Some(text.as_str()),
            _ => None,
        },
    }
}

/// The default block container manifest: `:::note`, `===warn` and the
/// info-carrying `+++quote`.
fn block_manifest() -> Manifest {
    manifest(vec![
        Behavior::BlockContainer(note()),
        Behavior::BlockContainer(container(WARN, "===", "warn", "", true)),
        Behavior::BlockContainer(container(
            QUOTE,
            "+++",
            "quote",
            "<span class=\"info\">{info}</span>",
            true,
        )),
    ])
}

#[test]
fn container_round_trip() {
    let out = html(":::note\nhello\n\nworld\n:::\n", &block_manifest());
    assert_eq!(
        out,
        "<div class=\"note\"><p>hello</p>\n<p>world</p>\n</div>"
    );
}

#[test]
fn close_fence_is_consumed() {
    let out = html(":::note\nhi\n:::\n\nafter\n", &block_manifest());
    assert_eq!(out, "<div class=\"note\"><p>hi</p>\n</div>\n<p>after</p>\n");
    assert!(!out.contains(":::"));
}

#[test]
fn nested_same_name_containers() {
    let out = html(
        ":::note\nouter\n:::note\ninner\n:::\nafter inner\n:::\ntrailing\n",
        &block_manifest(),
    );
    assert_eq!(
        out,
        "<div class=\"note\"><p>outer</p>\n<div class=\"note\"><p>inner</p>\n</div><p>after inner</p>\n</div>\n<p>trailing</p>\n"
    );
}

#[test]
fn shorter_run_does_not_close() {
    let out = html(":::note\nhi\n::\nstill in\n:::\n", &block_manifest());
    assert_eq!(out, "<div class=\"note\"><p>hi\n::\nstill in</p>\n</div>");
}

#[test]
fn longer_run_does_not_close() {
    let out = html(":::note\nhi\n::::\nstill in\n:::\n", &block_manifest());
    assert_eq!(out, "<div class=\"note\"><p>hi\n::::\nstill in</p>\n</div>");
}

#[test]
fn three_space_indent_opens_and_closes() {
    let out = html("   :::note\nhi\n   :::\nafter\n", &block_manifest());
    assert_eq!(out, "<div class=\"note\"><p>hi</p>\n</div>\n<p>after</p>\n");
}

#[test]
fn four_space_indent_does_not_open() {
    let out = html("    :::note\nplain\n", &block_manifest());
    assert_eq!(out, "<pre><code>:::note\n</code></pre>\n<p>plain</p>\n");
}

#[test]
fn marker_interrupts_paragraph() {
    let out = html("text\n:::note\nmore\n:::\n", &block_manifest());
    assert_eq!(out, "<p>text</p>\n<div class=\"note\"><p>more</p>\n</div>");
}

#[test]
fn lazy_line_joins_paragraph_inside_container() {
    let out = html("> :::note\n> text\nlazy\n", &block_manifest());
    assert_eq!(
        out,
        "<blockquote>\n<div class=\"note\"><p>text\nlazy</p>\n</div>\n</blockquote>\n"
    );
}

#[test]
fn eof_closes_unclosed_container() {
    let out = html(":::note\nhi\n", &block_manifest());
    assert_eq!(out, "<div class=\"note\"><p>hi</p>\n</div>");
}

#[test]
fn eof_without_unclosed_ok_records_problem() {
    let strict = manifest(vec![Behavior::BlockContainer(container(
        NOTE, ":::", "note", "", false,
    ))]);
    let document = parsed(":::note\nhi\n", &strict);
    let id = find_extension(&document, NOTE).expect("the container opens");
    assert_eq!(
        attr(&document, id, "parse_problem"),
        Some("unclosed block container")
    );
    // The span reaches back to the open fence line.
    assert_eq!(document.arena.span(id).start, 0);
    assert_eq!(
        rendered(&document, &strict),
        "<div class=\"note\"><p>hi</p>\n</div>"
    );
}

#[test]
fn closed_by_fence_records_no_problem() {
    let strict = manifest(vec![Behavior::BlockContainer(container(
        NOTE, ":::", "note", "", false,
    ))]);
    let document = parsed(":::note\nhi\n:::\n", &strict);
    let id = find_extension(&document, NOTE).expect("the container opens");
    assert!(attr(&document, id, "parse_problem").is_none());
}

#[test]
fn info_string_is_rendered() {
    let out = html("+++quote See *this*\nbody\n+++\n", &block_manifest());
    assert_eq!(
        out,
        "<blockquote class=\"quote\"><span class=\"info\">See <em>this</em></span><p>body</p>\n</blockquote>"
    );
}

#[test]
fn spaces_and_tabs_may_surround_the_name_and_the_info() {
    let expected = html("+++quote See `this`\nbody\n+++\n", &block_manifest());
    for open in ["+++ quote", "+++\t quote", "+++  \tquote"] {
        for info in [" See `this`", "\t See `this` \t", " \tSee `this`\t "] {
            let source = format!("{open}{info}\nbody\n+++\n");
            assert_eq!(html(&source, &block_manifest()), expected, "{source:?}");
        }
    }
}

/// A fence after a quote's paragraph starts a container, not a lazy
/// line of the paragraph.
#[test]
fn a_fence_ends_the_paragraph_of_a_quote_before_it() {
    let document = parsed("> a\n+++quote b\nc\n+++\n", &block_manifest());
    let id = find_extension(&document, QUOTE).expect("the container opens");
    assert_eq!(document.arena.parent(id), Some(document.root));
    assert_eq!(attr(&document, id, "info"), Some("b"));
    assert!(rendered(&document, &block_manifest()).contains("<span class=\"info\">b</span>"));
}

#[test]
fn info_without_template_is_ignored() {
    let out = html(":::note custom info\nhi\n:::\n", &block_manifest());
    assert_eq!(out, "<div class=\"note\"><p>hi</p>\n</div>");
}

#[test]
fn empty_info_leaves_empty_info_slot() {
    let out = html("+++quote\nbody\n+++\n", &block_manifest());
    assert_eq!(
        out,
        "<blockquote class=\"quote\"><p>body</p>\n</blockquote>"
    );
}

#[test]
fn entries_dispatch_in_declaration_order() {
    let out = html(":::note\na\n:::\n\n===warn\nb\n===\n", &block_manifest());
    assert_eq!(
        out,
        "<div class=\"note\"><p>a</p>\n</div>\n<aside class=\"warn\"><p>b</p>\n</aside>"
    );
}

#[test]
fn close_fence_may_trail_spaces() {
    let out = html(":::note\nhi\n:::   \n", &block_manifest());
    assert_eq!(out, "<div class=\"note\"><p>hi</p>\n</div>");
}

#[test]
fn bare_close_fence_stays_text() {
    let out = html(":::\n", &block_manifest());
    assert_eq!(out, "<p>:::</p>\n");
}

#[test]
fn marker_mid_line_stays_text() {
    let out = html("see :::note here\n", &block_manifest());
    assert_eq!(out, "<p>see :::note here</p>\n");
}

#[test]
fn lists_open_inside_container() {
    let out = html(":::note\n- a\n- b\n:::\n", &block_manifest());
    assert_eq!(
        out,
        "<div class=\"note\"><ul>\n<li>a</li>\n<li>b</li>\n</ul>\n</div>"
    );
}

/// The replacement manifest: the given `[[replace]]` entries.
fn replace_manifest(entries: Vec<Replace>) -> Manifest {
    manifest(entries.into_iter().map(Behavior::Replace).collect())
}

#[test]
fn replace_applies_to_every_occurrence_without_once() {
    let out = html(
        "a (c) b (c)\n",
        &replace_manifest(vec![replace("(c)", "©", false)]),
    );
    assert_eq!(out, "<p>a © b ©</p>\n");
}

#[test]
fn replace_once_limits_to_one_per_node() {
    let out = html(
        "a (c) b (c)\n",
        &replace_manifest(vec![replace("(c)", "©", true)]),
    );
    assert_eq!(out, "<p>a © b (c)</p>\n");
}

#[test]
fn replaces_chain_in_declaration_order() {
    let out = html(
        "ab ab\n",
        &replace_manifest(vec![replace("ab", "X", false), replace("X", "Y", false)]),
    );
    assert_eq!(out, "<p>Y Y</p>\n");
}

#[test]
fn replace_skips_code_spans() {
    let out = html("`a` a\n", &replace_manifest(vec![replace("a", "b", false)]));
    assert_eq!(out, "<p><code>a</code> b</p>\n");
}

#[test]
fn replace_skips_code_blocks() {
    let out = html(
        "```\na\n```\n\na\n",
        &replace_manifest(vec![replace("a", "b", false)]),
    );
    assert_eq!(out, "<pre><code>a\n</code></pre>\n<p>b</p>\n");
}

#[test]
fn replace_skips_raw_html_tags() {
    let out = html(
        "<div>a</div>\n\nq <span data-x=\"a\">a</span>\n",
        &replace_manifest(vec![replace("a", "b", false)]),
    );
    // The block's raw text and the inline tags keep their `a`; the
    // text between the inline tags is ordinary text and does not.
    assert_eq!(out, "<div>a</div>\n<p>q <span data-x=\"a\">b</span></p>\n");
}

#[test]
fn replace_never_crosses_a_node_boundary() {
    let out = html("x*b*\n", &replace_manifest(vec![replace("xb", "y", false)]));
    assert_eq!(out, "<p>x<em>b</em></p>\n");
}

/// The attribute-list manifest: the list rule plus a container and a
/// span to attach to.
fn attr_manifest() -> Manifest {
    manifest(vec![
        Behavior::BlockContainer(note()),
        Behavior::AttributeList(attr_list()),
        Behavior::InlineSpan(highlight()),
    ])
}

#[test]
fn attribute_list_attaches_to_preceding_paragraph() {
    let manifest = attr_manifest();
    let document = parsed("hello\n\n{: #intro .note k=v}\n", &manifest);
    let id = document.arena.children(document.root)[0];
    assert_eq!(document.arena.attrs(id).len(), 3);
    assert_eq!(attr(&document, id, "id"), Some("intro"));
    assert_eq!(attr(&document, id, "class"), Some("note"));
    assert_eq!(attr(&document, id, "k"), Some("v"));
    assert_eq!(rendered(&document, &manifest), "<p>hello</p>\n");
}

#[test]
fn attribute_list_final_line_attaches_to_paragraph() {
    let manifest = attr_manifest();
    let document = parsed("hello\n{: .note}\n", &manifest);
    let id = document.arena.children(document.root)[0];
    assert_eq!(attr(&document, id, "class"), Some("note"));
    assert_eq!(rendered(&document, &manifest), "<p>hello</p>\n");
}

#[test]
fn second_list_appends_class() {
    let document = parsed("hello\n\n{: .a}\n\n{: .b}\n", &attr_manifest());
    let id = document.arena.children(document.root)[0];
    assert_eq!(attr(&document, id, "class"), Some("a b"));
}

#[test]
fn malformed_list_stays_text() {
    let out = html("{: .}\n", &attr_manifest());
    assert_eq!(out, "<p>{: .}</p>\n");
}

#[test]
fn bare_key_and_quoted_value() {
    let document = parsed("hello\n\n{: title=\"a &amp; b\" draft}\n", &attr_manifest());
    let id = document.arena.children(document.root)[0];
    assert_eq!(attr(&document, id, "title"), Some("a & b"));
    assert_eq!(attr(&document, id, "draft"), Some(""));
}

/// The inline parse has decoded a value's character references, once,
/// as anywhere in a text; a quotation mark written as one does not end
/// the value it is in.
#[test]
fn references_in_a_value_are_decoded_once() {
    let manifest = attr_manifest();
    for (written, value) in [
        ("\"a &amp; b\"", "a & b"),
        ("\"a &amp;amp; b\"", "a &amp; b"),
        ("\"&amp;lt;&amp;#65;\"", "&lt;&#65;"),
        ("\"\\&amp;\"", "&amp;"),
        ("\"&#x2F;&#65;&copy;\"", "/A\u{a9}"),
        ("\"a &quot;b&#34; &#x22;c\"", "a \"b\" \"c"),
        ("&quot;a&quot;", "\"a\""),
        ("&;&#;&#x;", "&;&#;&#x;"),
    ] {
        let list = format!("{{: k={written} .c}}");
        let source = format!("hello\n\n{list}\n");
        let document = parsed(&source, &manifest);
        let block = document.arena.children(document.root)[0];
        assert_eq!(attr(&document, block, "k"), Some(value), "{list}");
        assert_eq!(attr(&document, block, "class"), Some("c"), "{list}");
        let source = format!("a ==b=={list} d\n");
        let document = parsed(&source, &manifest);
        let span = find_extension(&document, "hl").expect("the span opens");
        assert_eq!(attr(&document, span, "k"), Some(value), "{list}");
        assert_eq!(attr(&document, span, "class"), Some("c"), "{list}");
    }
}

#[test]
fn over_the_entry_cap_stays_text() {
    let items: Vec<String> = (0..33)
        .map(|n| {
            format!(
                "k-{}{}",
                (b'a' + (n / 26) as u8) as char,
                (b'a' + (n % 26) as u8) as char
            )
        })
        .collect();
    let list = format!("{{: {}}}", items.join(" "));
    let out = html(&list, &attr_manifest());
    assert_eq!(out, format!("<p>{list}</p>\n"));
}

#[test]
fn attribute_list_attaches_to_container_node() {
    let manifest = attr_manifest();
    let document = parsed(":::note\nx\n:::\n\n{: #special .big}\n", &manifest);
    let id = find_extension(&document, NOTE).expect("the container opens");
    assert_eq!(attr(&document, id, "id"), Some("special"));
    assert_eq!(attr(&document, id, "class"), Some("big"));
    assert_eq!(
        rendered(&document, &manifest),
        "<div class=\"note\"><p>x</p>\n</div>"
    );
    // The attributes the node already has stay.
    let manifest = manifest_of_quote_and_lists();
    let document = parsed("+++quote a\nx\n+++\n\n{: .big}\n", &manifest);
    let id = find_extension(&document, QUOTE).expect("the container opens");
    assert!(attr(&document, id, "info").is_some());
    assert_eq!(attr(&document, id, "class"), Some("big"));
}

/// A container with an info line, and attribute lists.
fn manifest_of_quote_and_lists() -> Manifest {
    let quote = container(QUOTE, "+++", "quote", "<i>{info}</i>", true);
    manifest(vec![
        Behavior::BlockContainer(quote),
        Behavior::AttributeList(attr_list()),
    ])
}

#[test]
fn attribute_list_attaches_to_inline_span() {
    let manifest = attr_manifest();
    // The text the list took whole leaves no node behind.
    let alone = parsed("==b=={:.c}\nd\n", &manifest);
    assert_eq!(
        zmark_core::debug::print(&alone.arena, alone.root),
        "Document [0, 13]
  Paragraph [0, 12]
    Extension(hl) [0, 5]
      Text(\"b\") [2, 3]
    SoftBreak [10, 11]
    Text(\"d\") [11, 12]
"
    );
    let document = parsed("a ==b=={:.c} d\n", &manifest);
    let id = find_extension(&document, "hl").expect("the span opens");
    assert_eq!(attr(&document, id, "class"), Some("c"));
    assert_eq!(
        rendered(&document, &manifest),
        "<p>a <mark>b</mark> d</p>\n"
    );
}

#[test]
fn list_without_target_stays_text() {
    let out = html("{: .x}\n", &attr_manifest());
    assert_eq!(out, "<p>{: .x}</p>\n");
}

/// Lists keep to their order: each spent line adds to the block before
/// it, a list line inside a paragraph to that paragraph, and one with
/// nothing before it stays text.
#[test]
fn lists_attach_in_order() {
    let manifest = attr_manifest();
    let source = "{: .z}\n\na\n{: .b #i}\n\n{: .c #j k=1}\n\n{: .d k=2}\n\n> {: .e}\n\n{: .f}\n";
    let document = parsed(source, &manifest);
    let blocks = document.arena.children(document.root);
    assert_eq!(blocks.len(), 3, "the spent lines are gone");
    assert_eq!(attr(&document, blocks[0], "class"), None);
    assert_eq!(attr(&document, blocks[1], "class"), Some("b c d"));
    assert_eq!(attr(&document, blocks[1], "id"), Some("j"));
    assert_eq!(attr(&document, blocks[1], "k"), Some("2"));
    assert_eq!(attr(&document, blocks[2], "class"), Some("f"));
    assert_eq!(
        rendered(&document, &manifest),
        "<p>{: .z}</p>\n<p>a</p>\n<blockquote>\n<p>{: .e}</p>\n</blockquote>\n"
    );
}

/// Several spans in one paragraph, one inside another, each take their
/// own list and leave the text after it.
#[test]
fn lists_attach_to_each_span() {
    let manifest = attr_manifest();
    let document = parsed("==a=={:.b} ==c=={:.d}x *==e=={: k=1 .f}*\n", &manifest);
    let mut classes = Vec::new();
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        if matches!(
            document.arena.kind(id),
            zmark_core::node::Node::Extension(_)
        ) {
            classes.push(attr(&document, id, "class"));
        }
        stack.extend(document.arena.children(id).iter().rev());
    }
    assert_eq!(classes, [Some("b"), None, Some("f")]);
    assert_eq!(
        rendered(&document, &manifest),
        "<p><mark>a</mark> <mark>c</mark>{:.d}x <em><mark>e</mark></em></p>\n"
    );
}

/// Many lists, in one container, on one block or in one paragraph, take
/// time in proportion to their number: ten times the input takes far less
/// than the hundred times a pass that searched the siblings for each
/// would (decision 0094).
#[test]
fn many_attribute_lists_scale_linearly() {
    let manifest = attr_manifest();
    /// Builds a family's input at a size.
    type Build = fn(usize) -> String;
    let families: [(&str, Build); 4] = [
        ("a list for each paragraph", |n| "a\n\n{: .b}\n\n".repeat(n)),
        ("classes on one block", |n| {
            format!("a\n\n{}", "{: .b}\n\n".repeat(n))
        }),
        ("attributes on one block", |n| {
            let name = |mut at: usize| {
                let mut name = String::new();
                for _ in 0..5 {
                    name.push(char::from(b'a' + (at % 26) as u8));
                    at /= 26;
                }
                name
            };
            let lists: String = (0..n)
                .map(|at| format!("{{: {}=1}}\n\n", name(at)))
                .collect();
            format!("a\n\n{lists}")
        }),
        ("a list for each span", |n| "==a=={:.b} ".repeat(n)),
    ];
    for (name, build) in families {
        let (small, big) = (build(1_000), build(10_000));
        let work = |source: &str| drop(html(source, &manifest));
        zmark_testing::assert_linear(name, || work(&small), || work(&big));
    }
}

#[test]
fn attribute_list_cannot_overwrite_internal_info_or_parse_problem() {
    let manifest = manifest(vec![
        Behavior::BlockContainer(BlockContainer {
            kind: NOTE.to_owned(),
            marker: ":::".to_owned(),
            name: "box".to_owned(),
            info_html: "<p class=\"title\">{info}</p>".to_owned(),
            html: "<div class=\"box\">{info}{children}</div>".to_owned(),
            unclosed_ok: true,
        }),
        Behavior::AttributeList(attr_list()),
    ]);
    let mut options = Options::safe();
    options.extension(compile(manifest));
    let src = "::: box\nbody\n:::\n{: info=\"&lt;script&gt;alert(1)&lt;/script&gt;\" parse_problem=\"fake\"}\n";
    let document = parse_with(src, &options);
    let id = find_extension(&document, NOTE).expect("container opens");
    assert!(
        attr(&document, id, "parse_problem").is_none(),
        "attribute list must not set internal parse_problem"
    );
    let out = render_with(&document, &options);
    assert!(
        !out.contains("<script>"),
        "attribute list must not inject raw HTML via info: {out}"
    );
}

#[test]
fn info_html_from_parsed_manifest_substitutes_info_and_respects_render_options() {
    let toml = r#"[extension]
name = "callout"
version = "1.0.0"
format = "1.0"
description = "callout with info"
license = "MIT"

[[kinds]]
kind = "box"
container = true
inline_text = false
attrs = []

[[block_container]]
kind = "box"
marker = ":::"
name = "box"
info_html = '<p class="title">{info}</p>'
html = '<div class="box">{info}{children}</div>'
"#;
    let parsed_manifest = crate::manifest::parse(toml).expect("valid manifest");
    let ext = compile(parsed_manifest);

    // 1. Validated `{info}` slot renders inline Markdown, not literal `{info}`.
    let mut plain = Options::new();
    plain.extension(ext.clone());
    let doc = parse_with("::: box See *this*\nbody\n:::\n", &plain);
    let out = render_with(&doc, &plain);
    assert_eq!(
        out,
        "<div class=\"box\"><p class=\"title\">See <em>this</em></p><p>body</p>\n</div>"
    );

    // 2. Parse with Allow, render with safe (Omit): raw HTML in info is omitted.
    let doc_xss = parse_with("::: box <script>alert(1)</script>\nbody\n:::\n", &plain);
    let mut safe = Options::safe();
    safe.extension(ext.clone());
    let safe_out = render_with(&doc_xss, &safe);
    assert!(
        !safe_out.contains("<script>"),
        "render with Options::safe() must omit raw HTML in info: {safe_out}"
    );
    assert!(
        safe_out.contains("<!-- raw HTML omitted -->"),
        "expected omitted marker: {safe_out}"
    );

    // 3. Render with RawHtml::Escape: raw HTML in info is escaped.
    let mut esc = Options::new();
    esc.raw_html(zmark_core::extension::RawHtml::Escape);
    esc.extension(ext.clone());
    let esc_out = render_with(&doc_xss, &esc);
    assert!(
        !esc_out.contains("<script>"),
        "render with Escape must not emit raw script tag: {esc_out}"
    );
    assert!(
        esc_out.contains("&lt;script&gt;"),
        "expected escaped script tag: {esc_out}"
    );

    // 4. Render with an HTML filter denying `script`: filters info HTML too.
    let filter_toml = r#"[extension]
name = "no-script"
version = "1.0.0"
format = "1.0"
description = "filter"
license = "MIT"

[[html_filter]]
deny = ["script"]
"#;
    let filter_ext = compile(crate::manifest::parse(filter_toml).expect("filter manifest"));
    let mut filtered = Options::new();
    filtered.extension(ext.clone());
    filtered.extension(filter_ext);
    let filtered_out = render_with(&doc_xss, &filtered);
    assert!(
        !filtered_out.contains("<script>"),
        "active html_filter must filter info HTML: {filtered_out}"
    );

    // 5. Active max_nesting applies to info parsing.
    let mut shallow = Options::new();
    shallow.max_nesting(1);
    shallow.extension(ext);
    let nested_doc = parse_with("::: box > > deep\nbody\n:::\n", &shallow);
    let nested_out = render_with(&nested_doc, &shallow);
    assert_eq!(
        nested_out.matches("<blockquote>").count(),
        1,
        "max_nesting must bound info block nesting: {nested_out}"
    );
}

#[test]
fn info_html_filter_preserves_allowed_tags_before_denied_tag() {
    let callout_toml = r#"[extension]
name = "callout"
version = "1.0.0"
format = "1.0"
description = "callout with info"
license = "MIT"

[[kinds]]
kind = "box"
container = true
inline_text = false
attrs = []

[[block_container]]
kind = "box"
marker = ":::"
name = "box"
info_html = '<p class="title">{info}</p>'
html = '<div class="box">{info}{children}</div>'
"#;
    let filter_toml = r#"[extension]
name = "no-script"
version = "1.0.0"
format = "1.0"
description = "filter"
license = "MIT"

[[html_filter]]
deny = ["script"]
"#;
    let callout = compile(crate::manifest::parse(callout_toml).expect("callout manifest"));
    let filter = compile(crate::manifest::parse(filter_toml).expect("filter manifest"));

    let mut allow_filtered = Options::new();
    allow_filtered.extension(callout.clone());
    allow_filtered.extension(filter);

    // Allowed tag followed by denied tag (both single HTML block and inline HTML).
    let cases = [
        (
            "::: box <div>kept<script>x</script></div>\nbody\n:::\n",
            "<div class=\"box\"><p class=\"title\"><div>kept&lt;script>x&lt;/script></div></p><p>body</p>\n</div>",
        ),
        (
            "::: box a <span><b>ok</b></span><script>y</script>\nbody\n:::\n",
            "<div class=\"box\"><p class=\"title\">a <span><b>ok</b></span>&lt;script>y&lt;/script></p><p>body</p>\n</div>",
        ),
        (
            "::: box <script>a</script><b>ok</b>\nbody\n:::\n",
            "<div class=\"box\"><p class=\"title\">&lt;script>a&lt;/script><b>ok</b></p><p>body</p>\n</div>",
        ),
        (
            "::: box <div><em>ok</em></div>\nbody\n:::\n",
            "<div class=\"box\"><p class=\"title\"><div><em>ok</em></div></p><p>body</p>\n</div>",
        ),
    ];
    for (src, expected) in cases {
        let doc = parse_with(src, &allow_filtered);
        assert_eq!(render_with(&doc, &allow_filtered), expected, "input: {src}");
    }

    // Same mixed input under Escape and Omit.
    let mixed = "::: box <div>kept<script>x</script></div>\nbody\n:::\n";
    let mut esc = Options::new();
    esc.raw_html(zmark_core::extension::RawHtml::Escape);
    esc.extension(callout.clone());
    let esc_doc = parse_with(mixed, &esc);
    let esc_out = render_with(&esc_doc, &esc);
    assert!(
        esc_out.contains("&lt;div&gt;kept&lt;script&gt;x&lt;/script&gt;&lt;/div&gt;"),
        "expected fully escaped mixed info HTML: {esc_out}"
    );

    let mut omit = Options::new();
    omit.raw_html(zmark_core::extension::RawHtml::Omit);
    omit.extension(callout);
    let omit_doc = parse_with(mixed, &omit);
    let omit_out = render_with(&omit_doc, &omit);
    assert!(
        !omit_out.contains("<div>") && !omit_out.contains("<script>"),
        "expected omitted mixed info HTML: {omit_out}"
    );
    assert!(
        omit_out.contains("<!-- raw HTML omitted -->"),
        "expected omission marker: {omit_out}"
    );
}

#[test]
fn chained_replace_rules_do_not_explode_exponentially() {
    let manifest = manifest(vec![
        Behavior::Replace(replace("a", &"b".repeat(128), false)),
        Behavior::Replace(replace("b", &"c".repeat(128), false)),
        Behavior::Replace(replace("c", &"d".repeat(128), false)),
    ]);
    let mut options = Options::safe();
    options.extension(compile(manifest));
    let doc = parse_with("a\n", &options);
    let out = render_with(&doc, &options);
    assert!(
        out.len() <= 512,
        "chained replace rules must stay linearly bounded, got {} bytes",
        out.len()
    );

    // Two separately compiled declarative manifests must enforce the
    // same source-derived 128x cap as putting both rules in one package.
    let single_manifest = manifest_named(
        "single-chain",
        vec![
            Behavior::Replace(replace("a", &"b".repeat(12), false)),
            Behavior::Replace(replace("b", &"c".repeat(12), false)),
        ],
    );
    let mut single_opts = Options::safe();
    single_opts.extension(compile(single_manifest));
    let single_doc = parse_with("a", &single_opts);
    let single_out = render_with(&single_doc, &single_opts);

    let first_manifest = manifest_named(
        "chain-first",
        vec![Behavior::Replace(replace("a", &"b".repeat(12), false))],
    );
    let second_manifest = manifest_named(
        "chain-second",
        vec![Behavior::Replace(replace("b", &"c".repeat(12), false))],
    );
    let mut split_opts = Options::safe();
    split_opts.extension(compile(first_manifest));
    split_opts.extension(compile(second_manifest));
    let split_doc = parse_with("a", &split_opts);
    let split_out = render_with(&split_doc, &split_opts);

    assert_eq!(single_out, format!("<p>{}</p>\n", "b".repeat(12)));
    assert_eq!(
        split_out, single_out,
        "composed declarative packages must share the source-derived expansion cap"
    );
    assert!(split_doc.problems.is_empty());
}
