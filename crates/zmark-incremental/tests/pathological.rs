//! Update costs that must stay linear in the document's size. The
//! window search tries a boundary after each block that follows the
//! edit; an edit that keeps every boundary open (an unclosed fence, say)
//! would parse a longer window at each one without the cap on attempts,
//! which is quadratic. These are timing tests, so mutation runs skip
//! them by name (decision 0040).

use std::time::{Duration, Instant};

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

/// The best of five timed updates that open a fence before `n`
/// paragraphs.
fn timed(n: usize) -> Duration {
    let options = Options::new();
    let editor = Editor::new(options.clone());
    let old = format!("{}{}", paragraphs(BEFORE), paragraphs(n));
    let at = paragraphs(BEFORE).len();
    let new = format!("{}```\n{}", &old[..at], &old[at..]);
    let previous = parse_with(&old, &options);
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let start = Instant::now();
        let (document, spans) = editor.update(&previous, &old, &new);
        best = best.min(start.elapsed());
        assert_eq!(spans.len(), 1);
        assert_eq!(document.arena.children(document.root).len(), BEFORE + 1);
    }
    best
}

#[test]
fn an_edit_that_keeps_every_boundary_open_scales_linearly() {
    // kills (in a timing run): lib.rs `attempts += 1` with `*=`, which
    // took 10n from 0.3 s to 30 s, a ratio of 95
    let small = timed(1_000);
    let big = timed(10_000);
    let ratio = big.as_secs_f64() / small.as_secs_f64().max(1e-6);
    assert!(
        ratio < 25.0,
        "the window search looks superlinear: {small:?} at n vs {big:?} at 10n (ratio {ratio:.1})"
    );
}
