//! A trigger byte is an ordinary character to the emphasis flanking
//! rules unless its extension declares it a skip byte (decision 0083).
//! A hook that declines leaves the text exactly as if no extension
//! were loaded; before, the flanking walk stepped over every trigger
//! byte, so a run after `^` read the space before it.

use std::sync::Arc;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{Extension, InlineTriggerCtx, Options};
use zmark_core::parser::parse_with;

/// Triggers on `^` and `$` and declines every time.
struct Declines;

impl Extension for Declines {
    fn name(&self) -> &str {
        "declines"
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^$"
    }

    fn inline_trigger(&self, _ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {}
}

/// Declines too, but declares its byte a skip byte, as an emphasis-like
/// extension does.
struct Skips;

impl Extension for Skips {
    fn name(&self) -> &str {
        "skips"
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^"
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        b"^"
    }

    fn inline_trigger(&self, _ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {}
}

fn html(source: &str, extension: Option<Arc<dyn Extension>>) -> String {
    let mut options = Options::new();
    if let Some(extension) = extension {
        options.extension(extension);
    }
    render_with(&parse_with(source, &options), &options)
}

#[test]
fn a_declined_trigger_keeps_plain_flanking() {
    for source in [
        "_a ^_ b\n",
        "*a $* b\n",
        "a _b ^_ c\n",
        "_US$_ b\n",
        "**x^** y\n",
        "^*a*\n",
        "*^ a*\n",
        "a^*b*\n",
    ] {
        assert_eq!(
            html(source, Some(Arc::new(Declines))),
            html(source, None),
            "{source:?}"
        );
    }
    assert_eq!(
        html("_a ^_ b\n", Some(Arc::new(Declines))),
        "<p><em>a ^</em> b</p>\n"
    );
}

#[test]
fn a_declared_skip_byte_is_stepped_over() {
    // The closer looks through `^` to the space, so it cannot close.
    assert_eq!(html("_a ^_ b\n", Some(Arc::new(Skips))), "<p>_a ^_ b</p>\n");
}
