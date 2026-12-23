//! The autolink email pass merges only the text nodes an address
//! touches (decision 0067). It used to merge every run of adjacent
//! text nodes first, as the reference does, and passes after it lost
//! the nodes they work on.

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    ExtNode, Extension, InlineTriggerCtx, KindDecl, Name, Options, RenderedChild,
};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::span::Span;

fn options(extensions: Vec<std::sync::Arc<dyn Extension>>) -> Options {
    let mut options = Options::new();
    for extension in extensions {
        options.extension(extension);
    }
    options
}

fn html(source: &str, options: &Options) -> String {
    render_with(&parse_with(source, options), options)
}

/// A loaded (not built-in) extension whose `%…%` spans hold inline
/// content, which smart typography leaves as written: the shape math
/// had before its content became source (decision 0082).
struct Keep;

impl Extension for Keep {
    fn name(&self) -> &str {
        "keep"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "keep".to_owned(),
            container: false,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"%"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let run = ctx.scan_run();
        if run.can_open || run.can_close {
            ctx.push_delim(&run, Name::from_static("keep"));
        }
    }

    fn render(&self, _node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        out.push_str("<span class=\"keep\">");
        for child in children {
            out.push_str(&child.html);
        }
        out.push_str("</span>");
    }
}

fn keep() -> std::sync::Arc<dyn Extension> {
    std::sync::Arc::new(Keep)
}

/// Every built-in, in the canonical order, keeps math as written: its
/// content is source, so neither smart typography nor autolink
/// touches it.
#[test]
fn the_full_set_keeps_math_as_written() {
    let all = options(zmark_ext::by_name("all").expect("the full set"));
    assert_eq!(
        html("$a--b$ and a--b\n", &all),
        "<p><span data-math-style=\"inline\">a--b</span> and a\u{2013}b</p>\n"
    );
    assert_eq!(
        html("$\"x\"... a@b.cd$\n", &all),
        "<p><span data-math-style=\"inline\">&quot;x&quot;... a@b.cd</span></p>\n"
    );
}

/// The order the extensions are registered in makes no difference:
/// inside a loaded extension's node, smart typography's dashes and
/// quotes go back to the source's characters.
#[test]
fn autolink_before_smart_typography_keeps_loaded_nodes_as_written() {
    let source = "%x \"-- y% and \"z\"\n";
    let expected = "<p><span class=\"keep\">x &quot;-- y</span> and \
                    \u{201c}z\u{201d}</p>\n";
    let first = options(vec![
        zmark_ext::autolink(),
        zmark_ext::smart_typography(),
        keep(),
    ]);
    let last = options(vec![
        zmark_ext::smart_typography(),
        keep(),
        zmark_ext::autolink(),
    ]);
    assert_eq!(html(source, &first), expected);
    assert_eq!(html(source, &last), expected);
}

/// The text nodes away from an address keep their own spans and
/// content, and the address's link gets its exact span even when a
/// character reference earlier in the run changed that node's text.
#[test]
fn nodes_an_address_does_not_touch_stay_as_they_were() {
    let gfm = options(zmark_ext::by_name("gfm").expect("the GFM set"));
    let source = "&amp; a_b@c.d!\n";
    let document = parse_with(source, &gfm);
    let paragraph = document.arena.children(document.root)[0];
    let children = document.arena.children(paragraph);
    let shapes: Vec<(String, Span)> = children
        .iter()
        .map(|&id| {
            let label = match document.arena.kind(id) {
                Node::Text(text) => format!("text {text:?}"),
                Node::Link(link) => format!("link {}", link.url),
                other => format!("{other:?}"),
            };
            (label, document.arena.span(id))
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            ("text \"&\"".to_owned(), Span::new(0, 5)),
            ("text \" \"".to_owned(), Span::new(5, 6)),
            ("link mailto:a_b@c.d".to_owned(), Span::new(6, 13)),
            ("text \"!\"".to_owned(), Span::new(13, 14)),
        ]
    );
    assert_eq!(
        render_with(&document, &gfm),
        "<p>&amp; <a href=\"mailto:a_b@c.d\">a_b@c.d</a>!</p>\n"
    );
}

/// Autolink registered first, then smart typography and a loaded
/// extension: the order in which every node the email pass leaves
/// alone matters.
fn autolink_first() -> Options {
    options(vec![
        zmark_ext::autolink(),
        zmark_ext::smart_typography(),
        keep(),
    ])
}

#[test]
fn the_nodes_after_an_address_stay_apart() {
    // kills: crates/zmark-ext/src/autolink.rs:560:40: replace && with || in Autolink::split_run
    // kills: crates/zmark-ext/src/autolink.rs:560:56: replace < with <= in Autolink::split_run
    // The dashes after the address, and the quote right at its end,
    // are nodes of their own, so smart typography still finds them.
    let all = autolink_first();
    assert_eq!(
        html("%a@b.cd x--y%\n", &all),
        "<p><span class=\"keep\"><a href=\"mailto:a@b.cd\">a@b.cd</a> x--y</span></p>\n"
    );
    assert_eq!(
        html("%a@b.cd\"x\"%\n", &all),
        "<p><span class=\"keep\"><a href=\"mailto:a@b.cd\">a@b.cd</a>&quot;x&quot;</span></p>\n"
    );
}

