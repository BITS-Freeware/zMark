//! Built-in math: `$…$` renders as an inline math span, `$$…$$` as a
//! display math span, and lines between two `$$` fences as a display
//! math block. The content is TeX source, kept as written, as pandoc,
//! GitHub, comrak and micromark keep it: `$a*b*c$` holds `a*b*c`, not
//! emphasis (decision 0082, which replaces decision 0047's parsed
//! content).
//!
//! # Spans
//!
//! A span is found the way a code span is: a run of dollars opens, and
//! the next run of exactly as many dollars closes, anywhere in the rest
//! of the paragraph, so a span may cross soft breaks. One dollar is the
//! inline kind (`math_inline`), two or more the display kind
//! (`math_display`); `$$$x$$$` is a display span and a lone `$` inside
//! `$$a$b$$` is content. A backslash makes the byte after it content,
//! so `\$` does not close and stays in the TeX source, where it means
//! a dollar sign.
//!
//! A single dollar has border guards: no opener is followed by a space
//! or line ending, no closer follows one, and none opens before a digit
//! or after one, so `$ x$`, `$x $`, `$5$` and `5$x$` stay literal. A
//! display run has none, so `$$ x $$` is a span; it only has to hold
//! more than whitespace. A run that does not open stays literal as a
//! whole.
//!
//! # Blocks
//!
//! A line of two or more dollars alone, indented at most three columns,
//! opens a block (`math_block`, decision 0107), and may interrupt a
//! paragraph. The one exception is a line that closes a display span
//! the paragraph left open. Every line after it is TeX source, blank
//! lines and lines that look like Markdown blocks included, less the
//! opening fence's indentation. The block closes at the first line that
//! ends with an unescaped run of at least as many dollars, whatever is
//! before the run being the last of the source; without one it runs to
//! the end of its container, as a fenced code block does.
//!
//! The nodes hold the source in their `value` attribute and have no
//! children, so no pass (autolink, smart typography, an extension's
//! post-process hook) rewrites a formula.

use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode, Extension,
    InlineTriggerCtx, KindDecl, LookCtx, Name, StreamNode,
};
use zmark_core::node::Node;

/// The built-in math extension.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Math;

impl Math {
    /// The inline math kind's name.
    pub const INLINE: &'static str = "math_inline";
    /// The display math kind's name.
    pub const DISPLAY: &'static str = "math_display";
    /// The display math block kind's name.
    pub const BLOCK: &'static str = "math_block";

    /// Math as a shared extension value.
    #[must_use]
    pub fn extension() -> std::sync::Arc<dyn Extension> {
        crate::canonical_stateless(Math)
    }
}

/// An open math block.
struct BlockState {
    /// How many dollars the opening fence has.
    fence: usize,
    /// The opening fence's indentation, which its lines lose too.
    indent: usize,
    /// The source so far, each line followed by a line feed.
    source: Vec<u8>,
}

impl BlockState {
    /// Adds a line to the source, and returns whether it closes the
    /// block.
    fn take_line(&mut self, line: &[u8], indent: usize) -> bool {
        let last = before_closing_run(line, self.fence);
        let content = last.unwrap_or(line);
        // A closing fence alone on its line adds nothing to the source.
        if last.is_none() || !content.is_empty() {
            for _ in self.indent..indent {
                self.source.push(b' ');
            }
            self.source.extend_from_slice(content);
            self.source.push(b'\n');
        }
        last.is_some()
    }
}

/// The three kinds, every one childless and streamed.
const KINDS: [&str; 3] = [Math::INLINE, Math::DISPLAY, Math::BLOCK];

