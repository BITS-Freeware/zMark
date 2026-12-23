//! Positions an extension hands the parser in bytes or columns can
//! name a point inside a UTF-8 character. The parser must never act on
//! such a point: it would slice text inside a character, or give a node
//! a span that no exporter can turn into a line and column. A count can
//! also reach far past the end of the line, and must cost no more than
//! the line. Each case here was found by fuzzing the host boundary and
//! the package loader.

use std::sync::Arc;
use zmark_core::Document;
use zmark_core::arena::NodeId;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    BlockContinueCtx, BlockStartCtx, ContinueOutcome, Extension, InlineBracketCtx,
    InlineTriggerCtx, KindDecl, Options, RenderedChild,
};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;

fn options_with(extension: impl Extension + 'static) -> Options {
    let mut options = Options::new();
    options.extension(Arc::new(extension));
    options
}

/// Every node's span, in document order, with its kind.
fn spans(document: &Document<'_>) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = vec![document.root];
    while let Some(id) = stack.pop() {
        let span = document.arena.span(id);
        out.push((
            format!("{:?}", document.arena.kind(id)),
            span.start,
            span.end,
        ));
        stack.extend(document.arena.children(id).iter().rev().copied());
    }
    out
}

/// Asserts that every span lies within `source` on character
/// boundaries.
fn assert_spans_on_boundaries(source: &str, document: &Document<'_>) {
    for (kind, start, end) in spans(document) {
        assert!(
            start <= end
                && end <= source.len()
                && source.is_char_boundary(start)
                && source.is_char_boundary(end),
            "{kind} has span {start}..{end}, not on {source:?}'s character boundaries"
        );
    }
}

/// The span of the first text node holding exactly `text`.
fn text_span(document: &Document<'_>, text: &str) -> (usize, usize) {
    let mut stack: Vec<NodeId> = vec![document.root];
    while let Some(id) = stack.pop() {
        if let Node::Text(found) = document.arena.kind(id) {
            if found == text {
                let span = document.arena.span(id);
                return (span.start, span.end);
            }
        }
        stack.extend(document.arena.children(id).iter().rev().copied());
    }
    panic!("no text node {text:?}");
}

/// Scans a delimiter run at each of its trigger bytes and offers it to
/// the emphasis machinery, like a declarative inline span.
struct Triggers(&'static [u8]);

impl Extension for Triggers {
    fn name(&self) -> &str {
        "triggers"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "span".to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        self.0
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let run = ctx.scan_run();
        ctx.push_delim(&run, "span");
    }
}

#[test]
fn a_non_ascii_trigger_byte_never_triggers() {
    // 0xC3 is the first byte of `é`. Scanning a delimiter run from it
    // ended the run inside the character and panicked slicing it.
    let options = options_with(Triggers(&[0xC3, 0xA9, b'%']));
    for source in ["\u{e9}\u{e9}x\u{e9}\u{e9}\n", "a \u{e9}b\u{e9} %c%\n"] {
        let document = parse_with(source, &options);
        assert_spans_on_boundaries(source, &document);
        let html = render_with(&document, &options);
        assert!(html.contains('\u{e9}'), "{html}");
    }
    // The ASCII trigger beside them still works.
    let html = render_with(&parse_with("%c%\n", &options), &options);
    assert!(!html.contains('%'), "{html}");
}

/// Opens a `box` at a line starting with `marker`, after `skip` bytes
/// of it, keeping the rest of the line as the box's first paragraph.
struct Boxer {
    marker: &'static [u8],
    skip: usize,
}

impl Extension for Boxer {
    fn name(&self) -> &str {
        "boxer"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "box".to_owned(),
            container: true,
            inline_text: false,
            attrs: Vec::new(),
        }]
    }

    fn contains_blocks(&self) -> bool {
        true
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.line().starts_with(self.marker) {
            ctx.seek_content(self.skip);
            ctx.open_extension_keep_rest("box".to_owned(), Box::new(()));
        }
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        // One column of prefix, which a multi-byte character fills.
        if ctx.line().starts_with(self.marker) {
            ctx.consume_cols(1);
            ContinueOutcome::Continue
        } else {
            ContinueOutcome::Close
        }
    }

    fn render(
        &self,
        _: &zmark_core::extension::ExtNode,
        children: &[RenderedChild<'_>],
        out: &mut String,
    ) {
        out.push_str("<box>");
        for child in children {
            out.push_str(&child.html);
        }
        out.push_str("</box>");
    }
}