#[test]
fn addresses_that_share_no_node_are_split_apart() {
    // kills: crates/zmark-ext/src/autolink.rs:563:71: replace + with * in Autolink::split_run
    // The quotes between two addresses belong to neither.
    assert_eq!(
        html("%a@b.cd \"x\" e@f.gh%\n", &autolink_first()),
        "<p><span class=\"keep\"><a href=\"mailto:a@b.cd\">a@b.cd</a> \
         &quot;x&quot; <a href=\"mailto:e@f.gh\">e@f.gh</a></span></p>\n"
    );
}

/// The kinds, texts and spans of a paragraph's children.
fn paragraph_shape(source: &str, options: &Options) -> Vec<String> {
    let document = parse_with(source, options);
    let paragraph = document.arena.children(document.root)[0];
    document
        .arena
        .children(paragraph)
        .iter()
        .map(|&id| {
            let span = document.arena.span(id);
            let label = match document.arena.kind(id) {
                Node::Text(text) => format!("text {text:?}"),
                Node::Link(link) => format!("link {}", link.url),
                other => format!("{other:?}"),
            };
            format!("{label} {}-{}", span.start, span.end)
        })
        .collect()
}

#[test]
fn an_address_after_another_node_has_no_empty_text_before_it() {
    // kills: crates/zmark-ext/src/autolink.rs:630:24: replace > with >= in Autolink::split_text
    let smart = options(vec![zmark_ext::autolink(), zmark_ext::smart_typography()]);
    assert_eq!(
        paragraph_shape("\"a@b.cd\"\n", &smart),
        [
            "text \"\u{201c}\" 0-1",
            "link mailto:a@b.cd 1-7",
            "text \"\u{201d}\" 7-8",
        ]
    );
}

#[test]
fn an_address_right_after_a_group_keeps_its_own_span() {
    // kills: crates/zmark-ext/src/autolink.rs:563:82: replace < with <= in Autolink::split_run
    // The first address's node holds a NUL, which is not the source
    // byte for byte: its pieces before the NUL are placed from the
    // node's start and the piece that holds it reaches the node's end.
    // The second address starts the next node (an unmatched `_` the
    // address takes), is a group of its own, and keeps its span.
    let gfm = options(zmark_ext::by_name("gfm").expect("the GFM set"));
    assert_eq!(
        paragraph_shape("a@b.cd\0 _x@y.zz\n", &gfm),
        [
            "text \"\" 0-0",
            "link mailto:a@b.cd 0-6",
            "text \"\u{fffd} \" 6-8",
            "link mailto:_x@y.zz 8-15",
        ]
    );
}

#[test]
fn a_node_that_starts_where_an_address_ends_is_not_part_of_it() {
    // The escape keeps the merged address from being the source byte
    // for byte, so a quote merged with it would lose its own place.
    let smart = options(vec![zmark_ext::autolink(), zmark_ext::smart_typography()]);
    assert_eq!(
        paragraph_shape("a\\_x@b.cd\" e\n", &smart),
        [
            "text \"\" 0-0",
            "link mailto:a_x@b.cd 0-9",
            "text \"\u{201d}\" 9-10",
            "text \" e\" 10-12",
        ]
    );
}

#[test]
fn an_address_that_starts_where_a_group_ends_is_its_own_group() {
    // Neither address's nodes are the source byte for byte: each is
    // placed by its own nodes' ends.
    let gfm = options(zmark_ext::by_name("gfm").expect("the GFM set"));
    assert_eq!(
        paragraph_shape("a@b.cd\0 \\_x\\_y@z.zz\n", &gfm)[3],
        "link mailto:_x_y@z.zz 8-19"
    );
}

#[test]
fn text_between_two_changes_has_the_whole_nodes_place() {
    let gfm = options(zmark_ext::by_name("gfm").expect("the GFM set"));
    assert_eq!(
        paragraph_shape("\0a@b.cd\0xyz\n", &gfm),
        [
            "text \"\u{fffd}\" 0-11",
            "link mailto:a@b.cd 0-11",
            "text \"\u{fffd}xyz\" 0-11",
        ]
    );
}

/// Puts a space between two addresses that share a letter in the
/// source, so the text's front and back both match more of the source
/// than it holds.
struct Respace;

impl Extension for Respace {
    fn name(&self) -> &str {
        "respace"
    }

    fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
        let texts: Vec<_> = ctx
            .arena
            .iter()
            .filter(|&id| matches!(ctx.arena.kind(id), Node::Text(_)))
            .collect();
        for id in texts {
            ctx.arena.set_kind(id, Node::Text("a@b.cc c@d.ee".into()));
        }
    }
}

#[test]
fn a_piece_the_source_has_no_room_for_has_the_whole_nodes_place() {
    let options = options(vec![std::sync::Arc::new(Respace), zmark_ext::autolink()]);
    assert_eq!(
        paragraph_shape("a@b.cc@d.ee\n", &options),
        [
            "text \"\" 0-0",
            "link mailto:a@b.cc 0-6",
            "text \" \" 0-11",
            "link mailto:c@d.ee 5-11",
        ]
    );
}

#[test]
fn two_addresses_in_a_later_node_keep_the_text_between_them() {
    let gfm = options(zmark_ext::by_name("gfm").expect("the GFM set"));
    assert_eq!(
        paragraph_shape("&quot;a@b.cd c@d.ee\n", &gfm),
        [
            "text \"\\\"\" 0-6",
            "link mailto:a@b.cd 6-12",
            "text \" \" 12-13",
            "link mailto:c@d.ee 13-19",
        ]
    );
}
