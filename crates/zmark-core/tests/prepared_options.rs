//! The extensions' declarations are read once for a set of options and
//! kept with them (decision 0083): later parses and renders with the
//! same options do not ask again, while registering an extension or
//! setting an option value reads them afresh.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    ExtNode, Extension, InlineTriggerCtx, KindDecl, Options, RenderedChild,
};
use zmark_core::parser::parse_with;

/// `^[...]` becomes a `note` node, and every declaration hook counts
/// its calls.
#[derive(Default)]
struct Notes {
    asked: AtomicUsize,
}

impl Notes {
    fn ask(&self) {
        self.asked.fetch_add(1, Ordering::Relaxed);
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }
}

impl Extension for Notes {
    fn name(&self) -> &str {
        "notes"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.ask();
        vec![KindDecl {
            kind: "note".to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        self.ask();
        b"^"
    }

    fn inline_trigger_follow(&self, _byte: u8) -> &[u8] {
        self.ask();
        b"["
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        self.ask();
        Some(&[])
    }

    fn stream_kinds(&self) -> Vec<String> {
        self.ask();
        Vec::new()
    }

    fn render_kinds(&self) -> Vec<String> {
        self.ask();
        Vec::new()
    }

    fn filters_html(&self) -> bool {
        self.ask();
        false
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        ctx.open_bracket(2, "note", Vec::new());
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

fn html(source: &str, options: &Options) -> String {
    render_with(&parse_with(source, options), options)
}

const SOURCE: &str = "a ^[b *c*] d\n";
const NOTED: &str = "<p>a <note>b <em>c</em></note> d</p>\n";

#[test]
fn declarations_are_read_once_per_options() {
    let notes = Arc::new(Notes::default());
    let mut options = Options::new();
    options.extension(notes.clone());
    assert_eq!(html(SOURCE, &options), NOTED);
    let first = notes.asked();
    assert!(first > 0, "the first parse reads the declarations");
    for _ in 0..3 {
        assert_eq!(html(SOURCE, &options), NOTED);
    }
    assert_eq!(notes.asked(), first, "later parses and renders reuse them");
    // A clone shares what its original read.
    let copy = options.clone();
    assert_eq!(html(SOURCE, &copy), NOTED);
    assert_eq!(notes.asked(), first);
}

#[test]
fn registering_an_extension_reads_the_declarations_again() {
    let mut options = Options::new();
    assert_eq!(html(SOURCE, &options), "<p>a ^[b <em>c</em>] d</p>\n");
    let notes = Arc::new(Notes::default());
    options.extension(notes.clone());
    assert_eq!(html(SOURCE, &options), NOTED);
    assert!(notes.asked() > 0);
}

#[test]
fn a_clone_given_another_extension_leaves_its_original_alone() {
    let mut plain = Options::new();
    assert_eq!(html(SOURCE, &plain), "<p>a ^[b <em>c</em>] d</p>\n");
    let mut noted = plain.clone();
    noted.extension(Arc::new(Notes::default()));
    assert_eq!(html(SOURCE, &noted), NOTED);
    assert_eq!(html(SOURCE, &plain), "<p>a ^[b <em>c</em>] d</p>\n");
    // And the other way around: the original registers one later.
    plain.extension(Arc::new(Notes::default()));
    assert_eq!(html(SOURCE, &plain), NOTED);
}
