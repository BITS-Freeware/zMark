//! The one-call HTML path with extensions (decision 0089): when every
//! registered extension allows it, `Session::to_html` and `to_html`
//! render each leaf block's inline content straight from the scan,
//! except the leaves an extension needs in the tree; strikethrough and
//! email addresses render from the scan too (decision 0092). The HTML must be
//! byte for byte what parsing and then rendering the tree gives, on
//! every input, and through one session reused across documents.

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::sync::Arc;
use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, ContinueOutcome, CoreNode, ExtNode, Extension,
    InlineTriggerCtx, KindDecl, Name, Options, OverrideChildren, RawHtml, RenderedChild,
    StreamNode, TextLink,
};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;

const CORE_SPEC: &str = include_str!("../../../spec/spec.txt");

const GFM_SPECS: [&str; 5] = [
    include_str!("../spec/strikethrough.md"),
    include_str!("../spec/tables.md"),
    include_str!("../spec/autolink.md"),
    include_str!("../spec/tasklist.md"),
    include_str!("../spec/tagfilter.md"),
];

fn gfm() -> Options {
    let mut options = Options::new();
    for extension in zmark_ext::by_name("gfm").expect("a built-in name") {
        options.extension(extension);
    }
    options
}

fn spec_inputs() -> Vec<String> {
    std::iter::once(CORE_SPEC)
        .chain(GFM_SPECS)
        .flat_map(|spec| zmark_spec_harness::parse(spec).expect("the spec parses"))
        .map(|example| example.markdown)
        .collect()
}

/// The tree path's HTML for `src` under `options`.
fn tree_html(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

/// Asserts the one-call path gives the tree path's HTML for each input,
/// in order and then in reverse through the same session, so state one
/// document leaves behind cannot change the next one's output, and
/// once through the one-off call.
fn assert_same(inputs: &[String], options: &Options) {
    let expected: Vec<String> = inputs.iter().map(|src| tree_html(src, options)).collect();
    let mut session = Session::new();
    let forwards: Vec<usize> = (0..inputs.len()).collect();
    for index in forwards.iter().chain(forwards.iter().rev()) {
        let html = session
            .to_html(&inputs[*index], options)
            .expect("no input limit set");
        assert_eq!(html, expected[*index], "input {:?}", inputs[*index]);
    }
    for (src, expected) in inputs.iter().zip(&expected) {
        let html = zmark_core::to_html(src, options).expect("no input limit set");
        assert_eq!(&html, expected, "input {src:?}");
    }
}

fn strings(inputs: &[&str]) -> Vec<String> {
    inputs.iter().map(|src| (*src).to_owned()).collect()
}

#[test]
fn every_spec_example_matches_with_gfm_under_every_raw_html_policy() {
    let inputs = spec_inputs();
    assert!(inputs.len() > 700, "only {} examples", inputs.len());
    for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
        let mut options = gfm();
        options.raw_html(policy);
        assert_same(&inputs, &options);
    }
}

#[test]
fn leaves_with_marks_and_triggers_match_beside_scanned_leaves() {
    // Leaves with an `@` (the email pass) or a `~` (strikethrough's
    // nodes) render from the scan as well as their neighbors, in the
    // same list, quote, and table, do.
    let inputs = strings(&[
        "plain *text*\n\nmail alice@example.com now\n\nmore **text**\n",
        "- one\n- two ~~gone~~\n- three [link](/u)\n- alice@example.com\n",
        "> quoted\n> ~one~ tilde\n\n> www.example.com and https://example.com/a\n",
        "# Head alice@example.com\n\n## Head ~~x~~\n\n### Head *plain*\n",
        "| a | b |\n| - | - |\n| ~~x~~ | y |\n| alice@example.com | [z](/z) |\n| `c` | *d* |\n",
        "| a |\n| --- |\n| |\n| www.example.com |\n",
        "- [ ] task *one*\n- [x] task ~two~\n- [ ] task alice@example.com\n",
        "<title>x</title> in a scanned leaf, <b>kept</b>\n\n<xmp> ~in~ a tree leaf\n",
        "text with a lone tilde ~ and a lone at @ sign\n",
        "visit www.commonmark.org/help, or http://x.example/(a) now.\n",
        "![alt *em* ~~st~~](/i.png) and ![plain alt](/j.png)\n",
        "[ref] and [ref][] and alice@example.com\n\n[ref]: /url \"title\"\n",
        "line one\nline two~~x~~\\\nline three  \nline four\n",
        "Setext *heading*\n===\n\nSetext ~heading~\n---\n",
        "    code ~ @\n\n```\nfence ~ @\n```\n\n<div>\nhtml ~ @\n</div>\n",
    ]);
    assert_same(&inputs, &gfm());
    let mut safe = gfm();
    safe.raw_html(RawHtml::Escape);
    assert_same(&inputs, &safe);
}

