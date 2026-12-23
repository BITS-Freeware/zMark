//! What a block-start hook is told about the line and the block it
//! would open in, and where the blocks it makes sit in the source.

use std::sync::{Arc, Mutex};
use zmark_core::Document;
use zmark_core::arena::NodeId;
use zmark_core::extension::{
    BlockContinueCtx, BlockStartCtx, ContinueOutcome, Extension, KindDecl, Options,
};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::span::Span;

type StartCtx<'x, 'p, 'a, 'l, 'ext> = &'x mut BlockStartCtx<'p, 'a, 'l, 'ext>;

/// An extension with one block kind, `block`, whose start hook is a
/// closure.
struct Starts<F> {
    name: &'static str,
    bytes: Option<&'static [u8]>,
    contains_blocks: bool,
    start: F,
}

impl<F> Extension for Starts<F>
where
    F: Fn(StartCtx<'_, '_, '_, '_, '_>) + Send + Sync,
{
    fn name(&self) -> &str {
        self.name
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: self.name.to_owned(),
            container: true,
            inline_text: false,
            attrs: Vec::new(),
        }]
    }

    fn contains_blocks(&self) -> bool {
        self.contains_blocks
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        self.bytes
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        (self.start)(ctx);
    }

    fn try_continue(&self, _: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        ContinueOutcome::Continue
    }
}

fn hook<F>(name: &'static str, start: F) -> Starts<F>
where
    F: Fn(StartCtx<'_, '_, '_, '_, '_>) + Send + Sync,
{
    Starts {
        name,
        bytes: None,
        contains_blocks: false,
        start,
    }
}

/// Runs `look` in the start hook of every line of `source` that reaches
/// it, and returns what it saw.
fn seen<T: Send + 'static>(
    source: &str,
    look: impl Fn(StartCtx<'_, '_, '_, '_, '_>) -> T + Send + Sync + 'static,
) -> Vec<T> {
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = log.clone();
    let mut options = Options::new();
    options.extension(Arc::new(hook("look", move |ctx| {
        let saw = look(ctx);
        sink.lock().unwrap().push(saw);
    })));
    parse_with(source, &options);
    let mut log = log.lock().unwrap();
    std::mem::take(&mut *log)
}

/// The kind of `id`, an extension block's own.
fn kind_of(doc: &Document<'_>, id: NodeId) -> String {
    match doc.arena.kind(id) {
        Node::Extension(ext) => ext.kind.to_string(),
        other => other.kind_name().to_owned(),
    }
}

/// The kind of each child of `id`, with the source its span covers.
fn children<'s>(source: &'s str, doc: &Document<'_>, id: NodeId) -> Vec<(String, &'s str)> {
    doc.arena
        .children(id)
        .iter()
        .map(|&child| {
            let span = doc.arena.span(child);
            (kind_of(doc, child), &source[span.start..span.end])
        })
        .collect()
}

#[test]
fn each_byte_of_the_line_has_its_source_offset() {
    assert_eq!(
        seen(">  a\u{e9}\0b\r\n\ncd\n\n\0", |ctx| ctx
            .line_source_offsets()),
        [
            vec![3, 4, 5, 6, 6, 6, 7, 8],
            vec![11, 12, 13],
            vec![15, 15, 15, 16],
        ]
    );
}

#[test]
fn a_leaf_is_not_a_container_node() {
    let deepest = |ctx: StartCtx<'_, '_, '_, '_, '_>| {
        let node = ctx.container_node()?;
        Some(ctx.arena().kind(node).kind_name().to_owned())
    };
    assert_eq!(
        seen("a\nb\n\n- c", deepest),
        [Some("document".to_owned()), None, Some("item".to_owned()),]
    );
    // An open extension block is no plain container either.
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = log.clone();
    let mut options = Options::new();
    options.extension(Arc::new(Starts {
        contains_blocks: true,
        ..hook("block", move |ctx: StartCtx<'_, '_, '_, '_, '_>| {
            sink.lock().unwrap().push(ctx.container_node().is_some());
            if ctx.line() == b"%%" {
                ctx.open_extension("block", Box::new(()));
            }
        })
    }));
    parse_with("%%\nin", &options);
    assert_eq!(*log.lock().unwrap(), [true, false]);
}

