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