#[test]
fn a_mark_written_as_a_character_reference_takes_the_tree() {
    // The email pass reads a leaf's text after its character
    // references are decoded, so an `@` written as one makes an
    // address as a typed one does. The leaf must parse into the tree
    // though its source holds no `@`: it once rendered from the scan,
    // and the address stayed plain text in one-call HTML alone.
    let inputs = strings(&[
        "alice&#64;example.com\n",
        "mail alice&#x40;example.com or bob&commat;example.com now\n",
        "alice&#0064;example.com and alice&#X40;example.com\n",
        "- alice&#64;example.com\n- plain &amp; &#35; &copy; text\n",
        "| a |\n| - |\n| alice&#64;example.com |\n| x &amp; y |\n",
        "# alice&#64;example.com\n\nplain\n",
        "no address: &#64; alone, a&#64;, &#64;b.c, `a&#64;b.c`\n",
        "not a reference: a&#64b.c, a&#6 4;b.c, a&commat b.c, a&;b.c, a&\n",
        "&\n\n&#\n\n&#x\n\n&#64\n\na&#64;b.c&",
    ]);
    assert_eq!(
        tree_html(&inputs[0], &gfm()),
        "<p><a href=\"mailto:alice@example.com\">alice@example.com</a></p>\n"
    );
    assert_same(&inputs, &gfm());
    let mut safe = gfm();
    safe.raw_html(RawHtml::Escape);
    assert_same(&inputs, &safe);
}

#[test]
fn a_reference_budget_spent_out_of_order_gives_the_parse_html() {
    // Each reference spends the definition's 40,000-byte destination
    // from a 100,000-byte budget, so only two of the three expand. A
    // parse expands the first two; the third paragraph's `@` parses it
    // into the tree before the other two render, so the one-call path
    // must notice the budget ran out and take the tree instead.
    let destination = "d".repeat(40_000);
    let src = format!("[r]\n\n[r]\n\n[r] alice@example.com\n\n[r]: /{destination}\n");
    let options = gfm();
    let expected = tree_html(&src, &options);
    assert_eq!(
        expected.matches("<a href=\"/d").count(),
        2,
        "the budget caps one"
    );
    assert_eq!(
        Session::new()
            .to_html(&src, &options)
            .expect("no limit set"),
        expected
    );
    assert_eq!(
        zmark_core::to_html(&src, &options).expect("no limit set"),
        expected
    );
}

#[test]
fn emails_and_strikethrough_from_the_scan_match_the_tree() {
    // Where an address starts, ends, and stops linking: escapes and
    // character references join the run as the tree's adjacent text
    // nodes do; links, images, code, and emphasis end it.
    let inputs = strings(&[
        "a\\_b@example.com and a\\.b@example.com\\.\n",
        "alice&#64;example.com, a&#95;b@example.com, alice@example&#46;com\n",
        "x@y.d@p.example and x@y.example@z\n",
        "mailto:alice@example.com xmpp:alice@example.com/home mailto:@example.com\n",
        "[alice@example.com](/u) and [text alice@example.com more](/v)\n",
        "![alice@example.com](/i.png) and ![a *b* alice@example.com](/j.png)\n",
        "~~alice@example.com~~ and ~bob@example.com~ and ~~~c@example.com~~~\n",
        "*alice*@example.com and alice@*example.com* and **a**b@example.com\n",
        "alice@example.com. alice@example.com- (alice@example.com) alice@example.c\n",
        "@example.com, a@b, a@b.c_, a@b.c-, a@-b.com, a.@b.com\n",
        "<alice@example.com> and <mailto:alice@example.com> and `alice@example.com`\n",
        "www.example.com/alice@example.com and https://example.com/?to=alice@example.com\n",
        "one alice@example.com\\\nbob@example.com  \ncarol@example.com\nend\n",
        "~~a ~~b~~ c~~ and ~a~~b~ and foo~bar~baz and ~~ spaced ~~\n",
        "# alice@example.com ~~gone~~\n\n| a@example.com | ~~b~~ |\n| - | - |\n| c@example.com | d |\n",
        "- [ ] alice@example.com ~~done~~\n- [x] ~bob~@example.com\n",
        "é@example.com and alice@exämple.com and ålice@example.com\n",
        "alice@example.com <b>x</b> bob@example.com <!-- c@example.com -->\n",
    ]);
    assert_same(&inputs, &gfm());
    let mut escaped = gfm();
    escaped.raw_html(RawHtml::Escape);
    assert_same(&inputs, &escaped);
    // Each address above links once, in the scanned leaf as in the tree.
    let html = Session::new()
        .to_html(&inputs[0], &gfm())
        .expect("no limit set")
        .to_owned();
    assert_eq!(
        html,
        "<p><a href=\"mailto:a_b@example.com\">a_b@example.com</a> and \
         <a href=\"mailto:a.b@example.com\">a.b@example.com</a>.</p>\n"
    );
}

