//! Source spans of extension nodes (decision 0036's promise, which
//! incremental updates rely on, decision 0050): over every
//! cross-binding case, every node's span lies inside the source, and
//! every block's span encloses its children's. A table cell or a
//! description term with a placeholder span fails here.

use serde_json::Value;
use zmark_core::arena::NodeId;
use zmark_core::extension::Options;
use zmark_core::node::Node;
use zmark_core::parser::{Document, parse_with};

/// Whether a node is inline content, whose spans the inline phase
/// widens on its own terms (decision 0036, phase C).
fn is_inline(kind: &Node<'_>) -> bool {
    matches!(
        kind,
        Node::Text(_)
            | Node::CodeSpan(_)
            | Node::InlineHtml(_)
            | Node::SoftBreak
            | Node::HardBreak
            | Node::Emphasis
            | Node::Strong
            | Node::Link(_)
    )
}

/// Checks one document, reporting the first violation.
fn check(document: &Document<'_>, source: &str) -> Result<(), String> {
    let mut stack: Vec<NodeId> = vec![document.root];
    while let Some(id) = stack.pop() {
        let span = document.arena.span(id);
        if span.end > source.len() || span.start > span.end {
            return Err(format!("{:?} has span {span:?}", document.arena.kind(id)));
        }
        let kind = document.arena.kind(id);
        let children = document.arena.children(id);
        let block = !is_inline(kind)
            && !children
                .iter()
                .any(|&child| is_inline(document.arena.kind(child)));
        for &child in children {
            let inner = document.arena.span(child);
            if block && (inner.start < span.start || inner.end > span.end) {
                return Err(format!(
                    "{:?} {span:?} does not enclose its child {:?} {inner:?}",
                    kind,
                    document.arena.kind(child)
                ));
            }
            stack.push(child);
        }
    }
    Ok(())
}

#[test]
fn every_block_span_encloses_its_children_across_the_corpus() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/bindings/cases.jsonl"
    );
    let cases = std::fs::read_to_string(path).expect("the cross-binding corpus must exist");
    let mut failures = Vec::new();
    for line in cases.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("a JSON case");
        let source = case["source"].as_str().expect("a source");
        let mut options = Options::new();
        for name in case["options"].as_array().into_iter().flatten() {
            let name = name.as_str().expect("an option name");
            for extension in zmark_ext::by_name(name).expect("a built-in name") {
                options.extension(extension);
            }
        }
        let document = parse_with(source, &options);
        if let Err(error) = check(&document, source) {
            failures.push(format!("{:?} with {}: {error}", source, case["options"]));
        }
    }
    assert!(
        failures.is_empty(),
        "{} cases break the span rules:\n{}",
        failures.len(),
        failures[..failures.len().min(10)].join("\n")
    );
}

#[test]
fn table_cells_slice_their_content_from_the_source() {
    let source = "> | a | bb |\n> |---|---|\n> | 1 |  22  |\n";
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    let document = parse_with(source, &options);
    let mut cells = Vec::new();
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        if let Node::Extension(node) = document.arena.kind(id) {
            if node.kind == "table_cell" {
                let span = document.arena.span(id);
                cells.push(&source[span.start..span.end]);
            }
        }
        stack.extend(document.arena.children(id).iter().rev().copied());
    }
    assert_eq!(cells, ["a", "bb", "1", "22"]);
}

/// Collects the source slice and text of every node of one kind.
fn texts_of<'s>(document: &Document<'_>, source: &'s str, kind: &str) -> Vec<(&'s str, String)> {
    let mut found = Vec::new();
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        let name = match document.arena.kind(id) {
            Node::Extension(node) => node.kind.to_string(),
            Node::Text(_) => "text".to_owned(),
            Node::Link(_) => "link".to_owned(),
            _ => String::new(),
        };
        if name == kind {
            let span = document.arena.span(id);
            let text = match document.arena.kind(id) {
                Node::Text(text) => text.to_string(),
                _ => String::new(),
            };
            found.push((&source[span.start..span.end], text));
        }
        stack.extend(document.arena.children(id).iter().rev().copied());
    }
    found
}

#[test]
fn table_cells_keep_non_ascii_text_intact() {
    // Regression: unescaping pipes byte by byte turned `é` into `Ã©`.
    let source = "| café | naïve \\| ü |\n|---|---|\n| 日本 | ö\\|ö |\n";
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    let document = parse_with(source, &options);
    let html = zmark_core::basic_html::render_with(&document, &options);
    assert!(html.contains("<th>café</th>"), "{html}");
    assert!(html.contains("<th>naïve | ü</th>"), "{html}");
    assert!(html.contains("<td>日本</td>"), "{html}");
    assert!(html.contains("<td>ö|ö</td>"), "{html}");
}

