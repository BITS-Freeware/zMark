//! A stretch of plain text is one text node, and an extension's
//! declarations keep its hooks away from the text they cannot act on.
//!
//! The inline scan stops at every byte that could begin a construct.
//! Where the byte began none, the text before it, the byte and the text
//! after it are one stretch of the source and make one node. Text the
//! parse changed (a decoded character reference, an escaped character)
//! stays a node of its own, so every text node either reads exactly as
//! the source bytes its span covers or is one decoded piece.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use zmark_core::arena::NodeId;
use zmark_core::extension::{BlockStartCtx, Extension, InlineTriggerCtx, Options};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::{Document, parse_document};

/// The first paragraph under the root.
fn paragraph(doc: &Document<'_>) -> NodeId {
    for &child in doc.arena.children(doc.root) {
        if matches!(doc.arena.kind(child), Node::Paragraph) {
            return child;
        }
    }
    panic!("no paragraph under the root");
}

/// The children of `id` as text and span, a break as its kind's name.
fn pieces(doc: &Document<'_>, id: NodeId) -> Vec<(String, (usize, usize))> {
    doc.arena
        .children(id)
        .iter()
        .map(|&child| {
            let span = doc.arena.span(child);
            let text = match doc.arena.kind(child) {
                Node::Text(text) => text.to_string(),
                Node::SoftBreak => "<soft>".to_owned(),
                Node::Emphasis => "<em>".to_owned(),
                Node::Link(_) => "<link>".to_owned(),
                other => format!("{other:?}"),
            };
            (text, (span.start, span.end))
        })
        .collect()
}

fn piece(text: &str, start: usize, end: usize) -> (String, (usize, usize)) {
    (text.to_owned(), (start, end))
}

#[test]
fn marks_that_begin_nothing_do_not_cut_the_text() {
    // An unmatched asterisk, an image marker without a bracket, a
    // bracket pair that is no link, an underscore inside a word, a
    // lone ampersand, a less-than sign and a backslash before a letter.
    let src = "a * b ! c [d] e_f & g < h \\i\n";
    let doc = parse_document(src);
    let para = paragraph(&doc);
    assert_eq!(pieces(&doc, para), [piece(&src[..src.len() - 1], 0, 28)]);
    // The one node borrows the source.
    let child = doc.arena.children(para)[0];
    assert!(matches!(
        doc.arena.kind(child),
        Node::Text(Cow::Borrowed(_))
    ));
}

#[test]
fn decoded_text_stays_a_node_of_its_own() {
    // A character reference and an escaped character are not the bytes
    // their spans cover: each keeps its node and its span, and the
    // plain text between them joins on either side only with itself.
    let src = "a [b &amp; c] \\* d_e\n";
    let doc = parse_document(src);
    assert_eq!(
        pieces(&doc, paragraph(&doc)),
        [
            piece("a [b ", 0, 5),
            piece("&", 5, 10),
            piece(" c] ", 10, 14),
            piece("*", 14, 16),
            piece(" d_e", 16, 20),
        ]
    );
}

#[test]
fn a_line_break_ends_a_stretch_and_a_container_holds_its_own() {
    // The trailing space of a line belongs to no node, so the text
    // before a soft break and the text after it never join; inside an
    // emphasis the leftover marks join the text they stand in.
    let src = "a ! \nb] *c_d [e* f\n";
    let doc = parse_document(src);
    let para = paragraph(&doc);
    assert_eq!(
        pieces(&doc, para),
        [
            piece("a !", 0, 3),
            piece("<soft>", 4, 5),
            piece("b] ", 5, 8),
            piece("<em>", 8, 16),
            piece(" f", 16, 18),
        ]
    );
    let emphasis = doc.arena.children(para)[3];
    assert_eq!(pieces(&doc, emphasis), [piece("c_d [e", 9, 15)]);
}

#[test]
fn joined_text_maps_through_a_container_prefix() {
    // In a block quote the second line's text sits after its marker;
    // each line's joined node covers that line's own bytes.
    let src = "> a ! b\n> c [d] e\n";
    let doc = parse_document(src);
    let quote = doc.arena.children(doc.root)[0];
    let para = doc.arena.children(quote)[0];
    assert_eq!(
        pieces(&doc, para),
        [
            piece("a ! b", 2, 7),
            piece("<soft>", 7, 8),
            piece("c [d] e", 10, 17),
        ]
    );
}

/// An inline extension that counts its hook's calls and takes nothing.
struct Counting {
    triggers: &'static [u8],
    follow: &'static [u8],
    calls: AtomicUsize,
}

impl Extension for Counting {
    fn name(&self) -> &str {
        "counting"
    }

    fn inline_triggers(&self) -> &[u8] {
        self.triggers
    }

    fn inline_trigger_follow(&self, _byte: u8) -> &[u8] {
        self.follow
    }