/// Records where its node is when it streams: on the one-call path an
/// inline node has no place in a tree (decision 0092).
struct Placed;

impl Extension for Placed {
    fn name(&self) -> &str {
        "placed"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "placed".to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let run = ctx.scan_run();
        if run.can_open || run.can_close {
            ctx.push_delim(&run, Name::from_static("placed"));
        }
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec!["placed".to_owned()]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        let arena = node.arena();
        let placed = arena.parent(node.id()).is_some();
        let alone =
            node.index().is_none() && node.previous().is_none() && node.last_child().is_none();
        out.push_str(&format!(
            "<mark data-placed=\"{placed}\" data-alone=\"{alone}\">"
        ));
    }

    fn render_close(&self, _node: StreamNode<'_>, out: &mut String) {
        out.push_str("</mark>");
    }

    fn inline_from_scan(&self) -> bool {
        true
    }
}

#[test]
fn a_scanned_node_streams_with_no_place_in_a_tree() {
    let mut options = Options::new();
    options.extension(Arc::new(Placed));
    let src = "a ^b^ c\n";
    assert_eq!(
        tree_html(src, &options),
        "<p>a <mark data-placed=\"true\" data-alone=\"false\">b</mark> c</p>\n"
    );
    let expected = "<p>a <mark data-placed=\"false\" data-alone=\"true\">b</mark> c</p>\n";
    assert_eq!(
        Session::new().to_html(src, &options).expect("no limit set"),
        expected
    );
    assert_eq!(
        zmark_core::to_html(src, &options).expect("no limit set"),
        expected
    );
}

/// Links every `%` with a set of links that break the hook's contract,
/// in which one-call HTML keeps only the well-formed ones.
struct Careless;

impl Extension for Careless {
    fn name(&self) -> &str {
        "careless"
    }

    fn text_marks(&self) -> &[u8] {
        b"%"
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn link_from_scan(&self) -> bool {
        true
    }

    fn text_links(&self, text: &str, links: &mut Vec<TextLink>) {
        let Some(at) = text.find('%') else {
            return;
        };
        let end = text.len();
        for range in [
            at..at + 1,
            0..1,
            at..at,
            at + 1..end + 5,
            at + 1..at + 2,
            at + 1..end,
        ] {
            links.push(TextLink::new(range, "/p".to_owned()));
        }
    }
}

#[test]
fn links_out_of_order_empty_overlapping_or_off_the_text_are_left_out() {
    let mut options = Options::new();
    options.extension(Arc::new(Careless));
    // `é` takes two bytes, so the link that ends after its first lies
    // between characters; the one after it covers the whole character.
    for (src, expected) in [
        (
            "ab%cd\n",
            "<p>ab<a href=\"/p\">%</a><a href=\"/p\">c</a>d</p>\n",
        ),
        (
            "ab%é\n",
            "<p>ab<a href=\"/p\">%</a><a href=\"/p\">é</a></p>\n",
        ),
        ("no mark here\n", "<p>no mark here</p>\n"),
    ] {
        assert_eq!(
            Session::new().to_html(src, &options).expect("no limit set"),
            expected,
            "input {src:?}"
        );
    }
}

/// A tag extension: `#word` becomes a node of its own kind, streamed
/// as a span, which the one-call path writes from the scan when the
/// extension allows it (decision 0092).
struct Tags {
    scan: bool,
}

impl Extension for Tags {
    fn name(&self) -> &str {
        "tags"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "tag".to_owned(),
            container: false,
            inline_text: false,
            attrs: vec!["name".to_owned()],
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"#"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let rest = ctx.rest_of_line();
        let len = rest[1..]
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric())
            .count();
        if len > 0 {
            let name = String::from_utf8_lossy(&rest[1..=len]).into_owned();
            ctx.emit_node(
                len + 1,
                "tag",
                vec![(Name::from("name"), AttrValue::Str(name))],
            );
        }
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec!["tag".to_owned()]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        if let Some((_, AttrValue::Str(name))) = node.node().attrs.first() {
            out.push_str("<span class=\"tag\">");
            out.push_str(name);
        }
    }

