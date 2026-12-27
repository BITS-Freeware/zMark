//! Built-in smart typography: straight quotes become curly quotes, runs
//! of hyphens become en and em dashes, and three periods become an
//! ellipsis.
//!
//! The semantics are the reference implementation's smart punctuation
//! (`cmark --smart`), the shape its `smart_punct` tests pin:
//!
//! - `"` and `'` are one-byte delimiters with the emphasis flanking
//!   rules. A quote may open when it is left-flanking and either not
//!   right-flanking or right after `(` or `[`, but never right after
//!   `]` or `)`; it may close when it is right-flanking. A closing quote pairs with the nearest open
//!   quote of the same byte, which makes the opener a left quote and
//!   the closer a right quote. A closer with no opener is a right
//!   quote. Anything else keeps its unmatched default: a right single
//!   quote for `'`, which is the apostrophe, and a left double quote
//!   for `"` unless it could close. Emphasis may cross a quote pair.
//! - A run of two or more hyphens becomes dashes: em dashes when the
//!   length divides by three, en dashes when it divides by two, and
//!   otherwise em dashes followed by one or two en dashes. A single
//!   hyphen stays.
//! - Three periods become an ellipsis; one or two stay.
//!
//! Code spans, math, autolinks, raw HTML and link destinations are
//! never rewritten, because the inline parser consumes them before a
//! trigger byte is seen. Inside the nodes of loaded extensions, whose
//! content follows their own rules, a post-processing pass puts the
//! original characters back.

use zmark_core::extension::{Extension, Incremental, InlineTriggerCtx, TreeCtx};
use zmark_core::node::Node;

/// Left double quotation mark.
const LDQUO: &str = "\u{201C}";
/// Right double quotation mark.
const RDQUO: &str = "\u{201D}";
/// Left single quotation mark.
const LSQUO: &str = "\u{2018}";
/// Right single quotation mark, also the typographic apostrophe.
const RSQUO: &str = "\u{2019}";
/// En dash.
const NDASH: char = '\u{2013}';
/// Em dash.
const MDASH: char = '\u{2014}';
/// Horizontal ellipsis.
const HELLIP: &str = "\u{2026}";

/// The built-in smart typography extension.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SmartTypography;

impl SmartTypography {
    /// The extension's name.
    pub const NAME: &'static str = "smart_typography";

    /// Smart typography as a shared extension value.
    #[must_use]
    pub fn extension() -> std::sync::Arc<dyn Extension> {
        crate::canonical_stateless(SmartTypography)
    }
}

/// The dashes a run of `count` hyphens becomes, as the reference
/// splits it: em dashes first, then en dashes.
fn dashes(count: usize) -> String {
    let (em, en) = if count % 3 == 0 {
        (count / 3, 0)
    } else if count % 2 == 0 {
        (0, count / 2)
    } else if count % 3 == 2 {
        ((count - 2) / 3, 1)
    } else {
        ((count - 4) / 3, 2)
    };
    let mut out = String::with_capacity((em + en) * 3);
    out.extend(std::iter::repeat_n(MDASH, em));
    out.extend(std::iter::repeat_n(NDASH, en));
    out
}

/// Whether `text` holds only characters this extension produces.
fn is_replacement(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            matches!(
                c,
                '\u{201C}' | '\u{201D}' | '\u{2018}' | '\u{2019}' | NDASH | MDASH | '\u{2026}'
            )
        })
}

/// Whether `source` holds only bytes this extension replaces.
fn is_replaced_source(source: &str) -> bool {
    !source.is_empty()
        && source
            .bytes()
            .all(|b| matches!(b, b'"' | b'\'' | b'-' | b'.'))
}

impl Extension for SmartTypography {
    fn incremental(&self) -> Incremental {
        // The replacements are decided inside each block, and the
        // restoring pass reads only the block it rewrites.
        Incremental::BlockLocalPass
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // Inline replacements and a tree pass only.
        Some(&[])
    }

