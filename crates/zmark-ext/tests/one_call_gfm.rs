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

#[test]
fn autolinks_and_emails_found_in_the_text_scan_match_the_tree() {
    // The one-call path finds where an autolink may start (`ww`, `:/`)
    // and the emails' `@`s as its text scan reads the leaf, stopping
    // at a bigram and noting an `@` as it passes: at a run's first
    // byte, after an escape or a character reference, in a link's text
    // (where neither links), and in an autolink's own text.
    let inputs = strings(&[
        "a\\_@example.com and a\\.@example.com and `c`@example.com\n",
        "a\\@example.com, a&#64;b.com, and a&amp;@b.com\n",
        "[alice@example.com](/u), [www.example.com](/v), and [see http://x.com](/w)\n",
        "https://example.com/a@b.com and www.example.com/@alice?to=bob@example.com\n",
        "wwwwww www.ww.com wwww.example.com w.w ww. www www.\n",
        "a:b :/ :// x://y http:/x https://ok.example ftp://f.example mailto:a@b.example\n",
        "*a* then alice@example.com, ~b~ then bob@example.com, `c` then www.example.com\n",
        "a long run of plain text first, then *em*, then alice@example.com last\n",
        "| a | www.example.com |\n| - | - |\n| x@y.example | `c`@d.example |\n",
        "[a www.example.com b](/u) and ![http://x.example alt](/i.png) and [a @ b](/v)\n",
        "> www.example.com\n> alice@example.com\n\n- https://example.com\n- carol@example.com\n",
    ]);
    assert_same(&inputs, &gfm());
    let mut escaped = gfm();
    escaped.raw_html(RawHtml::Escape);
    assert_same(&inputs, &escaped);
}

