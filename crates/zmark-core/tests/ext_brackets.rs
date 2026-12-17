//! Brackets an extension's trigger opens (`InlineTriggerCtx::open_bracket`):
//! the content between the marker and its `]` becomes one node's
//! children, parsed as Markdown across line breaks, as an inline note
//! `^[...]` needs.

use std::sync::Arc;
use zmark_core::arena::NodeId;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    ExtNode, Extension, InlineTriggerCtx, KindDecl, Options, RenderedChild,
};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;

/// `^[...]` becomes a `note` node with its content as children.
struct Notes;

impl Extension for Notes {
    fn name(&self) -> &str {
        "notes"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "note".to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        if ctx.rest_of_line().get(1) == Some(&b'[') {
            assert!(ctx.open_bracket(2, "note", Vec::new()));
        }
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        if node.kind == "note" {
            out.push_str("<note>");
            for child in children {
                out.push_str(&child.html);
            }
            out.push_str("</note>");
        }
    }
}

fn options() -> Options {
    let mut options = Options::new();
    options.extension(Arc::new(Notes));
    options
}

fn html(source: &str) -> String {
    let options = options();
    render_with(&parse_with(source, &options), &options)
}

#[test]
fn a_note_holds_markdown_across_lines() {
    assert_eq!(
        html("Soft ^[line one\nline two *em* `code`] here\n"),
        "<p>Soft <note>line one\nline two <em>em</em> <code>code</code></note> here</p>\n"
    );
}

#[test]
fn a_note_holds_links_and_brackets() {
    assert_eq!(
        html("a ^[see [x](/u) and [y]] b\n"),
        "<p>a <note>see <a href=\"/u\">x</a> and [y]</note> b</p>\n"
    );
    // A `]` right after the note is not a link's closing bracket.
    assert_eq!(html("^[a](/u)\n"), "<p><note>a</note>(/u)</p>\n");
}

#[test]
fn a_note_inside_a_link_stays_in_it() {
    assert_eq!(
        html("[a ^[b] c](/u)\n"),
        "<p><a href=\"/u\">a <note>b</note> c</a></p>\n"
    );
}

#[test]
fn emphasis_pairs_inside_or_outside_a_note_never_across_it() {
    assert_eq!(html("*a ^[b* c]\n"), "<p>*a <note>b* c</note></p>\n");
    assert_eq!(html("*a ^[b] c*\n"), "<p><em>a <note>b</note> c</em></p>\n");
}

#[test]
fn an_unclosed_note_stays_literal() {
    assert_eq!(html("a ^[b *c*\n"), "<p>a ^[b <em>c</em></p>\n");
    assert_eq!(html("a ^[b\n\nc]\n"), "<p>a ^[b</p>\n<p>c]</p>\n");
}

#[test]
fn notes_nest() {
    assert_eq!(
        html("^[a ^[b] c]\n"),
        "<p><note>a <note>b</note> c</note></p>\n"
    );
}

#[test]
fn a_note_spans_its_marker_through_its_bracket() {
    let source = "x ^[a\nb] y\n";
    let options = options();
    let document = parse_with(source, &options);
    let mut stack: Vec<NodeId> = vec![document.root];
    let mut found = None;
    while let Some(id) = stack.pop() {
        if matches!(document.arena.kind(id), Node::Extension(_)) {
            found = Some(id);
        }
        stack.extend(document.arena.children(id).iter().copied());
    }
    let note = found.expect("a note");
    let span = document.arena.span(note);
    assert_eq!(&source[span.start as usize..span.end as usize], "^[a\nb]");
}

#[test]
fn a_marker_not_ending_in_a_bracket_is_refused() {
    struct Bad;
    impl Extension for Bad {
        fn name(&self) -> &str {
            "bad"
        }
        fn inline_triggers(&self) -> &[u8] {
            b"^"
        }
        fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
            assert!(!ctx.open_bracket(1, "note", Vec::new()));
            assert!(!ctx.open_bracket(usize::MAX, "note", Vec::new()));
            assert!(!ctx.open_bracket(0, "note", Vec::new()));
        }
    }
    let mut options = Options::new();
    options.extension(Arc::new(Bad));
    assert_eq!(
        render_with(&parse_with("a ^[b]\n", &options), &options),
        "<p>a ^[b]</p>\n"
    );
}

#[test]
fn many_unclosed_markers_stay_linear() {
    let source = "^[a ".repeat(50_000);
    let start = std::time::Instant::now();
    let out = html(&source);
    assert!(out.starts_with("<p>^[a ^[a"));
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn a_note_alone_is_not_a_link_bracket() {
    use std::sync::Mutex;
    /// Notes, plus `@` recording what `in_bracket` says there.
    struct Probe(Arc<Mutex<Vec<bool>>>);
    impl Extension for Probe {
        fn name(&self) -> &str {
            "probe"
        }
        fn inline_triggers(&self) -> &[u8] {
            b"@"
        }
        fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
            self.0.lock().unwrap().push(ctx.in_bracket());
        }
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut options = options();
    options.extension(Arc::new(Probe(Arc::clone(&seen))));
    let _ = parse_with("^[a @ [b @ ^[c @]] @] @\n", &options);
    assert_eq!(*seen.lock().unwrap(), [false, true, true, false, false]);
}