    fn inline_trigger(&self, _ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        self.calls.fetch_add(1, Ordering::Relaxed);
    }
}

fn counting(triggers: &'static [u8], follow: &'static [u8]) -> (Arc<Counting>, Options) {
    let extension = Arc::new(Counting {
        triggers,
        follow,
        calls: AtomicUsize::new(0),
    });
    let mut options = Options::new();
    options.extension(extension.clone());
    (extension, options)
}

#[test]
fn a_trigger_without_follow_bytes_fires_at_every_occurrence() {
    let (extension, options) = counting(b"w", b"");
    let src = "now we know www\n";
    let doc = parse_with(src, &options);
    assert_eq!(extension.calls.load(Ordering::Relaxed), 6);
    // The hook took nothing, so every `w` is literal text, and the
    // pieces the scan stopped at are one stretch again.
    assert_eq!(
        pieces(&doc, paragraph(&doc)),
        [piece("now we know www", 0, 15)]
    );
}

#[test]
fn a_trigger_fires_only_where_its_follow_bytes_are() {
    let (extension, options) = counting(b"w", b"ww.");
    let src = "now we know www.x and ww. and www\n";
    let doc = parse_with(src, &options);
    // Only the first `w` of `www.` has `ww.` after it.
    assert_eq!(extension.calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        pieces(&doc, paragraph(&doc)),
        [piece(&src[..src.len() - 1], 0, src.len() - 1)]
    );
}

#[test]
fn follow_bytes_are_looked_for_at_the_start_and_the_end_of_the_text() {
    let (extension, options) = counting(b"w", b"ww.");
    // At the very start, where no text run led up to the byte, and at
    // the end, where the text is too short to hold the follow bytes.
    parse_with("www.a\n", &options);
    assert_eq!(extension.calls.load(Ordering::Relaxed), 1);
    parse_with("a ww\n", &options);
    parse_with("www\n", &options);
    assert_eq!(extension.calls.load(Ordering::Relaxed), 1);
}

/// Two hooks on one byte: the byte is guarded only while every hook on
/// it declared follow bytes, and a hook that takes nothing leaves the
/// byte to the hook registered after it.
#[test]
fn a_byte_stays_guarded_only_while_every_hook_on_it_declares_follow_bytes() {
    let guarded = Arc::new(Counting {
        triggers: b"w",
        follow: b"ww.",
        calls: AtomicUsize::new(0),
    });
    let always = Arc::new(Counting {
        triggers: b"w",
        follow: b"",
        calls: AtomicUsize::new(0),
    });
    for order in [[0, 1], [1, 0]] {
        guarded.calls.store(0, Ordering::Relaxed);
        always.calls.store(0, Ordering::Relaxed);
        let both: [Arc<dyn Extension>; 2] = [guarded.clone(), always.clone()];
        let mut options = Options::new();
        for index in order {
            options.extension(both[index].clone());
        }
        parse_with("now www.x\n", &options);
        assert_eq!(guarded.calls.load(Ordering::Relaxed), 1, "{order:?}");
        assert_eq!(always.calls.load(Ordering::Relaxed), 4, "{order:?}");
    }
}

/// A block extension that records the first byte of every line its
/// start hook is asked about and opens nothing.
struct Asked {
    bytes: Option<&'static [u8]>,
    seen: std::sync::Mutex<Vec<u8>>,
}

impl Extension for Asked {
    fn name(&self) -> &str {
        "asked"
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        self.bytes
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        self.seen.lock().unwrap().push(ctx.line()[0]);
    }
}

fn asked(bytes: Option<&'static [u8]>, src: &str) -> String {
    let extension = Arc::new(Asked {
        bytes,
        seen: std::sync::Mutex::new(Vec::new()),
    });
    let mut options = Options::new();
    options.extension(extension.clone());
    let with = parse_with(src, &options);
    let without = parse_document(src);
    // A hook that opens nothing leaves the tree as it is without it.
    assert_eq!(
        zmark_core::debug::print(&with.arena, with.root),
        zmark_core::debug::print(&without.arena, without.root)
    );
    let seen = extension.seen.lock().unwrap();
    String::from_utf8(seen.clone()).unwrap()
}

#[test]
fn a_block_start_is_asked_only_about_the_lines_it_declared() {
    let src = "alpha\n:beta\n\n> gamma\n> :delta\n\n- :item\n  text\n\n    :code\n:last\n";
    // Without a declaration the hook sees every line that reaches the
    // extension starts: each line of text, and the indented line that
    // continues a paragraph or begins inside a list item.
    assert_eq!(asked(None, src), "a:g::t:");
    // With one it sees the lines that begin with the byte, in a
    // paragraph, a block quote and a list item alike.
    assert_eq!(asked(Some(b":"), src), "::::");
    // An extension that starts no blocks is never asked.
    assert_eq!(asked(Some(b""), src), "");
}
