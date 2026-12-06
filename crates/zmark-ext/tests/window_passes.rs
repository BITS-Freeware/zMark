//! The window passes of the whole-tree built-ins (decision 0068): when
//! the replaced blocks and the new ones agree on what a pass depends
//! on, the pass settles the new blocks alone and gives what the full
//! pass gives; otherwise it declines and writes nothing.
//!
//! Each test treats a whole document as the window: the previous
//! document is a full parse of `old`, the new blocks come from the
//! fragment parser (no pass has run over them), and the result is
//! compared with a full parse of `new`.

use std::sync::Arc;

use zmark_core::debug::print as dump_tree;
use zmark_core::extension::{Extension, Options, WindowCtx};
use zmark_core::parser::{Document, parse_fragment, parse_with};

fn options(extension: &Arc<dyn Extension>) -> Options {
    let mut options = Options::new();
    options.extension(extension.clone());
    options
}

/// Runs `extension`'s window pass over all of `new`, against a full
/// parse of `old`; returns its answer and the new document.
fn window<'a>(
    extension: &Arc<dyn Extension>,
    options: &Options,
    old: &str,
    new: &'a str,
) -> (bool, Document<'a>) {
    let previous = parse_with(old, options);
    let mut document = parse_fragment(new, options);
    let window = document.arena.children(document.root).to_vec();
    let replaced = previous.arena.children(previous.root).to_vec();
    let mut ctx = WindowCtx {
        arena: &mut document.arena,
        root: document.root,
        source: new,
        options,
        window: &window,
        previous: &previous.arena,
        replaced: &replaced,
    };
    let settled = extension.post_process_window(&mut ctx);
    (settled, document)
}

/// The tree and every node's attributes and owner, as one string.
fn shape(document: &Document<'_>) -> String {
    let mut out = dump_tree(&document.arena, document.root);
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        out.push_str(&format!(
            "{:?} {:?} {:?}\n",
            document.arena.kind(id),
            document.arena.attrs(id),
            document.arena.extension_of(id)
        ));
        stack.extend(document.arena.children(id).iter().rev());
    }
    out
}

#[test]
fn headings_with_the_same_slugs_take_the_replaced_identifiers() {
    let extension = zmark_ext::heading_identifiers();
    let options = options(&extension);
    // The duplicate gets `-1`; the text around the headings changes,
    // their slugs do not, and the second heading changes level.
    let old = "# Intro\n\nsome text\n\n## Intro\n\n> # Quoted *Head*\n";
    let new = "# Intro\n\nother words\n\n### Intro\n\n> # Quoted Head\n\nmore\n";
    let (settled, document) = window(&extension, &options, old, new);
    assert!(settled);
    assert_eq!(shape(&document), shape(&parse_with(new, &options)));
}

#[test]
fn a_changed_slug_declines_and_writes_nothing() {
    let extension = zmark_ext::heading_identifiers();
    let options = options(&extension);
    for (old, new) in [
        // The slug changes.
        ("# Intro\n\n# Other\n", "# Intro\n\n# Others\n"),
        // A heading appears.
        ("# Intro\n\ntext\n", "# Intro\n\n# text\n"),
        // A heading goes.
        ("# Intro\n\n# Other\n", "# Intro\n\nOther\n"),
    ] {
        let (settled, document) = window(&extension, &options, old, new);
        assert!(!settled, "{new:?}");
        assert_eq!(
            shape(&document),
            shape(&parse_fragment(new, &options)),
            "{new:?}"
        );
    }
}

#[test]
fn footnotes_with_the_same_labels_take_the_replaced_numbers() {
    let extension = zmark_ext::footnotes();
    let options = options(&extension);
    // Two references to one note, one to another, a nested definition
    // and an unreferenced one; only the prose changes.
    let old = "A[^b] and[^a] then[^b].\n\n[^a]: Note a.\n\n    [^n]: nested\n\n[^b]: Note b.\n\n[^u]: unused\n";
    let new = "Some[^b] text[^a] here[^b]!\n\n[^a]: Note A.\n\n    [^n]: nested\n\n[^b]: Note B.\n\n[^u]: unused\n";
    let (settled, document) = window(&extension, &options, old, new);
    assert!(settled);
    assert_eq!(shape(&document), shape(&parse_with(new, &options)));
}

#[test]
fn changed_footnote_labels_decline_and_write_nothing() {
    let extension = zmark_ext::footnotes();
    let options = options(&extension);
    for (old, new) in [
        // A reference changes its label.
        (
            "x[^a] y[^b]\n\n[^a]: A\n\n[^b]: B\n",
            "x[^b] y[^b]\n\n[^a]: A\n\n[^b]: B\n",
        ),
        // A reference appears.
        ("x[^a]\n\n[^a]: A\n", "x[^a] y[^a]\n\n[^a]: A\n"),
        // A definition goes.
        ("x[^a]\n\n[^a]: A\n\n[^b]: B\n", "x[^a]\n\n[^a]: A\n"),
        // The label's case changes: the same note, written differently.
        ("x[^a]\n\n[^a]: A\n", "x[^A]\n\n[^a]: A\n"),
        // A broken reference records a problem.
        ("x[^z]\n\n[^a]: A\n", "y[^z]\n\n[^a]: A\n"),
    ] {
        let (settled, document) = window(&extension, &options, old, new);
        assert!(!settled, "{new:?}");
        assert_eq!(
            shape(&document),
            shape(&parse_fragment(new, &options)),
            "{new:?}"
        );
    }
}
