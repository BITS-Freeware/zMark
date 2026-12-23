//! Update costs that must stay linear in the document's size. The
//! window search tries a boundary after each block that follows the
//! edit; an edit that keeps every boundary open (an unclosed fence, say)
//! would parse a longer window at each one without the cap on attempts,
//! which is quadratic. These are timing tests, so mutation runs skip
//! them by name (decision 0040).

use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_incremental::Editor;

/// Paragraphs before the edit, so the window starts mid-document.
const BEFORE: usize = 5;

fn paragraphs(n: usize) -> String {
    (0..n)
        .map(|index| format!("paragraph {index}\n\n"))
        .collect()
}

/// An update that opens a fence before `n` paragraphs.
fn update(n: usize) -> impl Fn() {
    let options = Options::new();
    let editor = Editor::new(options.clone());
    let old = format!("{}{}", paragraphs(BEFORE), paragraphs(n));
    let at = paragraphs(BEFORE).len();
    let new = format!("{}```\n{}", &old[..at], &old[at..]);
    move || {
        let previous = parse_with(&old, &options);
        let (document, spans) = editor.update(&previous, &old, &new);
        assert_eq!(spans.len(), 1);
        assert_eq!(document.arena.children(document.root).len(), BEFORE + 1);
    }
}

#[test]
fn an_edit_that_keeps_every_boundary_open_scales_linearly() {
    // kills (in a timing run): lib.rs `attempts += 1` with `*=`, which
    // took 10n from 0.3 s to 30 s, a ratio of 95
    zmark_testing::assert_linear("the window search", update(1_000), update(10_000));
}