    fn render_close(&self, _node: StreamNode<'_>, out: &mut String) {
        out.push_str("</span>");
    }

    fn inline_from_scan(&self) -> bool {
        self.scan
    }
}

/// Renders every link through `render_kind`, which reads the link's
/// node: the one-call path must leave every leaf in the tree.
struct LinkHook;

impl Extension for LinkHook {
    fn name(&self) -> &str {
        "link-hook"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["link".to_owned()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        out.push_str("<a class=\"hooked\" href=\"");
        if let Some((_, AttrValue::Str(url))) = node.attrs.iter().find(|(name, _)| name == "url") {
            out.push_str(url);
        }
        out.push_str("\">");
        while children.render_next(out) {}
        out.push_str("</a>");
        true
    }

    fn inline_from_scan(&self) -> bool {
        true
    }
}

#[test]
fn extensions_decide_which_leaves_take_the_tree() {
    let inputs = strings(&[
        "a #tag here\n\nplain *text* [link](/u)\n\n- item #two\n- item three\n",
        "# Heading #tag\n\n| a | b |\n| - | - |\n| #x | y |\n",
        "no tags at all, a [link](/v) and www.example.com\n",
    ]);
    for scan in [true, false] {
        let mut options = gfm();
        options.extension(Arc::new(Tags { scan }));
        assert_same(&inputs, &options);
    }
    let mut options = gfm();
    options.extension(Arc::new(LinkHook));
    assert_same(&inputs, &options);
    assert!(
        Session::new()
            .to_html(&inputs[2], &options)
            .expect("no limit set")
            .contains("class=\"hooked\"")
    );
}

#[test]
fn a_session_moves_between_option_sets() {
    // The leaves one document left for the scan must not carry over to
    // the next, whatever options it parses with.
    let inputs = strings(&[
        "one *two*\n\nthree ~~four~~\n\n| a |\n| - |\n| b |\n",
        "- alice@example.com\n- plain\n\n# heading\n",
        "plain paragraph\n\nanother one with www.example.com\n",
    ]);
    let mut all = Options::new();
    for extension in zmark_ext::by_name("all").expect("a built-in name") {
        all.extension(extension);
    }
    let option_sets = [gfm(), Options::new(), all, gfm()];
    let mut session = Session::new();
    for round in 0..2 {
        for options in &option_sets {
            for src in &inputs {
                let html = session.to_html(src, options).expect("no limit set");
                assert_eq!(html, tree_html(src, options), "round {round} input {src:?}");
            }
        }
    }
}

/// Markdown built from the pieces the GFM extensions and the core read
/// specially, so leaves that take the tree and leaves that render from
/// the scan meet in every arrangement.
fn gfm_markdownish() -> impl Strategy<Value = String> {
    let pieces = prop_oneof![
        Just("*"),
        Just("_"),
        Just("**"),
        Just("`"),
        Just("~"),
        Just("~~"),
        Just("["),
        Just("]"),
        Just("!["),
        Just("]("),
        Just(")"),
        Just("/u"),
        Just("<b>"),
        Just("<title>"),
        Just("<!--"),
        Just("-->"),
        Just("&amp;"),
        Just("&#64;"),
        Just("&commat;"),
        Just("&"),
        Just("\\"),
        Just("@"),
        Just("alice@example.com"),
        Just("&#64;"),
        Just("mailto:"),
        Just("b.c"),
        Just("."),
        Just("www.example.com"),
        Just("https://example.com/a"),
        Just(":"),
        Just("w"),
        Just("|"),
        Just(" | "),
        Just("| - | - |\n"),
        Just("| a | b |\n"),
        Just("- [ ] "),
        Just("- [x] "),
        Just("\n"),
        Just("  \n"),
        Just("\n\n"),
        Just("# "),
        Just("> "),
        Just("- "),
        Just("1. "),
        Just("    "),
        Just("```\n"),
        Just("[a]: /def\n"),
        Just("[a]"),
        Just("a"),
        Just("b c"),
        Just("\u{e9}"),
        Just("---\n"),
    ];
    proptest::collection::vec(pieces, 0..64).prop_map(|pieces| pieces.concat())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        rng_seed: RngSeed::Fixed(2026_1220),
        ..ProptestConfig::default()
    })]

    #[test]
    fn one_call_gfm_html_matches_parse_and_render(src in gfm_markdownish()) {
        let options = gfm();
        let mut session = Session::new();
        let html = session.to_html(&src, &options).expect("no limit set");
        prop_assert_eq!(html, tree_html(&src, &options));
    }
}

