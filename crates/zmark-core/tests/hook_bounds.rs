//! What a document can make the parser do through an extension's hooks:
//! the text a hook gets, the containers a line passes through, and the
//! text a hook may take back are all bounded by the document's length
//! (decision 0094).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    BlockContinueCtx, BlockStartCtx, ContinueOutcome, ExtNode, Extension, InlineBracketCtx,
    InlineTriggerCtx, KindDecl, LookCtx, Options, RenderedChild,
};
use zmark_core::parser::parse_with;

fn html(source: &str, options: &Options) -> String {
    render_with(&parse_with(source, options), options)
}

/// Writes a long text for `%`, and at `@` takes back what the option
/// says.
struct Rewriter {
    text: &'static str,
    back: usize,
}

impl Extension for Rewriter {
    fn name(&self) -> &'static str {
        "rewriter"
    }

    fn inline_triggers(&self) -> &[u8] {
        b"%@"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        if ctx.rest_of_line().starts_with(b"%") {
            ctx.emit_text(1, self.text.to_owned());
        } else {
            ctx.unput(self.back);
        }
    }
}

/// Text an extension wrote can be longer than the source it stands for:
/// taking back more of it than that source holds leaves the span empty,
/// not before its own start.
#[test]
fn taking_back_text_longer_than_its_source_keeps_the_span_whole() {
    for back in 1..=9 {
        let mut options = Options::new();
        options.extension(Arc::new(Rewriter {
            text: "expanded",
            back,
        }));
        let kept = &"expanded"[..8 - back.min(8)];
        assert_eq!(html("%@\n", &options), format!("<p>{kept}@</p>\n"));
        assert_eq!(
            html("*%@*\n", &options),
            format!("<p><em>{kept}@</em></p>\n")
        );
        let document = parse_with("%@\n", &options);
        for id in document.arena.iter() {
            let span = document.arena.span(id);
            assert!(span.start <= span.end && span.end <= 3, "{span:?}");
        }
    }
}

/// A delimiter run or a bracket that may still match keeps its text: the
/// match counts on it.
#[test]
fn taking_back_text_stops_at_an_open_delimiter() {
    let mut options = Options::new();
    options.extension(Arc::new(Rewriter {
        text: "",
        back: 100,
    }));
    for (source, expected) in [
        ("*a@b*\n", "<p><em>@b</em></p>\n"),
        ("***a@*** b\n", "<p><em><strong>@</strong></em> b</p>\n"),
        ("x [a@](/u)\n", "<p>x <a href=\"/u\">@</a></p>\n"),
        ("x ![a@](/u)\n", "<p>x <img src=\"/u\" alt=\"@\" /></p>\n"),
        ("a `b` c@\n", "<p>a <code>b</code>@</p>\n"),
    ] {
        assert_eq!(html(source, &options), expected, "{source:?}");
    }
}

/// Counts the bytes its bracket hook is offered.
#[derive(Default)]
struct Offers {
    bytes: AtomicUsize,
    groups: AtomicUsize,
}

struct Reader(Arc<Offers>);

impl Extension for Reader {
    fn name(&self) -> &'static str {
        "reader"
    }

    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        if let Some(content) = ctx.content() {
            self.0.bytes.fetch_add(content.len(), Ordering::Relaxed);
            self.0.groups.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Offers of a document of `depth` nested bracket groups.
fn offers(depth: usize) -> (usize, usize) {
    let seen = Arc::new(Offers::default());
    let mut options = Options::new();
    options.extension(Arc::new(Reader(Arc::clone(&seen))));
    let source = format!("{}x{}\n", "[".repeat(depth), "]".repeat(depth));
    let _ = parse_with(&source, &options);
    (
        seen.bytes.load(Ordering::Relaxed),
        seen.groups.load(Ordering::Relaxed),
    )
}

/// Nested groups are each offered with everything inside them, up to a
/// bound that no sensible text meets.
#[test]
fn nested_bracket_groups_are_offered_within_a_bound() {
    assert_eq!(offers(60).1, 60, "every group of a short text is offered");
    let (bytes, groups) = offers(20_000);
    assert!(groups > 60);
    assert!(
        bytes <= 16 * 40_002 + 4096,
        "{bytes} bytes offered from 40,002"
    );
}

/// `:::` opens a box that holds blocks, ends with its parent, and puts
/// no mark on the lines inside it.
struct Boxes;

impl Extension for Boxes {
    fn name(&self) -> &'static str {
        "boxes"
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

    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        ctx.line.starts_with(b":::")
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.line().starts_with(b":::") {
            ctx.open_extension("box", Box::new(()));
        }
    }

    fn try_continue(&self, _ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        ContinueOutcome::Continue
    }

    fn render(&self, _node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        out.push('{');
        for child in children {
            out.push_str(&child.html);
        }
        out.push('}');
    }
}

/// Containers that put no mark on their lines nest a hundred deep; a
/// further one's opening line is text.
#[test]
fn unmarked_containers_nest_up_to_a_limit() {
    let mut options = Options::new();
    options.extension(Arc::new(Boxes));
    let nested = |depth: usize| html(&(":::\n".repeat(depth) + "x\n"), &options);
    assert_eq!(
        nested(100),
        format!("{}<p>x</p>\n{}", "{".repeat(100), "}".repeat(100))
    );
    assert_eq!(
        nested(102),
        format!("{}<p>:::\n:::\nx</p>\n{}", "{".repeat(100), "}".repeat(100))
    );
    // The lines of a block quote carry its marks, so quotes neither
    // count nor lose their own depth to it.
    let quoted = "> ".repeat(150);
    assert_eq!(
        html(&format!("{quoted}:::\n{quoted}x\n"), &options),
        format!(
            "{}{{<p>x</p>\n}}\n{}",
            "<blockquote>\n".repeat(150),
            "</blockquote>\n".repeat(150)
        )
    );
}

/// A line that would open a box goes on with the paragraph of a quote
/// it left when the box has no room, by either limit: the look at the
/// line and the start that follows it answer alike.
#[test]
fn a_box_without_room_leaves_a_lazy_line_alone() {
    let mut options = Options::new();
    options.extension(Arc::new(Boxes));
    for (depth, room) in [(98, true), (99, true), (100, false)] {
        let out = html(&(":::\n".repeat(depth) + "> a\n:::\n"), &options);
        let inside = if room {
            "<blockquote>\n<p>a</p>\n</blockquote>\n{}"
        } else {
            "<blockquote>\n<p>a\n:::</p>\n</blockquote>\n"
        };
        assert_eq!(
            out,
            format!("{}{inside}{}", "{".repeat(depth), "}".repeat(depth)),
            "{depth} boxes"
        );
    }
    // The quote is the third container down, and the limit is three: a
    // box in its place fits, one more level does not.
    let html_at = |limit: usize| {
        let mut options = Options::new();
        options.extension(Arc::new(Boxes)).max_nesting(limit);
        html(":::\n:::\n> a\n:::\n", &options)
    };
    assert_eq!(html_at(3), "{{<blockquote>\n<p>a</p>\n</blockquote>\n{}}}");
    assert_eq!(html_at(2), "{{<p>&gt; a\n:::</p>\n}}");
}
/// Many opening lines take time in proportion to their number.
#[test]
fn many_unmarked_containers_scale_linearly() {
    let mut options = Options::new();
    options.extension(Arc::new(Boxes));
    let parse = |source: &str| drop(parse_with(source, &options));
    let (small, big) = (":::\n".repeat(2_000), ":::\n".repeat(20_000));
    zmark_testing::assert_linear("containers", || parse(&small), || parse(&big));
}