#[test]
fn commonmark_leaves_with_a_stop_late_or_early_match_the_tree() {
    // The plain path's whole-leaf shortcut stops reading a leaf at its
    // first stop byte, eight at a time, and leaves it to the parse.
    let inputs = strings(&[
        "0123456 *em*\n",
        "01234567 *em*\n",
        "a long run of plain text first, then *em* and `code` last\n",
        "*em* first, then plain text of more than eight bytes\n",
        "plain_text with intraword_underscores and no stop\n",
        "plain text with a _ alone, and one at the end_\n",
        "plain text > with \"quotes\" and no stop at all\n",
        "eight by\\\nnext line\n",
    ]);
    assert_same(&inputs, &Options::new());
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
fn scan_linker_after_mutating_pass_and_unvouched_marks_never_replay() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingMarkedExt {
        parse_calls: Arc<AtomicUsize>,
        post_calls: Arc<AtomicUsize>,
    }

    impl Extension for CountingMarkedExt {
        fn name(&self) -> &str {
            "counting_marked"
        }

        fn inline_from_scan(&self) -> bool {
            true
        }

        fn text_marks(&self) -> &[u8] {
            b"@"
        }

        fn begin_parse(&self) {
            self.parse_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
            self.post_calls.fetch_add(1, Ordering::SeqCst);
            let leaves: Vec<_> = match ctx.marked_leaves() {
                Some(marked) => marked.to_vec(),
                None => ctx.arena.children(ctx.root).to_vec(),
            };
            for leaf in leaves {
                let kids = ctx.arena.children(leaf).to_vec();
                for kid in kids {
                    if let zmark_core::node::Node::Text(text) = ctx.arena.kind_mut(kid) {
                        if text.contains('@') {
                            *text = text.replace('@', " [at] ").into();
                        }
                    }
                }
            }
        }
    }

    // 1. Earlier mutating pass before `autolink` (`link_from_scan() == true`).
    let parse_calls = Arc::new(AtomicUsize::new(0));
    let post_calls = Arc::new(AtomicUsize::new(0));
    let mut options = Options::new();
    options.extension(Arc::new(CountingMarkedExt {
        parse_calls: Arc::clone(&parse_calls),
        post_calls: Arc::clone(&post_calls),
    }));
    options.extension(zmark_ext::autolink());

    let mut session = Session::new();
    for src in ["first\n\na@b\n", "*www.example.com*\n\na@b\n"] {
        parse_calls.store(0, Ordering::SeqCst);
        post_calls.store(0, Ordering::SeqCst);
        let one_call = session.to_html(src, &options).unwrap().to_owned();
        assert_eq!(
            parse_calls.load(Ordering::SeqCst),
            1,
            "begin_parse replayed before scan-linker for {src:?}"
        );
        assert_eq!(
            post_calls.load(Ordering::SeqCst),
            1,
            "post_process replayed before scan-linker for {src:?}"
        );
        assert_eq!(
            one_call,
            tree_html(src, &options),
            "HTML mismatch before scan-linker for {src:?}"
        );
    }

    // 2. Unvouched marks (`Rebuilt` puts `@` text outside every leaf) + GFM.
    struct CountingRebuilt {
        parse_calls: Arc<AtomicUsize>,
        post_calls: Arc<AtomicUsize>,
    }

    impl Extension for CountingRebuilt {
        fn name(&self) -> &str {
            Rebuilt.name()
        }

        fn kinds(&self) -> Vec<KindDecl> {
            Rebuilt.kinds()
        }

        fn begin_parse(&self) {
            self.parse_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
            Rebuilt.try_start(ctx);
        }

        fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
            Rebuilt.try_continue(ctx)
        }

        fn post_process(&self, _ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
            self.post_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn stream_kinds(&self) -> Vec<String> {
            Rebuilt.stream_kinds()
        }

        fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
            Rebuilt.render_open(node, out);
        }

        fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
            Rebuilt.render_close(node, out);
        }

        fn render_override(
            &self,
            node: &CoreNode<'_>,
            children: &mut OverrideChildren<'_, '_>,
            out: &mut String,
        ) {
            Rebuilt.render_override(node, children, out);
        }

        fn inline_from_scan(&self) -> bool {
            true
        }
    }

    let mut gfm_rebuilt = gfm();
    gfm_rebuilt.extension(Arc::new(CountingRebuilt {
        parse_calls: Arc::clone(&parse_calls),
        post_calls: Arc::clone(&post_calls),
    }));
    for src in [
        "- a\n\n  !loose x@example.com\n- see x@example.com ~~two~~\n",
        "!loose www.example.com\n\nsee *www.example.com*\n",
    ] {
        parse_calls.store(0, Ordering::SeqCst);
        post_calls.store(0, Ordering::SeqCst);
        let one_call = session.to_html(src, &gfm_rebuilt).unwrap().to_owned();
        assert_eq!(
            parse_calls.load(Ordering::SeqCst),
            1,
            "begin_parse replayed on unvouched marks for {src:?}"
        );
        assert_eq!(
            post_calls.load(Ordering::SeqCst),
            1,
            "post_process replayed on unvouched marks for {src:?}"
        );
        assert_eq!(
            one_call,
            tree_html(src, &gfm_rebuilt),
            "HTML mismatch on unvouched marks for {src:?}"
        );
    }

    // 3. `every_leaf_deferred == true` + earlier mutating pass before `autolink`.
    struct MutatingAllDeferredExt {
        parse_calls: Arc<AtomicUsize>,
        post_calls: Arc<AtomicUsize>,
    }

    impl Extension for MutatingAllDeferredExt {
        fn name(&self) -> &str {
            "mutating_all_deferred"
        }

        fn inline_from_scan(&self) -> bool {
            true
        }

        fn begin_parse(&self) {
            self.parse_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
            self.post_calls.fetch_add(1, Ordering::SeqCst);
            // Append an empty thematic break so `arena.writes()` advances
            // without touching existing leaf nodes.
            let span = zmark_core::span::Span::empty(ctx.source.len());
            let hr = ctx.arena.alloc(zmark_core::node::Node::ThematicBreak, span);
            ctx.arena.push_child(ctx.root, hr);
        }
    }

    let mut all_deferred = Options::new();
    all_deferred.extension(Arc::new(MutatingAllDeferredExt {
        parse_calls: Arc::clone(&parse_calls),
        post_calls: Arc::clone(&post_calls),
    }));
    all_deferred.extension(zmark_ext::autolink());
    let src = "*www.example.com*\n";
    parse_calls.store(0, Ordering::SeqCst);
    post_calls.store(0, Ordering::SeqCst);
    let one_call = session.to_html(src, &all_deferred).unwrap().to_owned();
    assert_eq!(parse_calls.load(Ordering::SeqCst), 1);
    assert_eq!(post_calls.load(Ordering::SeqCst), 1);
    assert_eq!(one_call, tree_html(src, &all_deferred));
}