/// A line `!kind text` is a block of that kind holding the text. All
/// three kinds render their children between marks, each in a way that
/// needs them in the tree: `buffered` through `render`, `hooked`
/// through `render_kind`, and `literal` because it declares no inline
/// content, so text right inside it renders nothing.
struct Panels;

const PANELS: [&str; 3] = ["buffered", "hooked", "literal"];

impl Extension for Panels {
    fn name(&self) -> &str {
        "panels"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        PANELS
            .map(|kind| KindDecl {
                kind: kind.to_owned(),
                container: false,
                inline_text: kind != "literal",
                attrs: Vec::new(),
            })
            .to_vec()
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let line = String::from_utf8_lossy(ctx.line()).into_owned();
        let Some((kind, text)) = line.strip_prefix('!').and_then(|rest| rest.split_once(' '))
        else {
            return;
        };
        let Some(kind) = PANELS.iter().find(|name| **name == kind) else {
            return;
        };
        let panel = ctx.open_extension(*kind, Box::new(()));
        let arena = ctx.arena();
        let text = arena.alloc(Node::Text(text.to_owned().into()), arena.span(panel));
        arena.push_child(panel, text);
    }

    fn try_continue(&self, _ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        ContinueOutcome::Close
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        out.push_str(&format!("<{}>", node.kind.as_str()));
        for child in children {
            out.push_str(&child.html);
        }
        out.push_str("</>\n");
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec!["hooked".to_owned(), "literal".to_owned()]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        out.push_str(&format!("<{}>", node.node().kind.as_str()));
    }

    fn render_close(&self, _node: StreamNode<'_>, out: &mut String) {
        out.push_str("</>\n");
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["hooked".to_owned()]
    }

    fn render_kind(
        &self,
        _node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        out.push_str("<render_kind>");
        while children.render_next(out) {
            out.push('|');
        }
        out.push_str("</>\n");
        true
    }

    fn inline_from_scan(&self) -> bool {
        true
    }
}

#[test]
fn a_block_whose_rendering_needs_its_children_takes_the_tree() {
    let inputs = strings(&[
        "!buffered one *two* `three`\n",
        "!hooked one *two* `three`\n",
        "!literal one *two* `three`\n",
    ]);
    let mut options = gfm();
    options.extension(Arc::new(Panels));
    assert_same(&inputs, &options);
    let expected = [
        "<buffered>one <em>two</em> <code>three</code></>\n",
        "<render_kind>one |<em>two</em>| |<code>three</code>|</>\n",
        "<literal></>\n",
    ];
    for (source, expected) in inputs.iter().zip(expected) {
        assert_eq!(tree_html(source, &options), expected);
    }
}

/// Builds from its block hooks what the block parser never makes on
/// its own: `!claim` claims the heading before it, `!nested` makes a
/// leaf holding a node other than text, and `!loose` puts text outside
/// every leaf, whose nodes its opening names, so a pass that links it
/// shows. Text there with a `@` leaves the autolink pass no marked
/// leaves, so it reads every text node, a scanned leaf's unparsed text
/// among them, and the document must take the tree (decision 0092).
/// The one-call path skips the walk over the leaves only where none of
/// this is in the tree (decision 0097).
struct Rebuilt;

const REBUILT: [&str; 3] = ["claim", "nested", "loose"];