#[test]
fn a_hook_is_asked_only_about_the_bytes_it_named() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut options = Options::new();
    for (name, bytes) in [("x", b"x"), ("y", b"y")] {
        let sink = log.clone();
        options.extension(Arc::new(Starts {
            bytes: Some(bytes),
            ..hook(name, move |ctx: StartCtx<'_, '_, '_, '_, '_>| {
                sink.lock()
                    .unwrap()
                    .push((name, String::from_utf8_lossy(ctx.line()).into_owned()));
            })
        }));
    }
    parse_with("x1\n\ny1\n\nz1\n\nx2", &options);
    assert_eq!(
        *log.lock().unwrap(),
        [
            ("x", "x1".to_owned()),
            ("y", "y1".to_owned()),
            ("x", "x2".to_owned()),
        ]
    );
}

/// Only a block that holds no other blocks waits for the rest: inside a
/// container the extensions are asked in the order they were registered.
#[test]
fn an_open_container_does_not_send_its_extension_to_the_back() {
    let mut options = Options::new();
    for name in ["first", "second"] {
        options.extension(Arc::new(Starts {
            contains_blocks: true,
            ..hook(name, move |ctx: StartCtx<'_, '_, '_, '_, '_>| {
                if ctx.line() == b"%%" {
                    ctx.open_extension(name, Box::new(()));
                }
            })
        }));
    }
    let source = "%%\n%%";
    let doc = parse_with(source, &options);
    let outer = doc.arena.children(doc.root)[0];
    assert_eq!(kind_of(&doc, outer), "first");
    assert_eq!(
        children(source, &doc, outer),
        [("first".to_owned(), "%%")],
        "the first extension registered takes the line"
    );
}

/// Parses `source` with a hook that turns the open paragraph into a
/// `block` at a `%%` line, keeping `keep` bytes of it in front.
fn converted(source: &str, keep: usize) -> Vec<(String, &str)> {
    let mut options = Options::new();
    options.extension(Arc::new(hook(
        "block",
        move |ctx: StartCtx<'_, '_, '_, '_, '_>| {
            if ctx.line() == b"%%" && ctx.paragraph_text().is_some() {
                ctx.convert_paragraph("block", keep, Box::new(()));
            }
        },
    )));
    let doc = parse_with(source, &options);
    children(source, &doc, doc.root)
}

#[test]
fn a_converted_paragraph_starts_after_the_text_kept_in_front() {
    let paragraph = |text| ("paragraph".to_owned(), text);
    let block = |text| ("block".to_owned(), text);
    let source = "ab\n  c\u{e9}\n  %%";
    // Nothing kept: the block takes the paragraph's place.
    assert_eq!(converted(source, 0), [block(source)]);
    // The first line kept, with the line ending after it.
    assert_eq!(
        converted(source, 3),
        [paragraph("ab"), block("c\u{e9}\n  %%")]
    );
    // A length inside the last character runs on to its end, which is
    // the whole text: the block starts at the hook's own line, past the
    // paragraph instead of on top of it.
    for keep in [5, 6] {
        assert_eq!(
            converted(source, keep),
            [paragraph("ab\n  c\u{e9}"), block("%%")],
            "keeping {keep} bytes"
        );
    }
    // A length past the text's end counts as zero.
    assert_eq!(converted(source, 7), [block(source)]);
    // A length inside a character that is not the last.
    assert_eq!(
        converted("\u{e9}\u{e9}b\n%%", 1),
        [paragraph("\u{e9}"), block("\u{e9}b\n%%")]
    );
    // A first line rebuilt around a NUL starts at its own source.
    assert_eq!(
        converted("x\n\n\0a\n%%", 0),
        [paragraph("x"), block("\0a\n%%")]
    );
}

