//! `Arena::copy_subtrees` (decision 0068): the copy has the original's
//! shape, kinds, spans, attributes and owners, in document order, with
//! the parent links set, and later edits to it behave as on any tree.

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::AttrValue;
use zmark_core::node::Node;
use zmark_core::span::Span;

/// Every node under `root`, in document order, with its depth.
fn walk(arena: &Arena<'_>, root: NodeId) -> Vec<(usize, NodeId)> {
    let mut out = Vec::new();
    let mut stack = vec![(0, root)];
    while let Some((depth, id)) = stack.pop() {
        out.push((depth, id));
        stack.extend(arena.children(id).iter().rev().map(|&kid| (depth + 1, kid)));
    }
    out
}

/// A small document: two blocks, the first with nested children and an
/// attribute and owner on one node.
fn source() -> (Arena<'static>, NodeId) {
    let mut arena = Arena::new();
    let root = arena.alloc(Node::Document, Span::new(0, 40));
    let quote = arena.alloc(Node::BlockQuote, Span::new(0, 20));
    arena.push_child(root, quote);
    let para = arena.alloc(Node::Paragraph, Span::new(2, 20));
    arena.push_child(quote, para);
    for (at, text) in ["one", "two", "three"].into_iter().enumerate() {
        let id = arena.alloc(Node::Text(text.into()), Span::new(2 + at * 6, 5 + at * 6));
        arena.push_child(para, id);
    }
    arena.set_attr(para, "id", AttrValue::Str("first".into()));
    arena.set_extension(para, 3);
    let last = arena.alloc(Node::ThematicBreak, Span::new(22, 25));
    arena.push_child(root, last);
    (arena, root)
}

#[test]
fn a_copy_keeps_shape_order_and_extras() {
    let (src, root) = source();
    let blocks = src.children(root).to_vec();
    let mut copy = Arena::new();
    let new_root = copy.alloc(Node::Document, Span::new(0, 50));
    copy.copy_subtrees(&src, &blocks, new_root, |kind, span| {
        (kind.clone(), Span::new(span.start + 10, span.end + 10))
    });
    let before = walk(&src, root);
    let after = walk(&copy, new_root);
    assert_eq!(before.len(), after.len());
    for (&(depth, old), &(new_depth, new)) in before.iter().zip(&after).skip(1) {
        assert_eq!(depth, new_depth);
        assert_eq!(src.kind(old), copy.kind(new));
        assert_eq!(copy.span(new).start, src.span(old).start + 10);
        assert_eq!(src.attrs(old), copy.attrs(new));
        assert_eq!(src.extension_of(old), copy.extension_of(new));
        for &kid in copy.children(new) {
            assert_eq!(copy.parent(kid), Some(new));
        }
    }
    // Ids follow document order, as appending one by one gives them.
    let ids: Vec<usize> = after.iter().map(|&(_, id)| id.index()).collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");
    assert_eq!(copy.parent(copy.children(new_root)[0]), Some(new_root));
}

#[test]
fn a_copied_list_takes_edits_like_any_other() {
    let (src, root) = source();
    let blocks = src.children(root).to_vec();
    let mut copy = Arena::new();
    let new_root = copy.alloc(Node::Document, Span::new(0, 40));
    // The root already has a child; the copies follow it.
    let first = copy.alloc(Node::ThematicBreak, Span::new(0, 0));
    copy.push_child(new_root, first);
    copy.copy_subtrees(&src, &blocks, new_root, |kind, span| (kind.clone(), span));
    assert_eq!(copy.children(new_root).len(), 3);
    assert_eq!(copy.children(new_root)[0], first);
    // A copied child list is exactly full: growing it moves it, and
    // nothing next to it changes.
    let quote = copy.children(new_root)[1];
    let para = copy.children(quote)[0];
    let extra = copy.alloc(Node::Text("four".into()), Span::new(30, 34));
    copy.push_child(para, extra);
    let texts: Vec<String> = copy
        .children(para)
        .iter()
        .map(|&id| match copy.kind(id) {
            Node::Text(text) => text.to_string(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, ["one", "two", "three", "four"]);
    assert_eq!(copy.children(quote), [para]);
    assert_eq!(copy.children(new_root).len(), 3);
    assert_eq!(copy.pop_child(para), Some(extra));
    assert_eq!(copy.parent(extra), None);
}