impl Extension for Rebuilt {
    fn name(&self) -> &str {
        "rebuilt"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        REBUILT
            .map(|kind| KindDecl {
                kind: kind.to_owned(),
                container: false,
                inline_text: kind == "nested",
                attrs: Vec::new(),
            })
            .to_vec()
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let line = String::from_utf8_lossy(ctx.line()).into_owned();
        let Some((kind, text)) = line
            .strip_prefix('!')
            .map(|rest| rest.split_once(' ').unwrap_or((rest, "")))
        else {
            return;
        };
        let Some(kind) = REBUILT.iter().find(|name| **name == kind) else {
            return;
        };
        let index = ctx.extension();
        let container = ctx.container_node();
        let block = ctx.open_extension(*kind, Box::new(()));
        let arena = ctx.arena();
        let span = arena.span(block);
        match *kind {
            "claim" => {
                let before = container.and_then(|container| {
                    let children = arena.children(container);
                    children.len().checked_sub(2).map(|at| children[at])
                });
                if let Some(heading) =
                    before.filter(|id| matches!(arena.kind(*id), Node::Heading(_)))
                {
                    arena.set_extension(heading, index);
                }
            }
            "nested" => {
                let text = arena.alloc(Node::Text(text.to_owned().into()), span);
                arena.push_child(block, text);
                let emphasis = arena.alloc(Node::Emphasis, span);
                let inner = arena.alloc(Node::Text("inner".into()), span);
                arena.push_child(emphasis, inner);
                arena.push_child(block, emphasis);
            }
            _ => {
                let text = arena.alloc(Node::Text(text.to_owned().into()), span);
                arena.push_child(block, text);
            }
        }
    }

    fn try_continue(&self, _ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        ContinueOutcome::Close
    }

    fn stream_kinds(&self) -> Vec<String> {
        REBUILT.map(str::to_owned).to_vec()
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        out.push_str(&format!("<{}", node.node().kind.as_str()));
        if node.node().kind == "loose" {
            let arena = node.arena();
            for child in arena.children(node.id()) {
                out.push(' ');
                out.push_str(arena.kind(*child).kind_name());
            }
        }
        out.push('>');
    }

    fn render_close(&self, _node: StreamNode<'_>, out: &mut String) {
        out.push_str("</>\n");
    }

    fn render_override(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) {
        out.push_str(&format!("<claimed {}>", node.kind));
        while children.render_next(out) {
            out.push('|');
        }
        out.push_str("</claimed>\n");
    }

    fn inline_from_scan(&self) -> bool {
        true
    }
}

#[test]
fn what_block_hooks_build_beyond_the_block_parser_matches_the_tree() {
    let inputs = strings(&[
        "# one *two* www.example.com\n!claim\n",
        "> one *two*\n> ---\n> !claim\n",
        "!nested one *two* www.example.com\n",
        "- !nested *one*\n- two www.example.com\n",
        "!loose www.example.com\n\nsee *www.example.com*\n",
        "- a\n\n  !loose x@example.com\n- see x@example.com ~~two~~\n",
        "!loose plain text\n\nsee www.example.com *two*\n",
        "| a | b |\n| - | - |\n| www.example.com | *c* |\n\n## *c*\n!claim\n",
    ]);
    let mut options = gfm();
    options.extension(Arc::new(Rebuilt));
    assert_same(&inputs, &options);
    assert!(
        tree_html(&inputs[0], &options).starts_with("<claimed heading>one |<em>two</em>|"),
        "{}",
        tree_html(&inputs[0], &options)
    );
    assert!(
        tree_html(&inputs[5], &options).contains("<loose text link>"),
        "{}",
        tree_html(&inputs[5], &options)
    );
}

#[test]
fn entity_encoded_email_autolinks_match_tree_path() {
    let inputs = strings(&[
        "a&#64;example.com\n",
        "a&#x40;example.com\n",
        "a&commat;example.com\n",
        "a&#0064;example.com\n",
        "# a&#64;example.com\n",
        "a&#x40;example.com\n===\n",
        "| h |\n| - |\n| a&#64;example.com |\n",
        "| h |\n| - |\n| a&commat;example.com |\n",
    ]);
    let options = gfm();
    for src in &inputs {
        let html = tree_html(src, &options);
        assert!(
            html.contains("href=\"mailto:a@example.com\""),
            "expected email autolink in tree HTML for {src:?}: {html:?}"
        );
    }
    assert_same(&inputs, &options);
}
