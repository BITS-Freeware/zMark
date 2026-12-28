//! Display math blocks (decision 0107), beyond the examples in
//! `spec/math.md`: what they leave alone, who gets a fence line first,
//! line endings, spans, and the one-call path.

use std::sync::Arc;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, ContinueOutcome, ExtNode, Extension, KindDecl,
    Options, RenderedChild,
};
use zmark_core::node::Node;
use zmark_core::parser::{parse_document, parse_with};

fn options(extensions: &[Arc<dyn Extension>]) -> Options {
    let mut options = Options::new();
    for extension in extensions {
        options.extension(extension.clone());
    }
    options
}

fn html(src: &str, extensions: &[Arc<dyn Extension>]) -> String {
    let options = options(extensions);
    let out = render_with(&parse_with(src, &options), &options);
    assert_eq!(
        zmark_core::to_html(src, &options).expect("no size limit"),
        out,
        "one call and the tree give the same HTML for {src:?}"
    );
    out
}

const BLOCK: &str = "$$\nE = mc^2\n$$\n";

/// Without the extension, dollar fences are paragraph text, as before.
#[test]
fn nothing_changes_without_the_extension() {
    let document = parse_document(BLOCK);
    assert_eq!(
        zmark_core::basic_html::render(&document),
        "<p>$$\nE = mc^2\n$$</p>\n"
    );
    assert_eq!(
        html(BLOCK, &[zmark_ext::highlight()]),
        "<p>$$\nE = mc^2\n$$</p>\n"
    );
}

/// A host's own block between `$$` fences.
struct HostMath;

impl Extension for HostMath {
    fn name(&self) -> &str {
        "host_math"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "host_math".to_owned(),
            container: false,
            inline_text: false,
            attrs: Vec::new(),
        }]
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.line() == b"$$" {
            ctx.open_extension("host_math", Box::new(()));
        }
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        if ctx.line() == b"$$" {
            return ContinueOutcome::CloseAndConsume;
        }
        ctx.consume_cols(usize::MAX);
        ContinueOutcome::Continue
    }

    fn render(&self, _: &ExtNode, _: &[RenderedChild<'_>], out: &mut String) {
        out.push_str("<host-math>\n");
    }
}

/// A fence line goes to the first registered extension that takes it,
/// as every block start does, so a host's `$$` block keeps its lines
/// when the host registers it first.
#[test]
fn the_first_registered_extension_takes_a_fence() {
    let host: Arc<dyn Extension> = Arc::new(HostMath);
    assert_eq!(
        html(BLOCK, &[host.clone(), zmark_ext::math()]),
        "<host-math>\n"
    );
    assert_eq!(
        html(BLOCK, &[zmark_ext::math(), host]),
        "<p><span data-math-style=\"display\">E = mc^2</span></p>\n"
    );
}

/// The lines join with line feeds whatever ended them, a NUL becomes
/// U+FFFD as everywhere, and indentation past the fence's stays, tabs
/// as the columns they reach.
#[test]
fn line_endings_nuls_and_tabs() {
    let math = [zmark_ext::math()];
    let expected = "<p><span data-math-style=\"display\">a\n\nb</span></p>\n";
    for ending in ["\n", "\r\n", "\r"] {
        let source = ["$$", "a", "", "b", "$$", ""].join(ending);
        assert_eq!(html(&source, &math), expected, "{ending:?}");
    }
    assert_eq!(
        html("$$\na\0é\n\tb\n$$", &math),
        "<p><span data-math-style=\"display\">a\u{fffd}é\n    b</span></p>\n"
    );
}

/// The node is a leaf with its source in `value`, and its span runs from
/// the opening fence through the last line the block took.
#[test]
fn the_node_and_its_span() {
    let options = options(&[zmark_ext::math()]);
    for (source, value, slice) in [
        ("x\n\n $$\n a\n$$ \n\ny\n", "a", "$$\n a\n$$ "),
        ("$$\na\nb $$\ny\n", "a\nb", "$$\na\nb $$"),
        ("$$\na\n\nb", "a\n\nb", "$$\na\n\nb"),
        ("$$", "", "$$"),
    ] {
        let document = parse_with(source, &options);
        let block = document
            .arena
            .children(document.root)
            .iter()
            .copied()
            .find(|&id| {
                matches!(document.arena.kind(id), Node::Extension(node) if node.kind == "math_block")
            })
            .expect("a math block");
        assert!(document.arena.children(block).is_empty());
        let Node::Extension(node) = document.arena.kind(block) else {
            unreachable!("found as an extension node");
        };
        assert_eq!(
            node.attrs,
            [("value".into(), AttrValue::Str(value.to_owned()))],
            "{source:?}"
        );
        let span = document.arena.span(block);
        assert_eq!(&source[span.start..span.end], slice, "{source:?}");
    }
}

/// A fence ends a table, as every other block start does.
#[test]
fn a_fence_ends_a_table() {
    let out = html(
        "| a |\n| - |\n| 1 |\n$$\nx\n$$\n",
        &[zmark_ext::tables(), zmark_ext::math()],
    );
    assert!(
        out.ends_with("</table>\n<p><span data-math-style=\"display\">x</span></p>\n"),
        "{out}"
    );
}

/// A list item whose last line closes a block does not end blank, for
/// any extension's block with a closing fence.
#[test]
fn a_closing_fence_leaves_a_list_tight() {
    let out = html("- $$\n  a\n  $$\n- b\n", &[Arc::new(HostMath)]);
    assert!(out.contains("<li>b</li>"), "{out}");
    let loose = html("- $$\n  a\n  $$\n\n- b\n", &[Arc::new(HostMath)]);
    assert!(loose.contains("<p>b</p>"), "{loose}");
}

/// An escaped dollar does not count toward a closing run or an open
/// span, and only a run of the span's own length closes it.
#[test]
fn escapes_and_run_lengths() {
    let math = [zmark_ext::math()];
    assert_eq!(
        html("$$\na \\$$\nb \\\\$$\nc\n", &math),
        "<p><span data-math-style=\"display\">a \\$$\nb \\\\</span></p>\n<p>c</p>\n"
    );
    assert_eq!(
        html("a \\$$\n$$\nb\n$$\n", &math),
        "<p>a $$</p>\n<p><span data-math-style=\"display\">b</span></p>\n"
    );
    // A line of dollars that closed a span leaves none open for the
    // next one.
    assert_eq!(
        html("a $$ b\n$$\nc\n$$\nd\n$$\n", &math),
        "<p>a <span data-math-style=\"display\"> b\n</span>\nc</p>\n\
         <p><span data-math-style=\"display\">d</span></p>\n"
    );
    assert_eq!(
        html("$$ a\n$$$\nb\n$$$\n", &math),
        "<p>$$ a</p>\n<p><span data-math-style=\"display\">b</span></p>\n"
    );
}
