//! The arena's compact storage (decision 0072): the sizes the memory
//! budget rests on, and the 32-bit bounds at their edges.

use std::mem::size_of;

use zmark_core::arena::{Arena, NodeId};
use zmark_core::node::Node;
use zmark_core::parser::{MAX_INPUT_BYTES, check_input, parse_document};
use zmark_core::span::Span;

#[test]
fn nodes_and_ids_stay_small() {
    assert_eq!(size_of::<Node<'static>>(), 32, "a node's kind");
    assert_eq!(size_of::<NodeId>(), 4);
    assert_eq!(size_of::<Option<NodeId>>(), 4, "an id has a niche");
}

#[test]
fn ids_keep_their_index_and_order() {
    let mut arena = Arena::new();
    let ids: Vec<NodeId> = (0..5)
        .map(|at| arena.alloc(Node::Paragraph, Span::new(at, at + 1)))
        .collect();
    for (at, id) in ids.iter().enumerate() {
        assert_eq!(id.index(), at);
        assert_eq!(format!("{id:?}"), format!("NodeId({at})"));
    }
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(arena.iter().collect::<Vec<_>>(), ids);
}

#[test]
fn a_span_at_the_input_limit_is_stored_exactly() {
    let mut arena = Arena::new();
    let id = arena.alloc(
        Node::Paragraph,
        Span::new(MAX_INPUT_BYTES - 1, MAX_INPUT_BYTES),
    );
    assert_eq!(
        arena.span(id),
        Span::new(MAX_INPUT_BYTES - 1, MAX_INPUT_BYTES)
    );
}

#[test]
#[should_panic(expected = "past the arena's 32-bit storage")]
fn a_span_past_the_input_limit_is_refused() {
    let mut arena = Arena::new();
    let id = arena.alloc(Node::Paragraph, Span::empty(0));
    arena.set_span(id, Span::new(0, MAX_INPUT_BYTES + 1));
}

#[test]
fn the_input_limit_is_four_gibibytes_less_one() {
    assert_eq!(MAX_INPUT_BYTES, 4 * 1024 * 1024 * 1024 - 1);
    let options = zmark_core::extension::Options::new();
    assert!(check_input("short", &options).is_ok());
}

#[test]
fn attributes_and_owners_live_beside_the_nodes() {
    let mut doc = parse_document("a\n\nb\n\nc\n");
    let kids = doc.arena.children(doc.root).to_vec();
    doc.arena
        .set_attr(kids[2], "x", zmark_core::extension::AttrValue::Int(3));
    doc.arena.set_extension(kids[1], 7);
    assert!(doc.arena.attrs(kids[0]).is_empty());
    assert!(doc.arena.attrs(kids[1]).is_empty());
    assert_eq!(
        doc.arena.attr(kids[2], "x"),
        Some(&zmark_core::extension::AttrValue::Int(3))
    );
    assert_eq!(doc.arena.extension_of(kids[0]), None);
    assert_eq!(doc.arena.extension_of(kids[1]), Some(7));
    assert_eq!(doc.arena.extension_of(kids[2]), None);
    let root = doc.arena.compact(doc.root);
    let kids = doc.arena.children(root).to_vec();
    assert_eq!(doc.arena.extension_of(kids[1]), Some(7));
    assert_eq!(
        doc.arena.attr(kids[2], "x"),
        Some(&zmark_core::extension::AttrValue::Int(3))
    );
}
