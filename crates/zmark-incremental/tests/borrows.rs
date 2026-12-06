//! What an updated document borrows (decision 0068): text nodes borrow
//! the source where they read exactly as it, and an update moves the
//! mounted nodes' borrows to the new source, so the returned document
//! points into no other text. A binding that keeps only the newest
//! source alive relies on it.

use std::borrow::Cow;

use zmark_core::extension::Options;
use zmark_core::node::Node;
use zmark_core::parser::{Document, parse_with};
use zmark_incremental::Editor;

/// Every borrowed payload of `document`, as byte ranges relative to
/// `source`'s start; `None` for one that points outside `source`.
fn borrows(document: &Document<'_>, source: &str) -> Vec<Option<(usize, usize)>> {
    let base = source.as_ptr() as usize;
    let mut found = Vec::new();
    let mut note = |text: &Cow<'_, str>| {
        if let Cow::Borrowed(slice) = text {
            let at = (slice.as_ptr() as usize).wrapping_sub(base);
            let inside = at <= source.len() && slice.len() <= source.len() - at;
            found.push(inside.then_some((at, at + slice.len())));
        }
    };
    for id in document.arena.iter() {
        match document.arena.kind(id) {
            Node::Text(text) | Node::CodeSpan(text) | Node::InlineHtml(text) => note(text),
            Node::CodeBlock(data) => {
                note(&data.literal);
                data.info.iter().for_each(&mut note);
            }
            Node::HtmlBlock(data) => note(&data.literal),
            Node::Link(data) => {
                note(&data.url);
                data.title.iter().for_each(&mut note);
                if let Some(reference) = &data.reference {
                    note(&reference.label);
                }
            }
            _ => {}
        }
    }
    for def in document
        .defs
        .iter()
        .map(|def| &def.def)
        .chain(document.link_defs.values())
    {
        note(&def.label);
        note(&def.destination);
        def.title.iter().for_each(&mut note);
    }
    found
}

fn options(set: &str) -> Options {
    let mut options = Options::new();
    if set != "core" {
        for extension in zmark_ext::by_name(set).expect("a built-in set") {
            options.extension(extension);
        }
    }
    options
}

const SOURCE: &str = "[x]: /url 'title'\n\n# Heading one\n\nFirst paragraph with *em*, <b>html</b> and [x].\n\n\
- item one\n- item two\n\nMiddle paragraph text.\n\n> quoted text\n\n\
```\ncode\n```\n\n| a | b |\n|---|---|\n| c | d |\n\nLast paragraph text.\n";

#[test]
fn a_parse_borrows_its_source_where_text_reads_as_written() {
    for set in ["core", "gfm", "all"] {
        let document = parse_with(SOURCE, &options(set));
        let found = borrows(&document, SOURCE);
        assert!(found.len() > 5, "{set}: text borrows the source");
        for (range, text) in found.iter().zip(std::iter::repeat(SOURCE)) {
            let (start, end) = range.expect("every borrow points into the source");
            assert!(text.is_char_boundary(start) && text.is_char_boundary(end));
        }
    }
}

#[test]
fn an_updated_document_borrows_only_the_new_source() {
    for set in ["core", "gfm", "all"] {
        let editor = Editor::new(options(set));
        // A chain of edits to the code block: each update mounts a prefix
        // and a tail from the previous document, which borrowed the
        // previous source.
        let mut sources = vec![SOURCE.to_owned()];
        for step in 0..4 {
            sources.push(SOURCE.replacen("code\n", &format!("code{step}\n"), 1));
        }
        let mut previous = parse_with(&sources[0], &options(set));
        for pair in sources.windows(2) {
            let (document, changed) = editor.update(&previous, &pair[0], &pair[1]);
            assert!(
                changed.first().is_some_and(|span| span.start > 0),
                "{set}: the update mounts a prefix: {changed:?}"
            );
            let tail = pair[1].find("| a |").expect("the table");
            assert!(
                borrows(&document, &pair[1])
                    .iter()
                    .flatten()
                    .any(|&(start, _)| start > tail),
                "{set}: the mounted tail borrows"
            );
            let found = borrows(&document, &pair[1]);
            assert!(found.len() > 5, "{set}: the update keeps borrowing");
            assert!(
                found.iter().all(Option::is_some),
                "{set}: a borrow points outside the new source"
            );
            assert_eq!(
                zmark_core::debug::print(&document.arena, document.root),
                zmark_core::debug::print(
                    &parse_with(&pair[1], &options(set)).arena,
                    parse_with(&pair[1], &options(set)).root
                ),
            );
            previous = document;
        }
    }
}

#[test]
fn an_in_place_update_borrows_only_the_new_source() {
    for set in ["core", "gfm", "all"] {
        let editor = Editor::new(options(set));
        let mut sources = vec![SOURCE.to_owned()];
        for step in 0..4 {
            sources.push(SOURCE.replacen("code\n", &format!("code{step}\n"), 1));
        }
        // An edit near the start too, so the moved tail is most of the
        // document.
        sources.push(sources[4].replacen("Heading one", "Heading 1", 1));
        let mut previous = parse_with(&sources[0], &options(set));
        for pair in sources.windows(2) {
            let (document, _) = editor.update_owned(previous, &pair[0], &pair[1]);
            let found = borrows(&document, &pair[1]);
            assert!(found.len() > 5, "{set}: the update keeps borrowing");
            assert!(
                found.iter().all(Option::is_some),
                "{set}: a borrow points outside the new source"
            );
            let fresh = parse_with(&pair[1], &options(set));
            assert_eq!(
                zmark_core::debug::print(&document.arena, document.root),
                zmark_core::debug::print(&fresh.arena, fresh.root),
            );
            previous = document;
        }
    }
}
