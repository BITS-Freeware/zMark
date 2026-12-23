//! A NUL byte reads as U+FFFD, so a document with NULs and the document
//! with U+FFFD written in their place are the same document, and every
//! span of one is a span of the other once the offsets are counted in
//! each one's own bytes: a NUL is one byte, U+FFFD is three. The parser
//! rebuilds a line that holds a NUL and maps offsets back through the
//! rebuilt text; a document without NULs takes none of those paths.

use zmark_core::arena::NodeId;
use zmark_core::parser::parse_document;
use zmark_core::span::Span;
use zmark_core::{Document, node::Node};

/// Each node's kind and span, indented by its depth, then each
/// definition, with every offset passed through `map`.
fn shape(doc: &Document<'_>, map: impl Fn(usize) -> usize) -> Vec<String> {
    fn walk(
        doc: &Document<'_>,
        id: NodeId,
        depth: usize,
        range: &impl Fn(Span) -> std::ops::Range<usize>,
        out: &mut Vec<String>,
    ) {
        let node: &Node<'_> = doc.arena.kind(id);
        let range_of = range(doc.arena.span(id));
        out.push(format!("{}{range_of:?} {node:?}", " ".repeat(depth)));
        for &child in doc.arena.children(id) {
            walk(doc, child, depth + 1, range, out);
        }
    }
    let range = |span: Span| map(span.start)..map(span.end);
    let mut out = Vec::new();
    walk(doc, doc.root, 0, &range, &mut out);
    for def in &doc.defs {
        out.push(format!("{:?} {:?}", range(def.span), def.def));
    }
    out
}

fn check(source: &str) {
    let written = source.replace('\0', "\u{fffd}");
    // Where each byte of `written` came from.
    let mut origins = Vec::with_capacity(written.len() + 1);
    for (at, byte) in source.bytes().enumerate() {
        let len = if byte == 0 { 3 } else { 1 };
        origins.extend(std::iter::repeat_n(at, len));
    }
    origins.push(source.len());
    assert_eq!(
        shape(&parse_document(source), |at| at),
        shape(&parse_document(&written), |at| origins[at]),
        "the input is {source:?}"
    );
}

#[test]
fn a_nul_has_the_spans_of_the_character_it_stands_for() {
    const PIECES: [&str; 18] = [
        "\0",
        "\0",
        "a",
        " ",
        "\t",
        "\n",
        "\n",
        "> ",
        "- ",
        "# ",
        "*",
        "`",
        "[a]",
        ": ",
        "(b)",
        "\n===\n",
        "\n        ",
        "\n> > > > ",
    ];
    // xorshift64, seeded so that a failure repeats.
    let mut state = 0x5eed_u64;
    let mut below = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as usize % limit
    };
    for _ in 0..60_000 {
        let count = 2 + below(9);
        let source: String = (0..count).map(|_| PIECES[below(PIECES.len())]).collect();
        check(&source);
    }
}

/// The place found on one line is not where the next line starts from.
/// The fuzz target `edit_sequence` found the paragraph's text two bytes
/// too early after a heading with a NUL.
#[test]
fn a_line_with_a_nul_is_measured_from_its_own_start() {
    for source in [
        "# a\0\n\nb\n        c\0d\n",
        "a\0\n\n> > > > b\0\n",
        "## \0\0\n        \0\n",
    ] {
        check(source);
    }
}
