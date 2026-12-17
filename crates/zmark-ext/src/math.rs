//! Built-in inline math: `$…$` renders as an inline math span and
//! `$$…$$` as a display math span, with the parsed inline content as
//! the node's children.
//!
//! The semantics are the declarative tier's `[[inline_span]]` rules,
//! applied to the dollar delimiters, plus the shape decision 0047
//! records: a run of dollars pushes one delimiter tagged with the kind
//! its length selects — `math_inline` for a single dollar,
//! `math_display` for two or more — and a pair matches only when both
//! runs are the same byte and the same kind. That keeps `$` and `$$`
//! apart by construction: `$$$x$$$` is a display pair, `$x$` an inline
//! pair, and neither half of one can close the other.
//!
//! Inline `$…$` follows the tier's border guards exactly (`$ x$`,
//! `$5$`, `5$x$` and `$x $` stay literal; interior spaces are fine).
//! Display `$$` runs carry no border guards — the reference scanner
//! has none for two or more dollars — but the ordinary flanking rules
//! still gate them, so `$$ $$` stays literal. Spans may cross soft
//! breaks inside one paragraph (the `multiline` default), which is
//! what lets display math hold a multi-line body.

use zmark_core::extension::{Extension, InlineTriggerCtx, KindDecl, Name, Run, StreamNode};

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
        std::sync::Arc::new(Math)
    }
}

impl Extension for Math {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // Each block parses from its own lines: nothing carries between
        // blocks, and there is no post-processing pass.
        zmark_core::extension::Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // An inline delimiter only.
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
                inline_text: true,
                attrs: Vec::new(),
            },
            KindDecl {
                kind: Self::DISPLAY.to_owned(),
                container: false,
                inline_text: true,
                attrs: Vec::new(),
            },
        ]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"$"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let mut run: Run = ctx.scan_run();
        // One dollar is the inline kind; two or more are display, per
        // the shape decision 0047 records. The stack cell's kind is
        // what a matching run must agree on, so the pair never mixes.
        let kind = if run.length == 1 {
            Self::INLINE
        } else {
            Self::DISPLAY
        };
        if run.length == 1 && run.can_open && !math_open_allowed(ctx, run.length) {
            // The tier's border guards: an opener needs a non-space,
            // non-digit character right after the run and no digit
            // right before it; a closer needs a non-space character
            // right before it. The flanking verdicts already hold the
            // space halves (a left-flanking run is followed by a
            // non-space, a right-flanking one preceded by one, and the
            // line ends count as space), so only the digits remain. A
            // narrowed run must not match as the side the guard
            // declined.
            run.can_open = false;
        }
        if run.can_open || run.can_close {
            ctx.push_delim(&run, Name::from_static(kind));
        }
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec![Self::INLINE.to_owned(), Self::DISPLAY.to_owned()]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        match node.node().kind.as_str() {
            Self::INLINE => out.push_str("<span data-math-style=\"inline\">"),
            Self::DISPLAY => out.push_str("<span data-math-style=\"display\">"),
            _ => {}
        }
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        if matches!(node.node().kind.as_str(), Self::INLINE | Self::DISPLAY) {
            out.push_str("</span>");
        }
    }
}

/// The digit half of the inline math rule for an opening delimiter:
/// the character right after the run must not be a digit, nor the one
/// right before it — `$5$` and `5$x$` stay literal. That is the border
/// form of the rule that math content never starts with or follows a
/// digit. The space half (`$ x$`) is the flanking rule's.
fn math_open_allowed(ctx: &InlineTriggerCtx<'_, '_, '_, '_>, run_len: usize) -> bool {
    if ctx
        .rest_of_line()
        .first()
        .is_some_and(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    let before = ctx.line_prefix();
    match before.len().checked_sub(run_len + 1) {
        Some(at) => !before[at].is_ascii_digit(),
        None => true,
    }
}