#[test]
fn table_cell_text_maps_to_its_source_around_escaped_pipes() {
    let source = "| a \\| b |\n|---|\n| c\\|d |\n";
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    let document = parse_with(source, &options);
    let texts = texts_of(&document, source, "text");
    // Each text node's span covers its source, escape included.
    assert_eq!(
        texts,
        [("a \\| b", "a | b".to_owned()), ("c\\|d", "c|d".to_owned())]
    );
}

#[test]
fn email_autolinks_get_their_own_spans() {
    // Regression: every piece of a split text run kept the run's span.
    let source = "write to alice@example.com or bob@example.com today\n";
    let mut options = Options::new();
    options.extension(zmark_ext::autolink());
    let document = parse_with(source, &options);
    let links = texts_of(&document, source, "link");
    assert_eq!(
        links.iter().map(|(slice, _)| *slice).collect::<Vec<_>>(),
        ["alice@example.com", "bob@example.com"]
    );
    for (slice, text) in texts_of(&document, source, "text") {
        assert_eq!(slice, text, "a text node's span must slice its text");
    }
}

/// Asserts that every node's span lies within `source` on character
/// boundaries.
fn assert_spans_on_boundaries(document: &Document<'_>, source: &str) {
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        let span = document.arena.span(id);
        assert!(
            span.start <= span.end
                && span.end <= source.len()
                && source.is_char_boundary(span.start)
                && source.is_char_boundary(span.end),
            "{:?} has span {span:?} in {source:?}",
            document.arena.kind(id)
        );
        stack.extend(document.arena.children(id).iter().copied());
    }
}

fn all() -> Options {
    let mut options = Options::new();
    for extension in zmark_ext::by_name("all").expect("a built-in name") {
        options.extension(extension);
    }
    options
}

#[test]
fn table_rows_after_a_nul_map_back_to_the_source() {
    // Regression (found by fuzzing the exporters): the parser replaces a
    // NUL with the three bytes of U+FFFD, and the row's cell positions,
    // counted in the replaced line, were used as source offsets. The
    // row ran two bytes past the end of the source.
    let source = "| a | b |\n| --- | --- |\n+\0*c* | [d](/e) |\n";
    let document = parse_with(source, &all());
    assert_spans_on_boundaries(&document, source);
    let mut emphasis = None;
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        if matches!(document.arena.kind(id), Node::Emphasis) {
            let span = document.arena.span(id);
            emphasis = Some((span.start, span.end));
        }
        stack.extend(document.arena.children(id).iter().copied());
    }
    assert_eq!(emphasis, Some((26, 29)), "`*c*` sits at 26..29");
    let cells = texts_of(&document, source, "table_cell");
    assert_eq!(cells.last().map(|(slice, _)| *slice), Some("[d](/e)"));
}

#[test]
fn autolink_pieces_split_only_text_that_is_its_source() {
    // Regression: a text run whose text and source merely had equal
    // lengths was split at its email addresses as if byte for byte.
    // `&amp;` decodes four bytes shorter and the two NULs' replacements
    // add four, so the lengths match while every offset between them
    // is off. A piece of a run that is not its source keeps the run's
    // whole span, which encloses the address.
    for source in [
        "&amp; alice@example.com x\0\0\n",
        "&lt;&gt; bob@example.com \0\0\0\0\n",
    ] {
        let document = parse_with(source, &all());
        assert_spans_on_boundaries(&document, source);
        let links = texts_of(&document, source, "link");
        assert_eq!(links.len(), 1, "{source:?}");
        for (slice, _) in links {
            assert!(
                slice.contains("@example.com"),
                "{source:?}: the link's span slices {slice:?}"
            );
        }
    }
}

#[test]
fn text_kept_in_front_of_a_table_maps_back_to_the_source() {
    // Regression (found by fuzzing the exporters): the lines a table
    // keeps in front of its header became a new paragraph with no map
    // from its text to the source, so its inline spans counted the
    // text's bytes from the paragraph's start. A NUL there is three
    // bytes of U+FFFD in the text but one in the source; the spans ran
    // past the paragraph, and the mdast export panicked slicing the
    // source inside a character.
    let source = "\0\0[[a *b*]] \u{fffd}c\n|x|\n|-|\n";
    let document = parse_with(source, &all());
    assert_spans_on_boundaries(&document, source);
    let texts = texts_of(&document, source, "text");
    assert_eq!(texts.first().map(|(slice, _)| *slice), Some("\0\0"));
    assert_eq!(texts.get(1).map(|(slice, _)| *slice), Some(" \u{fffd}c"));
    let links = texts_of(&document, source, "wiki_link");
    assert_eq!(links.first().map(|(slice, _)| *slice), Some("[[a *b*]]"));
}