#[test]
fn a_block_prefix_never_ends_inside_a_character() {
    // One byte into `é`: the rest of the line started with a stray
    // continuation byte, which became U+FFFD, and every span after it
    // was off.
    let options = options_with(Boxer {
        marker: "\u{e9}".as_bytes(),
        skip: 1,
    });
    let source = "\u{e9}x <y\n\u{e9}z\n";
    let document = parse_with(source, &options);
    assert_spans_on_boundaries(source, &document);
    assert_eq!(
        render_with(&document, &options),
        "<box><p>x &lt;y\nz</p>\n</box>"
    );
    assert_eq!(text_span(&document, "x <y"), (2, 6));
    assert_eq!(text_span(&document, "z"), (9, 10));
}

#[test]
fn a_block_prefix_over_a_nul_maps_back_to_the_source() {
    // The parser replaces a NUL with the three bytes of U+FFFD. Four
    // bytes into `\0\0` (as replaced) is inside the second
    // replacement; the prefix runs on to its end, and the content after
    // it starts at source offset 2, not 6.
    let options = options_with(Boxer {
        marker: "\u{fffd}".as_bytes(),
        skip: 4,
    });
    let source = "\0\0x <y\n";
    let document = parse_with(source, &options);
    assert_spans_on_boundaries(source, &document);
    assert_eq!(
        render_with(&document, &options),
        "<box><p>x &lt;y</p>\n</box>"
    );
    assert_eq!(text_span(&document, "x <y"), (2, 6));
}

/// Claims every `[`…`]` group, keeping its content's first `end`
/// bytes as the node's children.
struct Claimer {
    end: usize,
}

impl Extension for Claimer {
    fn name(&self) -> &str {
        "claimer"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "claimed".to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        ctx.claim_with_content("claimed".to_owned(), Vec::new(), self.end);
    }
}

#[test]
fn a_claim_never_cuts_a_decoded_character_reference() {
    // `&eacute;` decodes to the two bytes of `é` but spans eight source
    // bytes. A claim ending one byte in once kept the whole `é` outside
    // the node with the span of `&e`; a decoded cell cannot be cut, so
    // it stays literal after the node with its own full span.
    let source = "[&eacute;x]\n";
    let document = parse_with(source, &options_with(Claimer { end: 1 }));
    assert_spans_on_boundaries(source, &document);
    assert_eq!(text_span(&document, "\u{e9}"), (1, 9));
    assert_eq!(text_span(&document, "x"), (9, 10));
    // Undecoded text still splits where the claim ends.
    let source = "[abc]\n";
    let document = parse_with(source, &options_with(Claimer { end: 2 }));
    assert_eq!(text_span(&document, "ab"), (1, 3));
    assert_eq!(text_span(&document, "c"), (3, 4));
}

/// Answers every line starting with `@` with a count far past the end
/// of any line, as a host can (the C ABI's counts are `u32`).
struct Greedy {
    count: usize,
}

impl Extension for Greedy {
    fn name(&self) -> &str {
        "greedy"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![
            KindDecl {
                kind: "box".to_owned(),
                container: true,
                inline_text: false,
                attrs: Vec::new(),
            },
            KindDecl {
                kind: "tag".to_owned(),
                container: true,
                inline_text: true,
                attrs: Vec::new(),
            },
        ]
    }

    fn contains_blocks(&self) -> bool {
        true
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        match ctx.line() {
            [b'@', b'@', ..] => {
                ctx.seek_content(self.count);
                ctx.open_extension_keep_rest("box".to_owned(), Box::new(()));
            }
            [b'@', ..] => ctx.consume(self.count),
            _ => {}
        }
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        if ctx.line().starts_with(b">") {
            ctx.consume_cols(self.count);
            ContinueOutcome::Continue
        } else {
            ContinueOutcome::Close
        }
    }

    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        ctx.claim_with_content("tag".to_owned(), Vec::new(), self.count);
    }

    fn render(
        &self,
        node: &zmark_core::extension::ExtNode,
        children: &[RenderedChild<'_>],
        out: &mut String,
    ) {
        out.push_str(&format!("<{}>", node.kind));
        for child in children {
            out.push_str(&child.html);
        }
        out.push_str(&format!("</{}>", node.kind));
    }
}

