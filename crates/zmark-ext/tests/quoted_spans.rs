//! A document and the same document inside a block quote have the same
//! nodes, each at the place its text moved to. On its own, a paragraph
//! is mostly one stretch of the source, and its nodes' spans are sums;
//! with a `> ` before every line it is not, and each span goes through
//! the text's map. So one way of placing nodes checks the other.

use zmark_core::Document;
use zmark_core::arena::NodeId;
use zmark_core::extension::Options;
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::span::Span;

/// What goes before every line in the quoted document.
const PREFIX: &str = "> ";

/// Each node under `id` with its span, passed through `place`, then
/// each definition.
fn shape(doc: &Document<'_>, id: NodeId, place: impl Fn(Span) -> (usize, usize)) -> String {
    let mut out = String::new();
    let mut stack: Vec<(NodeId, usize)> = vec![(id, 0)];
    while let Some((id, depth)) = stack.pop() {
        if depth > 0 {
            let place = place(doc.arena.span(id));
            out += &format!("{:depth$}{:?} {place:?}\n", "", doc.arena.kind(id));
        }
        let children = doc.arena.children(id).iter().rev();
        stack.extend(children.map(|&child| (child, depth + 1)));
    }
    for def in &doc.defs {
        out += &format!("{:?} {:?}\n", def.def, place(def.span));
    }
    out
}

fn check(source: &str, options: &Options) {
    // A line of its own first, so the quote is there whatever follows.
    let source = format!("*\n{source}");
    let quoted: String = source
        .split_inclusive('\n')
        .map(|line| format!("{PREFIX}{line}"))
        .collect();
    // Where each place in the quoted document came from; the places in
    // a prefix all came from the start of its line.
    let mut origins = Vec::with_capacity(quoted.len() + 1);
    for line in source.split_inclusive('\n') {
        let at = origins.last().map_or(0, |last| last + 1);
        origins.extend([at; PREFIX.len()]);
        origins.extend(at..at + line.len());
    }
    origins.push(source.len());

    let alone = parse_with(&source, options);
    let inside = parse_with(&quoted, options);
    let quote = inside.arena.children(inside.root)[0];
    assert!(matches!(inside.arena.kind(quote), Node::BlockQuote));
    assert_eq!(
        shape(&alone, alone.root, |span| (span.start, span.end)),
        shape(&inside, quote, |span| {
            // No node of the quoted document starts in a prefix.
            let in_prefix = quoted[..span.start]
                .rfind('\n')
                .map_or(span.start, |at| span.start - at - 1)
                < PREFIX.len();
            assert!(
                span.start == span.end || !in_prefix,
                "a node of {quoted:?} spans {span:?}"
            );
            (origins[span.start], origins[span.end])
        }),
        "the input is {source:?}"
    );
}

/// xorshift64, seeded so that a failure repeats.
fn below(state: &mut u64, limit: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 11) as usize % limit
}

fn check_generated(pieces: &[&str], options: &Options) {
    let mut state = 0x5eed_u64;
    for _ in 0..40_000 {
        let count = 1 + below(&mut state, 10);
        let source: String = (0..count)
            .map(|_| pieces[below(&mut state, pieces.len())])
            .collect();
        check(&source, options);
    }
}

#[test]
fn a_quoted_document_keeps_its_nodes_in_place() {
    let pieces = [
        "a",
        "b ",
        " ",
        "  ",
        "\n",
        "\n",
        "\n",
        "\n\n",
        "é",
        "*",
        "**",
        "_",
        "`",
        "``",
        "[",
        "]",
        "[a]",
        "(b)",
        "](",
        "![",
        "\\",
        "\\\n",
        "  \n",
        "<a@b.c>",
        "<b>",
        "&amp;",
        "- ",
        "# ",
        "===\n",
        "\n[a]: /u\n",
        "[a]: /u 'x'\n",
        "\n```\n",
        "\n    ",
        "> ",
    ];
    check_generated(&pieces, &Options::new());
}

#[test]
fn a_quoted_document_with_extensions_keeps_its_nodes_in_place() {
    // Not the task list: as in cmark-gfm, a box in a quoted list is text.
    let mut options = Options::new();
    for extension in [
        zmark_ext::strikethrough(),
        zmark_ext::autolink(),
        zmark_ext::tables(),
        zmark_ext::footnotes(),
        zmark_ext::deflists(),
        zmark_ext::highlight(),
        zmark_ext::math(),
        zmark_ext::wiki_links(),
        zmark_ext::smart_typography(),
    ] {
        options.extension(extension);
    }
    let pieces = [
        "a",
        "b ",
        " ",
        "\n",
        "\n",
        "\n",
        "\n\n",
        "é",
        "*",
        "~~",
        "==",
        "$",
        "`",
        "|",
        "|",
        "\\|",
        "\n|-|-|\n",
        "\n-|-\n",
        "a|b\n-|-\n",
        "[ ] ",
        "- ",
        "- [x] ",
        "[^n]",
        "\n[^n]: ",
        "\n: ",
        "[[",
        "]]",
        "[[p|q]]",
        "www.a.bc",
        "http://a.b",
        "d@e.fg",
        "\"",
        "'",
        "...",
        "--",
        "\\",
        "&amp;",
        "[a]",
        "\n[a]: /u\n",
        "===\n",
    ];
    check_generated(&pieces, &options);
}
