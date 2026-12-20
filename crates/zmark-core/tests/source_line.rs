//! `BlockStartCtx::source_line`: a block start hook's line as a slice
//! of the source, which text nodes can borrow for the document's life.

use std::sync::{Arc, Mutex};
use zmark_core::extension::{BlockStartCtx, Extension, Options};
use zmark_core::parser::parse_with;

/// The hook's line, and the source line with where it sits in the
/// source when there is one.
type Seen = (Vec<u8>, Option<(String, usize)>);

/// Records what the hook sees on each line starting with `%`.
#[derive(Default)]
struct Lines {
    seen: Mutex<Vec<Seen>>,
}

impl Extension for Lines {
    fn name(&self) -> &str {
        "lines"
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        Some(b"%")
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let source = ctx
            .source_line()
            .map(|line| (line.to_owned(), ctx.line_offset()));
        self.seen
            .lock()
            .expect("never poisoned")
            .push((ctx.line().to_vec(), source));
    }
}

#[test]
fn the_source_line_is_the_line_where_the_source_has_it() {
    let lines = Arc::new(Lines::default());
    let mut options = Options::new();
    options.extension(lines.clone());
    let source = "%a | b\n\n> - %in a list\n\n%with\0nul\n";
    let _ = parse_with(source, &options);
    let seen = lines.seen.lock().expect("never poisoned");
    assert_eq!(seen.len(), 3, "{seen:?}");
    // Each line from its first content byte, container prefixes gone,
    // is the source's own bytes at the line's offset.
    for (line, borrowed) in &seen[..2] {
        let (text, offset) = borrowed.as_ref().expect("a source line");
        assert_eq!(text.as_bytes(), line.as_slice());
        assert_eq!(&source[*offset..offset + text.len()], text);
    }
    assert_eq!(seen[1].0, b"%in a list");
    // The parser wrote U+FFFD for the NUL: that line is not the source.
    assert_eq!(seen[2].0, "%with\u{FFFD}nul".as_bytes());
    assert!(seen[2].1.is_none());
}