/// A setext underline under nothing but definitions leaves the
/// paragraph open and empty, and the underline becomes its text. The
/// text sits where the underline is, not where the paragraph opened.
#[test]
fn text_after_dissolved_definitions_has_its_own_place() {
    let source = "[a]: /u\n===\nx";
    let spans = seen(source, |ctx| {
        ctx.paragraph_span(0, 3).map(|span| (span.start, span.end))
    });
    assert_eq!(spans, [None, Some((0, 0)), Some((8, 11))]);
}

/// A leaf block in a list item is asked about every blank line, though
/// the lists around it have nothing left to learn from the second.
#[test]
fn a_block_in_a_list_sees_every_blank_line() {
    struct Counts(Arc<Mutex<Vec<String>>>);
    impl Extension for Counts {
        fn name(&self) -> &'static str {
            "block"
        }
        fn kinds(&self) -> Vec<KindDecl> {
            vec![KindDecl {
                kind: "block".to_owned(),
                container: true,
                inline_text: false,
                attrs: Vec::new(),
            }]
        }
        fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
            if ctx.line() == b"%%" {
                ctx.open_extension("block", Box::new(()));
            }
        }
        fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
            let line = String::from_utf8_lossy(ctx.line()).into_owned();
            self.0.lock().unwrap().push(line);
            ContinueOutcome::Continue
        }
    }
    for source in [
        "- %%\n\n\n\n  a",
        "- - %%\n\n\n\n    a",
        "> 1. %%\n>\n>\n>\n>    a",
    ] {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let mut options = Options::new();
        options.extension(Arc::new(Counts(lines.clone())));
        parse_with(source, &options);
        assert_eq!(*lines.lock().unwrap(), ["", "", "", "a"], "{source:?}");
    }
}

/// Several texts under one block are read as one, and what is made of
/// them maps back through the text it came from.
#[test]
fn texts_from_different_places_keep_their_offsets() {
    // The words of the line, in order or in reverse, as one paragraph.
    let parsed = |source: &'static str, reversed: bool| {
        let mut options = Options::new();
        options.extension(Arc::new(hook(
            "block",
            move |ctx: StartCtx<'_, '_, '_, '_, '_>| {
                let Some(words) = source.strip_prefix("%%") else {
                    return;
                };
                let mut words: Vec<&str> = words.split('|').collect();
                if reversed {
                    words.reverse();
                }
                let span = Span::new(0, source.len());
                let arena = ctx.arena();
                let paragraph = arena.alloc(Node::Paragraph, span);
                for word in words {
                    let at = word.as_ptr() as usize - source.as_ptr() as usize;
                    let span = Span::new(at, at + word.len());
                    let text = arena.alloc(Node::Text(word.to_owned().into()), span);
                    arena.push_child(paragraph, text);
                }
                let block = ctx.open_extension("block", Box::new(()));
                ctx.arena().push_child(block, paragraph);
            },
        )));
        let doc = parse_with(source, &options);
        let block = doc.arena.children(doc.root)[0];
        zmark_core::debug::print(&doc.arena, doc.arena.children(block)[0])
    };
    assert_eq!(
        parsed("%%a*b|c*`d`|e", false),
        "Paragraph [0, 13]\n  \
           Text(\"a\") [2, 3]\n  \
           Emphasis [3, 8]\n    \
             Text(\"bc\") [4, 7]\n  \
           CodeSpan(\"d\") [8, 11]\n  \
           Text(\"e\") [12, 13]\n"
    );
    // The emphasis starts in the last word and ends in the first: its
    // span stays where it starts.
    assert_eq!(
        parsed("%%b*|*a", true),
        "Paragraph [0, 7]\n  \
           Emphasis [5, 5]\n    \
             Text(\"ab\") [6, 6]\n"
    );
}