#[test]
fn text_kept_in_front_of_a_table_maps_around_escaped_pipes() {
    // The kept text has its `\|` unescaped, as the reference does, so it
    // is a byte shorter than its source per escape; spans still cover
    // the source, escapes included.
    let source = "  a\\|b *c\\|d* e\n|x|\n|-|\n";
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    let document = parse_with(source, &options);
    assert_spans_on_boundaries(&document, source);
    let texts = texts_of(&document, source, "text");
    assert_eq!(
        texts[..3],
        [
            ("a\\|b ", "a|b ".to_owned()),
            ("c\\|d", "c|d".to_owned()),
            (" e", " e".to_owned()),
        ]
    );
}

/// A task item with nothing after its box still covers the box.
#[test]
fn an_empty_task_item_covers_its_box() {
    let mut options = Options::new();
    options.extension(zmark_ext::tasklist());
    for source in ["- [ ] ", "1. [x]\t ", "-   [ ]  "] {
        let document = parse_with(source, &options);
        let list = document.arena.children(document.root)[0];
        let item = document.arena.children(list)[0];
        assert!(!document.arena.attrs(item).is_empty(), "{source:?}");
        for id in [list, item] {
            let span = document.arena.span(id);
            assert_eq!((span.start, span.end), (0, source.len()), "{source:?}");
        }
    }
}

/// An extension's block starts at its own first byte, as every other
/// block does: past its indentation, and past the prefixes of the
/// containers it is in.
#[test]
fn an_extension_block_starts_at_its_first_byte() {
    let mut options = Options::new();
    for extension in [zmark_ext::footnotes(), zmark_ext::deflists()] {
        options.extension(extension);
    }
    for (source, kind, at) in [
        ("  [^a]: x", "footnote_definition", 2),
        ("> [^a]: x", "footnote_definition", 2),
        ("- > [^a]: x", "footnote_definition", 4),
        ("term\n : x", "description_details", 6),
        ("> term\n>  : x", "description_details", 10),
    ] {
        let document = parse_with(source, &options);
        let block = document
            .arena
            .iter()
            .find(
                |&id| matches!(document.arena.kind(id), Node::Extension(ext) if ext.kind == *kind),
            )
            .expect("the block is there");
        assert_eq!(document.arena.span(block).start, at, "{source:?}");
    }
}

#[test]
fn text_kept_in_front_of_a_table_ends_with_its_line() {
    // Trailing spaces belong to the paragraph, as they do to one that no
    // table cut short.
    let source = "a  \n| b |\n|---|\n";
    let mut options = Options::new();
    for extension in zmark_ext::by_name("tables").expect("a built-in name") {
        options.extension(extension);
    }
    let doc = parse_with(source, &options);
    let places: Vec<&str> = doc
        .arena
        .children(doc.root)
        .iter()
        .map(|&id| {
            let span = doc.arena.span(id);
            &source[span.start..span.end]
        })
        .collect();
    assert_eq!(places, ["a  ", "| b |\n|---|"]);
}

/// The same over documents strung together from block starts and their
/// content, where a block ends a container it is the last content of.
#[test]
fn every_block_span_encloses_its_children_in_generated_documents() {
    const PIECES: [&str; 20] = [
        "a",
        " ",
        "\n",
        "\n",
        "\n\n",
        "> ",
        "- ",
        "1. ",
        "# h",
        "---",
        "***",
        "  ",
        "    ",
        "\t",
        "# ",
        "```",
        ": x",
        "[^1]: ",
        "|a|\n|-|\n",
        "[a]: b",
    ];
    // xorshift64, seeded so that a failure repeats.
    let mut state = 0x1234_u64;
    let mut below = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as usize % limit
    };
    let plain = Options::new();
    let mut every = Options::new();
    for extension in zmark_ext::by_name("all").expect("the bundle exists") {
        every.extension(extension);
    }
    for _ in 0..30_000 {
        let count = 2 + below(9);
        let source: String = (0..count).map(|_| PIECES[below(PIECES.len())]).collect();
        for options in [&plain, &every] {
            if let Err(violation) = check(&parse_with(&source, options), &source) {
                panic!("{source:?}: {violation}");
            }
        }
    }
}