impl Extension for Math {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // Each block parses from its own lines: nothing carries between
        // blocks, and there is no post-processing pass.
        zmark_core::extension::Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // A block's opening fence.
        Some(b"$")
    }

    fn name(&self) -> &str {
        "math"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        KINDS
            .into_iter()
            .map(|kind| KindDecl {
                kind: kind.to_owned(),
                container: false,
                inline_text: false,
                attrs: vec!["value".to_owned()],
            })
            .collect()
    }

    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        !ctx.indented && fence_length(ctx.line).is_some()
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.indented() {
            return;
        }
        let Some(fence) = fence_length(ctx.line()) else {
            return;
        };
        if ctx
            .paragraph_text()
            .is_some_and(|text| leaves_display_open(text.as_bytes(), fence))
        {
            return;
        }
        let state = BlockState {
            fence,
            indent: ctx.indent(),
            source: Vec::new(),
        };
        // Nothing but spaces follows the fence, so the rest of the line
        // adds nothing to the block.
        ctx.open_extension_keep_rest(Name::from_static(Self::BLOCK), Box::new(state));
        ctx.seek_content(fence);
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        let line = ctx.line();
        let indent = ctx.indent();
        let Some(state) = ctx.state::<BlockState>() else {
            return ContinueOutcome::Close;
        };
        if state.take_line(line, indent) {
            return ContinueOutcome::CloseAndConsume;
        }
        // The line is the block's own, so it starts nothing.
        ctx.consume_cols(usize::MAX);
        ContinueOutcome::Continue
    }

    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        let Some(state) = state.downcast_mut::<BlockState>() else {
            return;
        };
        let mut source = std::mem::take(&mut state.source);
        source.pop();
        let source = String::from_utf8(source).unwrap_or_default();
        if let Node::Extension(node) = ctx.arena.kind_mut(ctx.node) {
            node.attrs
                .push((Name::from_static("value"), AttrValue::Str(source)));
        }
    }

    fn inline_triggers(&self) -> &[u8] {
        b"$"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let rest = ctx.rest_of_line();
        let length = rest.iter().take_while(|&&byte| byte == b'$').count();
        if length == 0 {
            return;
        }
        let kind = if length == 1 {
            Self::INLINE
        } else {
            Self::DISPLAY
        };
        let inline = length == 1;
        let opens = !inline
            || match rest.get(length) {
                // A run that ends its line is followed by a line ending.
                None | Some(b' ' | b'\t' | b'\n' | b'\r') => false,
                Some(&next) => math_open_allowed(ctx, next),
            };
        let span = if opens {
            ctx.literal_span(length, true, inline)
                .filter(|span| !span.content.trim_ascii().is_empty())
        } else {
            None
        };
        match span {
            Some(span) => {
                let value = AttrValue::Str(span.content.to_owned());
                ctx.emit_node(span.len, kind, vec![(Name::from_static("value"), value)]);
            }
            // The run stays literal as a whole, so no shorter run
            // starts inside it.
            None => ctx.emit_text(length, "$".repeat(length)),
        }
    }

    fn stream_kinds(&self) -> Vec<String> {
        KINDS.into_iter().map(str::to_owned).collect()
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        let node = node.node();
        if node.kind == Self::BLOCK {
            // The HTML a paragraph holding one display span has.
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("<p>");
        }
        out.push_str(if node.kind == Self::INLINE {
            "<span data-math-style=\"inline\">"
        } else {
            "<span data-math-style=\"display\">"
        });
        if let Some(value) = math_value(node) {
            zmark_core::basic_html::escape_html_into(out, value);
        }
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        out.push_str(if node.node().kind == Self::BLOCK {
            "</span></p>\n"
        } else {
            "</span>"
        });
    }
}

/// The length of a math block's opening fence: two or more dollars and
/// nothing after them but spaces and tabs. `line` starts at its first
/// byte that is not one.
fn fence_length(line: &[u8]) -> Option<usize> {
    let line = line.trim_ascii_end();
    (line.len() > 1 && trailing_run(line, b'$') == 0).then_some(line.len())
}

/// What comes before the run of at least `fence` dollars that ends
/// `line`, without the spaces before the run, or `None` when the line
/// does not close the block. A backslash escapes the run's first dollar.
fn before_closing_run(line: &[u8], fence: usize) -> Option<&[u8]> {
    let line = line.trim_ascii_end();
    let start = trailing_run(line, b'$');
    let slashes = start - trailing_run(&line[..start], b'\\');
    let escaped = slashes % 2;
    if line.len() - start < fence + escaped {
        return None;
    }
    Some(line[..start + escaped].trim_ascii_end())
}

/// Where the run of `byte` that ends `line` starts.
fn trailing_run(line: &[u8], byte: u8) -> usize {
    let mut start = line.len();
    while start > 0 && line[start - 1] == byte {
        start -= 1;
    }
    start
}

/// Whether a paragraph's text so far leaves a display span open that a
/// run of `fence` dollars closes, so the run ends the span rather than
/// open a block.
///
/// A line of dollars alone that is part of the paragraph closed a span,
/// or it had opened a block. So the text after the last one says it all,
/// and a paragraph of many such lines is read once, not once for each.
fn leaves_display_open(text: &[u8], fence: usize) -> bool {
    let unread: usize = text
        .rsplit(|&byte| byte == b'\n')
        .take_while(|line| fence_length(line.trim_ascii_start()).is_none())
        .map(|line| line.len() + 1)
        .sum();
    let text = &text[text.len().saturating_sub(unread)..];
    let mut open = 0;
    let mut at = 0;
    while at < text.len() {
        match text[at] {
            b'\\' => at += 2,
            b'$' => {
                let run = text[at..].iter().take_while(|&&byte| byte == b'$').count();
                at += run;
                if open == run {
                    open = 0;
                } else if open == 0 && run > 1 {
                    open = run;
                }
            }
            _ => at += 1,
        }
    }
    open == fence
}

/// A math node's TeX source, its `value` attribute.
fn math_value(node: &ExtNode) -> Option<&str> {
    node.attrs
        .iter()
        .find(|(name, _)| name.as_str() == "value")
        .and_then(|(_, value)| match value {
            AttrValue::Str(text) => Some(text.as_str()),
            _ => None,
        })
}

/// The digit guard of a single-dollar opener: the byte after the run
/// (`next`) must not be a digit, nor the byte before it, so `$5$` and
/// `5$x$` stay literal.
fn math_open_allowed(ctx: &InlineTriggerCtx<'_, '_, '_, '_>, next: u8) -> bool {
    !next.is_ascii_digit() && !ctx.preceding().is_some_and(|byte| byte.is_ascii_digit())
}
