//! Built-in inline math: `$…$` renders as an inline math span and
//! `$$…$$` as a display math span. The content between the dollar runs
//! is TeX source, kept as written, as pandoc, GitHub, comrak and
//! micromark keep it: `$a*b*c$` holds `a*b*c`, not emphasis
//! (decision 0082, which replaces decision 0047's parsed content).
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
//! The border guards: no opener is followed by a space or line ending,
//! and no closer follows one, so `$ x$`, `$x $` and `$$ x $$` stay
//! literal. A single dollar also does not open before a digit or after
//! one, so `$5$` and `5$x$` stay literal. A run that does not open
//! stays literal as a whole.
//!
//! The node holds the source in its `value` attribute and has no
//! children, so no pass (autolink, smart typography, an extension's
//! post-process hook) rewrites a formula.

use zmark_core::extension::{
    AttrValue, ExtNode, Extension, InlineTriggerCtx, KindDecl, Name, StreamNode,
};

/// The built-in math extension.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Math;

impl Math {
    /// The inline math kind's name.
    pub const INLINE: &'static str = "math_inline";
    /// The display math kind's name.
    pub const DISPLAY: &'static str = "math_display";

    /// Math as a shared extension value.
    #[must_use]
    pub fn extension() -> std::sync::Arc<dyn Extension> {
        crate::canonical_stateless(Math)
    }
}

impl Extension for Math {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // Each block parses from its own lines: nothing carries between
        // blocks, and there is no post-processing pass.
        zmark_core::extension::Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // An inline span only.
        Some(&[])
    }

    fn name(&self) -> &str {
        "math"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![
            KindDecl {
                kind: Self::INLINE.to_owned(),
                container: false,
                inline_text: false,
                attrs: vec!["value".to_owned()],
            },
            KindDecl {
                kind: Self::DISPLAY.to_owned(),
                container: false,
                inline_text: false,
                attrs: vec!["value".to_owned()],
            },
        ]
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
        let opens = match rest.get(length) {
            None | Some(b' ' | b'\t' | b'\n' | b'\r') => false,
            // A run that ends its line is followed by a line ending.
            Some(_) => length > 1 || math_open_allowed(ctx, rest[length]),
        };
        let span = if opens {
            ctx.literal_span(length, true, true)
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
        vec![Self::INLINE.to_owned(), Self::DISPLAY.to_owned()]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        let node = node.node();
        let style = match node.kind.as_str() {
            Self::INLINE => "inline",
            Self::DISPLAY => "display",
            _ => return,
        };
        out.push_str("<span data-math-style=\"");
        out.push_str(style);
        out.push_str("\">");
        if let Some(value) = math_value(node) {
            zmark_core::basic_html::escape_html_into(out, value);
        }
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        if matches!(node.node().kind.as_str(), Self::INLINE | Self::DISPLAY) {
            out.push_str("</span>");
        }
    }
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