    fn name(&self) -> &str {
        Self::NAME
    }

    fn inline_triggers(&self) -> &[u8] {
        b"\"'-."
    }

    fn inline_trigger_follow(&self, byte: u8) -> &[u8] {
        // A dash needs a second hyphen and an ellipsis two more
        // periods; a quote is replaced wherever it stands.
        match byte {
            b'-' => b"-",
            b'.' => b"..",
            _ => &[],
        }
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        // Quotes, hyphens and periods are ordinary punctuation to the
        // emphasis flanking rules, as in the reference.
        &[]
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        match ctx.byte() {
            b'"' => {
                let run = ctx.scan_one();
                let unmatched = if run.can_close { RDQUO } else { LDQUO };
                ctx.push_quote(&run, LDQUO, RDQUO, unmatched);
            }
            b'\'' => {
                let run = ctx.scan_one();
                ctx.push_quote(&run, LSQUO, RSQUO, RSQUO);
            }
            b'-' => {
                let count = ctx
                    .rest_of_line()
                    .iter()
                    .take_while(|&&b| b == b'-')
                    .count();
                if count >= 2 {
                    ctx.emit_text(count, dashes(count));
                }
            }
            b'.' if ctx.rest_of_line().starts_with(b"...") => {
                ctx.emit_text(3, HELLIP.to_owned());
            }
            _ => {}
        }
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        // The kinds whose content is prose: those the other built-ins
        // declare. Every other extension node keeps its original
        // characters. (Math holds its source in an attribute and has
        // no text to restore.)
        let mut prose: Vec<String> = Vec::new();
        for extension in ctx.options.extensions() {
            let name = extension.name();
            if crate::BUILTIN_NAMES.contains(&name) {
                prose.extend(extension.kinds().into_iter().map(|decl| decl.kind));
            }
        }
        // Depth-first, carrying whether an enclosing node is literal.
        let mut stack = vec![(ctx.root, false)];
        while let Some((id, literal)) = stack.pop() {
            let literal = literal
                || matches!(ctx.arena.kind(id), Node::Extension(node) if !prose.iter().any(|kind| node.kind == *kind));
            if literal {
                if let Node::Text(text) = ctx.arena.kind(id) {
                    let span = ctx.arena.span(id);
                    if is_replacement(text) {
                        if let Some(original) = ctx.source.get(span.start..span.end) {
                            if is_replaced_source(original) {
                                ctx.arena
                                    .set_kind(id, Node::Text(original.to_owned().into()));
                            }
                        }
                    }
                }
            }
            for &child in ctx.arena.children(id) {
                stack.push((child, literal));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{dashes, is_replacement};

    #[test]
    fn hyphen_runs_split_as_the_reference_splits_them() {
        let cases = [
            (2, "\u{2013}"),
            (3, "\u{2014}"),
            (4, "\u{2013}\u{2013}"),
            (5, "\u{2014}\u{2013}"),
            (6, "\u{2014}\u{2014}"),
            (7, "\u{2014}\u{2013}\u{2013}"),
            (8, "\u{2013}\u{2013}\u{2013}\u{2013}"),
            (10, "\u{2013}\u{2013}\u{2013}\u{2013}\u{2013}"),
            (11, "\u{2014}\u{2014}\u{2014}\u{2013}"),
        ];
        for (count, expected) in cases {
            assert_eq!(dashes(count), expected, "{count} hyphens");
        }
    }

    #[test]
    fn a_replacement_holds_replaced_characters_alone() {
        for text in ["\u{2013}", "\u{2019}", "\u{201c}\u{2026}"] {
            assert!(is_replacement(text), "{text:?}");
        }
        for text in ["", "a", "\u{2013}a", "a\u{2013}", "--"] {
            assert!(!is_replacement(text), "{text:?}");
        }
    }
}
