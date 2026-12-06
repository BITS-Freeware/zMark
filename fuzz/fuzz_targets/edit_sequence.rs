//! Fuzz target: incremental updates against full parses. The first
//! byte picks the extension set (every built-in, the GFM set, or
//! none); the rest is split at 0xFF bytes into the starting document
//! and a sequence of edits. Each edit is two bytes of position, one
//! byte of length to delete, and the text to insert. After every edit
//! the editor's document must be the full parse's document, node for
//! node, with the same definitions and problems, and render the same
//! HTML.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_core::basic_html::render_with;
use zmark_core::debug::print as dump_tree;
use zmark_core::extension::Options;
use zmark_core::parser::{Document, parse_with};
use zmark_incremental::Editor;

fn options_for(pick: u8) -> Options {
    let mut options = Options::new();
    let set = match pick % 3 {
        0 => Some("all"),
        1 => Some("gfm"),
        _ => None,
    };
    if let Some(set) = set {
        for extension in zmark_ext::by_name(set).expect("the bundle exists") {
            options.extension(extension);
        }
    }
    options
}

/// The nearest character boundary at or before `at`.
fn boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// `text` with one edit applied, as an editor would make it.
fn edit(text: &str, bytes: &[u8]) -> String {
    let (head, insert) = bytes.split_at(bytes.len().min(3));
    let position = match head {
        [high, low, ..] => usize::from(*high) << 8 | usize::from(*low),
        [low] => usize::from(*low),
        [] => 0,
    };
    let start = boundary(text, position % (text.len() + 1));
    let delete = head.get(2).map_or(0, |&n| usize::from(n));
    let end = boundary(text, start + delete).max(start);
    let mut out = String::with_capacity(text.len() + insert.len());
    out.push_str(&text[..start]);
    out.push_str(&String::from_utf8_lossy(insert));
    out.push_str(&text[end..]);
    out
}

fn assert_same(actual: &Document<'_>, expected: &Document<'_>, source: &str) {
    assert_eq!(
        dump_tree(&actual.arena, actual.root),
        dump_tree(&expected.arena, expected.root),
        "the tree differs from a full parse of {source:?}"
    );
    let mut stack = vec![(actual.root, expected.root)];
    while let Some((a, e)) = stack.pop() {
        assert_eq!(actual.arena.kind(a), expected.arena.kind(e));
        assert_eq!(actual.arena.attrs(a), expected.arena.attrs(e));
        assert_eq!(actual.arena.extension_of(a), expected.arena.extension_of(e));
        assert_eq!(
            actual.arena.span(a),
            expected.arena.span(e),
            "span of {source:?}"
        );
        let a_kids = actual.arena.children(a);
        let e_kids = expected.arena.children(e);
        assert_eq!(a_kids.len(), e_kids.len());
        stack.extend(a_kids.iter().copied().zip(e_kids.iter().copied()));
    }
    assert_eq!(actual.defs, expected.defs, "definitions of {source:?}");
    assert_eq!(
        actual.link_defs, expected.link_defs,
        "definition map of {source:?}"
    );
    assert_eq!(actual.problems, expected.problems, "problems of {source:?}");
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    let mut parts = rest.split(|&b| b == 0xFF);
    let first = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
    let mut sources = vec![first];
    for bytes in parts.take(16) {
        let next = edit(sources.last().expect("a source"), bytes);
        sources.push(next);
    }
    let options = options_for(pick);
    let editor = Editor::new(options_for(pick));
    let mut previous = parse_with(&sources[0], &options);
    for pair in sources.windows(2) {
        let (old, new) = (&pair[0], &pair[1]);
        let (document, _spans) = editor.update(&previous, old, new);
        let full = parse_with(new, &options);
        assert_same(&document, &full, new);
        assert_eq!(
            render_with(&document, &options),
            render_with(&full, &options),
            "the HTML differs from a full parse of {new:?}"
        );
        previous = document;
    }
});