#[test]
fn multiple_scan_linkers_preserve_order_parity_and_single_callback() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MarkedNoop {
        parse_calls: Arc<AtomicUsize>,
        post_calls: Arc<AtomicUsize>,
    }

    impl Extension for MarkedNoop {
        fn name(&self) -> &str {
            "marked_noop"
        }

        fn inline_from_scan(&self) -> bool {
            true
        }

        fn text_marks(&self) -> &[u8] {
            b"%"
        }

        fn begin_parse(&self) {
            self.parse_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn post_process(&self, _ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
            self.post_calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct SecondScanLinker {
        parse_calls: Arc<AtomicUsize>,
        post_calls: Arc<AtomicUsize>,
    }

    impl Extension for SecondScanLinker {
        fn name(&self) -> &str {
            "second_scan_linker"
        }

        fn inline_from_scan(&self) -> bool {
            true
        }

        fn link_from_scan(&self) -> bool {
            true
        }

        fn text_marks(&self) -> &[u8] {
            b"?"
        }

        fn begin_parse(&self) {
            self.parse_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn post_process(&self, _ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
            self.post_calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    let p1 = Arc::new(AtomicUsize::new(0));
    let pp1 = Arc::new(AtomicUsize::new(0));
    let p3 = Arc::new(AtomicUsize::new(0));
    let pp3 = Arc::new(AtomicUsize::new(0));

    let mut options = Options::new();
    options.extension(Arc::new(MarkedNoop {
        parse_calls: Arc::clone(&p1),
        post_calls: Arc::clone(&pp1),
    }));
    options.extension(zmark_ext::autolink());
    options.extension(Arc::new(SecondScanLinker {
        parse_calls: Arc::clone(&p3),
        post_calls: Arc::clone(&pp3),
    }));

    let src = "alice@example.com\n\n% bob@example.com\n";
    let mut session = Session::new();
    let one_call = session.to_html(src, &options).unwrap().to_owned();
    assert_eq!(p1.load(Ordering::SeqCst), 1);
    assert_eq!(pp1.load(Ordering::SeqCst), 1);
    assert_eq!(p3.load(Ordering::SeqCst), 1);
    assert_eq!(pp3.load(Ordering::SeqCst), 1);
    let tree = tree_html(src, &options);
    assert_eq!(
        one_call, tree,
        "multi-linker one-call HTML diverged from tree"
    );
    assert!(
        one_call.contains("href=\"mailto:alice@example.com\"")
            && one_call.contains("href=\"mailto:bob@example.com\""),
        "both addresses must be autolinked: {one_call:?}"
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

#[test]
fn native_gfm_promotion_predicate_and_heavy_workloads() {
    use zmark_core::extension::CodeHighlighter;

    struct DummyHighlighter;
    impl CodeHighlighter for DummyHighlighter {
        fn highlight(&self, code: &str, _lang: &str) -> Option<String> {
            Some(format!("<b>{code}</b>"))
        }
    }

    struct SpoofTables;
    impl Extension for SpoofTables {
        fn name(&self) -> &str {
            "tables"
        }
        fn inline_from_scan(&self) -> bool {
            true
        }
    }

    /// Wraps the canonical `tables()` extension and forwards all public
    /// metadata hooks — including `native_gfm_token()` — while omitting
    /// table parsing hooks. Non-delegable receiver-bound identity
    /// verification must reject promotion and preserve the wrapper's
    /// non-table output.
    struct SpoofDelegateTables(Arc<dyn Extension>);
    impl Extension for SpoofDelegateTables {
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        fn native_gfm_token(&self) -> Option<zmark_core::native_gfm::NativeGfmToken<'_>> {
            self.0.native_gfm_token()
        }
        fn name(&self) -> &str {
            self.0.name()
        }
        fn kinds(&self) -> Vec<zmark_core::extension::KindDecl> {
            self.0.kinds()
        }
        fn block_start_bytes(&self) -> Option<&[u8]> {
            self.0.block_start_bytes()
        }
        fn inline_from_scan(&self) -> bool {
            self.0.inline_from_scan()
        }
        fn stream_kinds(&self) -> Vec<String> {
            self.0.stream_kinds()
        }
        fn incremental(&self) -> zmark_core::extension::Incremental {
            self.0.incremental()
        }
    }

    let sample = "| h1 | h2 | h3 | h4 |\n| --- | :--- | :---: | ---: |\n| ~~strike~~ | a&#64;example.com | www.example.com | <script>x</script> |\n| a\\|b | a\\\\|b | |\n\n- [ ] open\n- [x] done\n- [ ] [x] quirky\n\n> - [x] quoted\n";

    // 1. Canonical GFM via `by_name("gfm")` and via individual constructors.
    let mut manual = Options::new();
    manual
        .extension(zmark_ext::tables())
        .extension(zmark_ext::strikethrough())
        .extension(zmark_ext::autolink())
        .extension(zmark_ext::tasklist())
        .extension(zmark_ext::tagfilter());

    let mut session = Session::new();
    for options in [gfm(), manual] {
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        let before = session.native_gfm_call_count();
        let html = session.to_html(sample, &options).expect("no limit");
        assert_eq!(html, tree_html(sample, &options));
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        assert!(
            session.native_gfm_call_count() > before,
            "canonical GFM must execute the promoted native path"
        );
    }

    // 2. Non-canonical registries must NOT activate the native path, yet
    // still match the tree path byte for byte.
    let mut reordered = Options::new();
    reordered
        .extension(zmark_ext::strikethrough())
        .extension(zmark_ext::tables())
        .extension(zmark_ext::autolink())
        .extension(zmark_ext::tasklist())
        .extension(zmark_ext::tagfilter());

    let mut subset = Options::new();
    subset
        .extension(zmark_ext::tables())
        .extension(zmark_ext::strikethrough())
        .extension(zmark_ext::autolink())
        .extension(zmark_ext::tasklist());

    let mut duplicate = gfm();
    duplicate.extension(zmark_ext::tagfilter());

    let mut spoofed = Options::new();
    spoofed
        .extension(Arc::new(SpoofTables))
        .extension(zmark_ext::strikethrough())
        .extension(zmark_ext::autolink())
        .extension(zmark_ext::tasklist())
        .extension(zmark_ext::tagfilter());

    let mut spoof_delegate = Options::new();
    spoof_delegate
        .extension(Arc::new(SpoofDelegateTables(zmark_ext::tables())))
        .extension(zmark_ext::strikethrough())
        .extension(zmark_ext::autolink())
        .extension(zmark_ext::tasklist())
        .extension(zmark_ext::tagfilter());

    let mut concrete_struct = Options::new();
    concrete_struct
        .extension(Arc::new(zmark_ext::tables::Tables))
        .extension(zmark_ext::strikethrough())
        .extension(zmark_ext::autolink())
        .extension(zmark_ext::tasklist())
        .extension(zmark_ext::tagfilter());

    let mut all = Options::new();
    for ext in zmark_ext::by_name("all").expect("all") {
        all.extension(ext);
    }

    // Adding a highlighter AFTER `Prepared` is already warmed must still
    // bypass the native path and invoke the highlighter.
    let mut highlighted = gfm();
    let _ = session.to_html("warm\n", &highlighted).expect("warm");
    highlighted.highlighter(Arc::new(DummyHighlighter));

    let mut ref_memo = gfm();
    ref_memo.reference_code_span_memo(true);

    for (label, opts, promoted_under_native_only, promoted_under_stage1) in [
        ("reordered", reordered, true, true),
        ("subset", subset, false, true),
        ("duplicate", duplicate, false, false),
        ("spoofed", spoofed, false, false),
        ("spoof_delegate", spoof_delegate, false, false),
        ("concrete_struct", concrete_struct, false, false),
        ("all", all, false, false),
        ("highlighted", highlighted, true, true),
        ("ref_memo", ref_memo, false, false),
    ] {
        let doc = "```rust\nlet x = 1;\n```\n\n| a |\n| - |\n| ~~b~~ |\n";
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        let before = session.native_gfm_call_count();
        let html = session.to_html(doc, &opts).expect("no limit");
        assert_eq!(html, tree_html(doc, &opts), "{label}");
        if label == "spoof_delegate" {
            assert!(
                !html.contains("<table>"),
                "delegating spoof wrapper must run its own non-table behavior: {html:?}"
            );
        }
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        {
            let expect_promoted = if zmark_core::native_gfm::HAS_STAGE1 {
                promoted_under_stage1
            } else {
                promoted_under_native_only
            };
            if expect_promoted {
                assert_eq!(
                    session.native_gfm_call_count(),
                    before + 1,
                    "{label} must activate native GFM"
                );
            } else {
                assert_eq!(
                    session.native_gfm_call_count(),
                    before,
                    "{label} must not activate native GFM"
                );
            }
        }
        #[cfg(not(all(feature = "native-gfm", not(target_family = "wasm"))))]
        let _ = (promoted_under_native_only, promoted_under_stage1);
    }

    // 3. Limits (`max_input_bytes`, `max_nesting`, `Options::safe()`) and
    // table padding-cap boundary (`padded > padding_limit(bytes)`).
    let mut capped = gfm();
    capped.max_input_bytes(5);
    assert!(session.to_html("123456", &capped).is_err());

    let mut safe_gfm = Options::safe();
    for ext in zmark_ext::by_name("gfm").expect("gfm") {
        safe_gfm.extension(ext);
    }
    let deep_nested = format!(
        "{}| a |\n{}| - |\n{}| b |\n",
        "> ".repeat(40),
        "> ".repeat(40),
        "> ".repeat(40)
    );
    assert_eq!(
        session.to_html(&deep_nested, &safe_gfm).expect("ok"),
        tree_html(&deep_nested, &safe_gfm)
    );

    // Table padding-cap edge case: 200 columns over 100 one-cell rows
    // exceeds `PADDING_FLOOR` (16,384) and triggers table close mid-input.
    let cols = 200usize;
    let mut padded_table = String::new();
    for i in 0..cols {
        padded_table.push_str(&format!("| h{i} "));
    }
    padded_table.push_str("|\n");
    for _ in 0..cols {
        padded_table.push_str("| - ");
    }
    padded_table.push_str("|\n");
    for i in 0..100 {
        padded_table.push_str(&format!("| r{i} |\n"));
    }
    assert_eq!(
        session.to_html(&padded_table, &safe_gfm).expect("ok"),
        tree_html(&padded_table, &safe_gfm)
    );

    // 4. Synthetic `tables_64k`, `prose_64k`, and `gfm_mark_100pct` parity.
    let mut tables_64k =
        String::from("| col0 | col1 | col2 | col3 |\n| --- | :--- | :---: | ---: |\n");
    while tables_64k.len() < 64 * 1024 {
        tables_64k.push_str("| alpha | beta\\|gamma | *emph* | a@example.com |\n");
    }
    let mut prose_64k = String::new();
    while prose_64k.len() < 64 * 1024 {
        prose_64k.push_str("Writing words with w and colons: wvw, what, when, where, why: see https://example.com/a and www.example.com.\n\n");
    }
    let mut gfm_mark_100pct = String::new();
    while gfm_mark_100pct.len() < 32 * 1024 {
        gfm_mark_100pct.push_str("Contact alice@example.com or a&#64;example.com with ~~deleted~~ and ~single~ and [skip@example.com](/u) and ![alt@example.com](/i.png).\n\n");
    }
    let opts = gfm();
    for (name, doc) in [
        ("tables_64k", &tables_64k),
        ("prose_64k", &prose_64k),
        ("gfm_mark_100pct", &gfm_mark_100pct),
    ] {
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        let before = session.native_gfm_call_count();
        let html = session.to_html(doc, &opts).expect("ok");
        assert_eq!(html, tree_html(doc, &opts), "{name}");
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        assert!(session.native_gfm_call_count() > before, "{name}");
    }
}

#[test]
fn native_gfm_matches_pr61_link_and_info_string_and_mixed_m31_autolink() {
    // PR #61 behavior fixes: link-in-link-after-bracket and
    // info-string-word-ends-at-any-whitespace.
    let inputs = strings(&[
        "[[a](b)[x]](c)\n",
        "[[a](b)[x]][r]\n\n[r]: /c\n",
        "```a&#10;b\ncode\n```\n",
        "```a&#12;b\ncode\n```\n",
        "```a\x0Cb\ncode\n```\n",
        "```a&NewLine;b\ncode\n```\n",
        "| h |\n| - |\n| [[a](b)[x]](c) |\n",
    ]);
    let options = gfm();
    assert_same(&inputs, &options);
    assert_eq!(
        tree_html("[[a](b)[x]](c)\n", &options),
        "<p>[<a href=\"b\">a</a>[x]](c)</p>\n"
    );
    assert_eq!(
        tree_html("```a&#10;b\ncode\n```\n", &options),
        "<pre><code class=\"language-a\">code\n</code></pre>\n"
    );

    // Mixed M31-eligible registry (gfm + highlight): CanonicalAutolink must
    // still advertise link_from_scan() / text_links() cleanly.
    let mut mixed = gfm();
    for ext in zmark_ext::by_name("highlight").expect("highlight built-in") {
        mixed.extension(ext);
    }
    let mixed_inputs = strings(&[
        "contact alice@example.com and ==marked== ~~strike~~\n",
        "entity alice&#64;example.com and ==marked==\n",
        "www.example.com and https://example.com/a\n",
        "| a | b |\n| - | - |\n| alice@example.com | ==hi== |\n",
    ]);
    assert_same(&mixed_inputs, &mixed);
}

#[test]
fn clean_cell_intraword_underscore_simple_leaf_and_swar_table_edge_cases() {
    let mut inputs = strings(&[
        // Intraword ASCII underscores (short < 16 B and long >= 16 B) vs flanking underscores.
        "mod_0_0\n\nregion_0_0\n\nfoo__bar\n\na_b_c_d_e_f_g_h_i_j_k_l_m\n",
        "_foo_\n\na_b_\n\n_a_b\n\na_ b_\n\na._b_c\n\ncaf\u{e9}_bar_baz\n\n_a_b_c_d_e_f_g_h_i_\n",
        "a_b *c*\n\na_b ~~c~~\n\na_b@example.com\n\na_b www.example.com\n\na_b > c\n\na_b \"q\"\n",
        // Whole-leaf single-construct fast paths (code spans, emphasis, strong, strike, links).
        "`mod_0_0`\n\n` a `\n\n`  `\n\n`a < b & c > \"d\"`\n\n``a``\n\n`a` `b`\n\n`a\nb`\n\n`alice@example.com`\n",
        "*active*\n\n**bold**\n\n~~gone~~\n\n*a_b*\n\n*a > b*\n\n*a \"b\"*\n\n*a* *b*\n\n***both***\n\n~~~triple~~~\n",
        "* a *\n\n*alice@example.com*\n\n*www.example.com*\n\n*https://example.com*\n\n**a*b**\n",
        "[ref](https://example.com/t0/r0)\n\n[]()\n\n[a]()\n\n[](https://example.com)\n\n[a_b](/u)\n\n[a > \"b\"](/u)\n",
        "[alice@example.com](https://example.com)\n\n[www.example.com](https://example.com)\n\n[a&#64;example.com](https://example.com)\n",
        "[x](javascript:alert(1))\n\n[x](data:text/html,hi)\n\n[x](data:image/png;base64,AA)\n",
        "[x](/a'b)\n\n[x](/a&amp;b)\n\n[x](/a(b)c)\n\n[x](<a b>)\n\n[x](/a \"title\")\n\n[a](b) [c](d)\n\n[*em*](/u)\n",
        // Table cell edge cases: intraword `_`, single-construct cells, trailing \x0B/\x0C,
        // empty cells, escaped pipes across 8/16/64-byte boundaries, and 16-byte row-end regression.
        "| h1 | h2 | h3 | h4 | h5 | h6 |\n|:---|:---:|---:|---:|:---|:---|\n\
         | mod_0_0 | `mod_0_0` | *active* | **strong** | ~~gone~~ | [ref](https://example.com/r0) |\n\
         | _emph_ | a_b_ | [alice@example.com](/u) | a > \"b\" | a&#64;example.com | region_0_0\x0B |\n\
         | a\\|b | c\\\\|d | \\|lead | trail\\| | | |\n\
         |\x0Bfoo|\x0Cbar| baz\x0C | qux\x0B | | |\n",
        " <plaintext>a | b\n-|-\n",
        "| | | | | | |\n|-|-|-|-|-|-|\n| | | | | | |\n",
        "para line 1\n| a | b |\n| - | - |\n| c | d |\n",
        "| a | b |   \n| - | - |\n| x | y |   \n",
        // Single-strike GFM marked-paragraph fast path & conservative fallback cases.
        "Marked paragraph contacting alice@example.com with ~~deprecated~~ paths across prose.\n",
        "Plain prefix ~~deprecated~~ plain suffix.\n",
        "Prefix > \"quoted\" alice@example.com ~~inner > \"q\" bob@example.com~~ suffix > \"end\".\n",
        "Prefix with www.example.com and ~~deprecated~~ and https://example.com/a.\n",
        "Prefix ~~one~~ middle ~~two~~ suffix.\n",
        "Prefix ~~~triple~~~ suffix and ~~mismatch~~~ and a~~adj~~b and ~~ a ~~.\n",
        "Prefix mod_0_0 ~~foo_bar~~ region_0_0 suffix.\n",
        // Unresolved reference links (tests diagnostics-suppressed one-call parity + recovery).
        "[missing] and [missing][ref] and [a [b] c] and [ok](/u) and [still-missing][]\n",
    ]);

    // Sweep escaped pipes and row lengths across every 8-, 16-, and 64-byte chunk boundary.
    for pad in [
        0usize, 1, 5, 6, 7, 8, 9, 14, 15, 16, 17, 31, 32, 62, 63, 64, 65, 80,
    ] {
        let prefix = "a".repeat(pad);
        inputs.push(format!(
            "| h0 | h1 |\n| - | - |\n| {prefix}\\|tail | {prefix} |\n"
        ));
        inputs.push(format!(
            "| h0 | h1 |\n| - | - |\n| {prefix}\\\\|tail | {prefix}_x |\n"
        ));
        inputs.push(format!("{prefix} | b\n-|-\n{prefix} | d\n"));
    }

    for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
        let mut opts = gfm();
        opts.raw_html(policy);
        assert_same(&inputs, &opts);
    }
}

/// Regression for quadratic suffix rescanning in `handle_text` when
/// every `ww` or `:/` bigram fails autolink matching under canonical
/// `native-gfm` (and `stage1`). Scaling 10x input must stay linear.
#[test]
fn native_gfm_failed_autolink_bigrams_scale_linearly() {
    use std::time::{Duration, Instant};

    let options = gfm();
    let mut session = Session::new();

    for (label, pattern) in [("repeated_w", "w"), ("repeated_colon_slash", ":/")] {
        let unit = pattern.len();
        let small = format!("{}\n", pattern.repeat(16_000 / unit));
        let large = format!("{}\n", pattern.repeat(160_000 / unit));

        // Parity check against the tree path on both sizes.
        let small_html = session.to_html(&small, &options).expect("small").to_owned();
        assert_eq!(small_html, tree_html(&small, &options), "{label} small");
        let large_html = session.to_html(&large, &options).expect("large").to_owned();
        assert_eq!(large_html, tree_html(&large, &options), "{label} large");

        let mut measure = |src: &str| -> Duration {
            let mut times = [Duration::ZERO; 3];
            for slot in &mut times {
                let start = Instant::now();
                let out = session.to_html(src, &options).expect("render");
                assert!(!out.is_empty());
                *slot = start.elapsed();
            }
            times.sort_unstable();
            times[1]
        };

        let t_small = measure(&small).max(Duration::from_micros(50));
        let t_large = measure(&large);
        let ratio = t_large.as_secs_f64() / t_small.as_secs_f64();
        assert!(
            ratio < 35.0,
            "{label} scaled super-linearly: 16KB={t_small:?}, 160KB={t_large:?} (ratio={ratio:.1}x)"
        );
    }
}

#[test]
fn dissolved_definition_paragraph_before_table_delimiter_matches_tree() {
    let raw_fuzz: &[u8] = &[
        0x5b, 0x11, 0x2d, 0x63, 0x5d, 0x3a, 0x3a, 0x5b, 0xc6, 0x5d, 0x5b, 0x5b, 0xc6, 0x21, 0x5b,
        0xc3, 0x5d, 0x5b, 0x5c, 0x00, 0x63, 0x5d, 0x5b, 0x3a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01, 0x2b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0xbb,
        0x00, 0x02, 0x01, 0x44, 0x2d, 0x0a, 0x2d, 0x2d, 0x0a, 0x36, 0x1e, 0x1e, 0xcd, 0x1e, 0x1e,
        0x1a, 0x36, 0x36, 0x36, 0x33, 0x33, 0x33, 0x33, 0x36, 0x21, 0x21, 0x5b, 0x41, 0x01, 0x3c,
        0x00, 0x0a, 0xbc, 0xff, 0xff, 0x25, 0x0b, 0x22, 0x0a, 0x3d, 0x22, 0x0a, 0x22, 0x0a, 0x2d,
        0x00, 0x0a, 0x3d, 0xff, 0xff, 0x25, 0x2b, 0x26, 0x23, 0x34, 0x3b, 0xf7, 0xff, 0xff, 0xff,
        0xff, 0x31, 0x80, 0x00, 0x00, 0x00, 0x26, 0xb7, 0x5b, 0x00, 0x26, 0xb7, 0x5b, 0x25, 0x5d,
        0x00, 0x25, 0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0x2d, 0x2d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xa0, 0x2d, 0x0a, 0x2d, 0x2d, 0x28,
        0x2d, 0x0a, 0x2d, 0xf5, 0xf5, 0xf5, 0xf5, 0xf5, 0xf5, 0x3d, 0xf5, 0xf5, 0xf5, 0x04, 0xf6,
        0xe1, 0x0a, 0xf5, 0xf5, 0xf5, 0xf5, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x4e, 0xf5,
        0xf5, 0xf5, 0x5b, 0x0c, 0xf2, 0xa2, 0xa4, 0x2d, 0x2d, 0xc3, 0x0c, 0x0c, 0x0c, 0x0c, 0x0c,
        0x0d, 0x0c, 0x0c, 0x0c, 0x0c, 0x2d, 0x2d, 0x2d, 0x0a, 0x2d, 0x2d, 0x09, 0xf5, 0x5c, 0x5c,
        0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x5c, 0x09, 0x2d, 0x2d, 0x2d, 0x2d, 0x2d,
        0x28, 0x2d, 0x0a, 0x2d, 0x2d, 0x09, 0x20, 0x20, 0x77, 0x09, 0x2b, 0x75, 0x71, 0x2d, 0x0a,
        0x2d, 0x2d, 0x2d, 0x01, 0x0a, 0x2d, 0xca, 0x2d, 0x09, 0x2d, 0x2d, 0x5c, 0x7c,
    ];
    let inputs = vec![
        "[c]:-\n-\n-|".to_owned(),
        "[c]:-\n--\nfoo\n-|-".to_owned(),
        "[c]:-\n--\n|a|b|\n|---|---|\n".to_owned(),
        "[c]:-\n=\nfoo\n-|".to_owned(),
        "[c]:-\n---\n".to_owned(),
        "[c]:-\n--\nfoo\r\x0c\x0c\x0c\x0c---\n".to_owned(),
        String::from_utf8_lossy(raw_fuzz).into_owned(),
    ];
    for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
        let mut options = gfm();
        options.raw_html(policy);
        assert_same(&inputs, &options);
    }
}