/// Parses and renders `source` on another thread, failing if that takes
/// longer than `limit`.
fn render_within(source: &'static str, extension: Greedy, limit: std::time::Duration) -> String {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let options = options_with(extension);
        let document = parse_with(source, &options);
        assert_spans_on_boundaries(source, &document);
        let _ = done.send(render_with(&document, &options));
    });
    finished
        .recv_timeout(limit)
        .expect("parsing took as long as the count, not the line")
}

#[test]
fn a_count_past_the_line_costs_no_more_than_the_line() {
    // A count stops at the end of the line it counts on: each line
    // here is taken whole, and the claim keeps the whole content. The
    // block-start consume once stepped once per unit of the count, so
    // a host that answered `u32::MAX` held the parser for seconds on a
    // short line (found by the host-boundary fuzzer), and `usize::MAX`
    // held it for ever.
    let source = "@ a\n\n[b] c\n\n@@ d\n> e\n";
    let limit = std::time::Duration::from_secs(10);
    for count in [usize::MAX, u32::MAX as usize] {
        let html = render_within(source, Greedy { count }, limit);
        assert_eq!(html, "<p><tag>b</tag> c</p>\n<box></box>", "count {count}");
    }
}

/// What a [`Counter`] does at its trigger byte, with counts that end
/// inside the character after (or before) it.
#[derive(Clone, Copy)]
enum Count {
    /// `emit_node(2, ..)`: the trigger and one byte of the character.
    Node,
    /// `emit_text(2, ..)`.
    Text,
    /// `emit_link(0, 2, ..)`.
    Link,
    /// `emit_link(1, 1, ..)`: one byte back, into the character before.
    LinkBack,
}

/// Consumes a byte count from `@` that splits a two-byte character.
struct Counter(Count);

impl Extension for Counter {
    fn name(&self) -> &str {
        "counter"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "tag".to_owned(),
            container: false,
            inline_text: false,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"@"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        match self.0 {
            Count::Node => ctx.emit_node(2, "tag", Vec::new()),
            Count::Text => ctx.emit_text(2, "X".to_owned()),
            Count::Link => ctx.emit_link(0, 2, "/u".to_owned()),
            Count::LinkBack => ctx.emit_link(1, 1, "/u".to_owned()),
        }
    }
}

#[test]
fn a_byte_count_from_a_trigger_never_ends_inside_a_character() {
    // The host boundary's `inline-trigger` node decision reached
    // `emit_node` with an end inside a character, and the next text
    // scan panicked slicing there. A count runs on to the end of the
    // character it ends inside, as `consume` does.
    for (count, expected) in [
        // The node has no render hook, so it renders nothing.
        (Count::Node, "<p>a  b</p>\n"),
        (Count::Text, "<p>a X b</p>\n"),
        (Count::Link, "<p>a <a href=\"/u\">@\u{e9}</a> b</p>\n"),
    ] {
        let options = options_with(Counter(count));
        let source = "a @\u{e9} b\n";
        let document = parse_with(source, &options);
        assert_spans_on_boundaries(source, &document);
        assert_eq!(render_with(&document, &options), expected);
    }
    // A rewind into the character before the trigger takes all of it;
    // the count of one after it takes the trigger byte.
    let options = options_with(Counter(Count::LinkBack));
    let source = "a \u{e9}@x b\n";
    let document = parse_with(source, &options);
    assert_spans_on_boundaries(source, &document);
    assert_eq!(
        render_with(&document, &options),
        "<p>a <a href=\"/u\">\u{e9}@</a>x b</p>\n"
    );
}

/// A line a hook consumes whole leaves an empty line in the paragraph it
/// is in: the definitions on either side of it are both read, each with
/// its own span.
#[test]
fn definitions_around_a_line_a_hook_consumed_are_read() {
    let source = "[a]: /u\n@\n@\n[b]: /v\n@\n[c]: /w\nd\n";
    let options = options_with(Greedy { count: 3 });
    let document = parse_with(source, &options);
    let defs: Vec<&str> = document
        .defs
        .iter()
        .map(|def| &source[def.span.start..def.span.end])
        .collect();
    assert_eq!(defs, ["[a]: /u", "[b]: /v", "[c]: /w"]);
}
