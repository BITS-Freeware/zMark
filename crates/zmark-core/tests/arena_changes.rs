//! The arena's change tracking, rebasing, releasing and compacting
//! (decision 0068): what an in-place incremental update builds on.

use std::borrow::Cow;

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{AttrValue, Name};
use zmark_core::node::Node;
use zmark_core::span::Span;

/// A root with two paragraphs of two text nodes each.
fn tree() -> (Arena<'static>, NodeId, [NodeId; 2], [NodeId; 4]) {
    let mut arena = Arena::new();
    let root = arena.alloc(Node::Document, Span::new(0, 20));
    let mut paras = [root; 2];
    let mut texts = [root; 4];
    for (index, para) in paras.iter_mut().enumerate() {
        *para = arena.alloc(Node::Paragraph, Span::new(index * 10, index * 10 + 8));
        arena.push_child(root, *para);
        for half in 0..2 {
            let at = index * 10 + half * 4;
            let text = arena.alloc(Node::Text(Cow::Borrowed("text")), Span::new(at, at + 4));
            arena.push_child(*para, text);
            texts[index * 2 + half] = text;
        }
    }
    (arena, root, paras, texts)
}

#[test]
fn untracked_writes_report_nothing() {
    let (mut arena, _, [para, _], _) = tree();
    arena.set_span(para, Span::new(1, 2));
    assert!(arena.take_changes().is_empty());
}

#[test]
fn writes_that_end_where_they_began_are_not_changes() {
    let (mut arena, root, [para, other], [first, ..]) = tree();
    arena.track_changes();
    // Each write is undone by a later one.
    arena.set_span(para, Span::new(3, 4));
    arena.set_span(para, Span::new(0, 8));
    arena.set_attr(para, "id", AttrValue::Str("x".into()));
    // Borrowing the entry mutably counts as a touch, not a change.
    let _ = arena.kind_mut(para);
    let kids = arena.take_children(para);
    arena.set_children_from(para, &kids);
    let popped = arena.pop_child(other).expect("a child");
    arena.push_child(other, popped);
    arena.set_kind(first, Node::Text(Cow::Borrowed("else")));
    arena.set_kind(first, Node::Text(Cow::Borrowed("text")));
    // The attribute stays: the paragraph changed.
    assert_eq!(arena.take_changes(), [para]);
    // A no-op write touches nothing, and tracking stopped.
    arena.set_span(root, Span::new(5, 6));
    assert!(arena.take_changes().is_empty());
}

#[test]
fn each_kind_of_net_change_is_reported_once_in_first_touch_order() {
    let (mut arena, root, [para, _], [first, second, third, _]) = tree();
    arena.track_changes();
    arena.set_kind(second, Node::Text(Cow::Borrowed("new")));
    arena.extend_span(third, Span::new(10, 30));
    arena.set_extension(first, 2);
    arena.set_extension(first, 3);
    // Replacing a child with an equal new node still changes the list.
    let fresh = arena.alloc(Node::Paragraph, Span::new(10, 18));
    arena.clear_children(root);
    arena.push_child(root, para);
    arena.push_child(root, fresh);
    assert_eq!(arena.take_changes(), [second, third, first, root]);
}

#[test]
fn every_changed_node_of_many_is_reported() {
    let mut arena = Arena::new();
    let nodes: Vec<NodeId> = (0..300)
        .map(|_| arena.alloc(Node::Paragraph, Span::new(0, 1)))
        .collect();
    for apart in [1, 2, 63, 64, 65, 128] {
        arena.track_changes();
        let written: Vec<NodeId> = nodes.iter().copied().step_by(apart).collect();
        for &node in &written {
            arena.set_span(node, Span::new(apart, apart + 1));
        }
        assert_eq!(arena.take_changes(), written, "{apart} apart");
    }
}

#[test]
fn detaching_every_child_is_a_change() {
    let (mut arena, root, [para, other], _) = tree();
    arena.track_changes();
    arena.clear_children(para);
    assert_eq!(arena.take_changes(), [para]);
    arena.track_changes();
    assert_eq!(arena.take_children(other).len(), 2);
    assert_eq!(arena.take_changes(), [other]);
    arena.track_changes();
    // The first write is what counts: these two are one change.
    assert_eq!(arena.take_children(root), [para, other]);
    arena.push_child(root, para);
    assert_eq!(arena.take_changes(), [root]);
}

#[test]
fn rebasing_converts_every_node_and_keeps_the_structure() {
    let (arena, root, paras, texts) = tree();
    let new_source = String::from("0123456789abcdefghijklmnop");
    let rebased: Arena<'_> = arena.into_rebased(|id, kind, span| {
        let kind = match kind {
            Node::Text(_) => Node::Text(Cow::Borrowed(&new_source[id.index()..id.index() + 1])),
            other => other,
        };
        (kind, Span::new(span.start + 1, span.end + 1))
    });
    assert_eq!(rebased.children(root), paras);
    for (index, &text) in texts.iter().enumerate() {
        assert_eq!(rebased.parent(text), Some(paras[index / 2]));
        match rebased.kind(text) {
            Node::Text(Cow::Borrowed(slice)) => {
                assert_eq!(*slice, &new_source[text.index()..text.index() + 1])
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(rebased.span(paras[1]), Span::new(11, 19));
}

#[test]
fn released_subtrees_hold_nothing_and_compacting_drops_them() {
    let (mut arena, root, [para, other], _) = tree();
    arena.set_attr(para, "id", AttrValue::Str("x".into()));
    arena.set_extension(para, 1);
    arena.release_subtrees(&[para]);
    assert_eq!(arena.released(), 3);
    assert!(matches!(arena.kind(para), Node::ThematicBreak));
    assert!(arena.children(para).is_empty());
    assert!(arena.attrs(para).is_empty());
    assert_eq!(arena.extension_of(para), None);
    assert_eq!(arena.parent(para), None);
    // The released root is still listed until the caller replaces it.
    assert_eq!(arena.children(root), [para, other]);
    arena.remove_child(root, 0);
    let len = arena.len();
    let root = arena.compact(root);
    assert_eq!(arena.len(), len - 3);
    assert_eq!(arena.released(), 0);
    // Document order: root, the paragraph, its two texts.
    assert_eq!(root.index(), 0);
    let kids = arena.children(root).to_vec();
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].index(), 1);
    assert_eq!(arena.span(kids[0]), Span::new(10, 18));
    let texts = arena.children(kids[0]).to_vec();
    assert_eq!(
        texts.iter().map(|id| id.index()).collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(arena.span(texts[1]), Span::new(14, 18));
    for &text in &texts {
        assert_eq!(arena.parent(text), Some(kids[0]));
    }
}

#[test]
fn a_nodes_attributes_are_replaced_as_a_whole() {
    let (mut arena, _, [para, other], _) = tree();
    let list = |names: &[&'static str]| -> Vec<(Name, AttrValue)> {
        let attr = |name: &&'static str| (Name::from_static(name), AttrValue::Bool(true));
        names.iter().map(attr).collect()
    };
    arena.track_changes();
    arena.set_attrs(para, list(&["b", "a"]));
    assert_eq!(arena.attrs(para), list(&["b", "a"]));
    arena.set_attrs(para, list(&["c"]));
    assert_eq!(arena.attrs(para), list(&["c"]));
    arena.set_attrs(other, list(&[]));
    assert_eq!(arena.take_changes(), [para]);
    arena.set_attrs(para, list(&[]));
    assert!(arena.attrs(para).is_empty());
}

#[test]
fn an_extension_owns_a_node_up_to_the_last_index() {
    let (mut arena, _, [para, _], _) = tree();
    let last = u32::MAX as usize - 2;
    arena.set_extension(para, last);
    assert_eq!(arena.extension_of(para), Some(last));
}

#[test]
#[should_panic(expected = "cannot own a node")]
fn an_extension_past_the_last_index_owns_nothing() {
    let (mut arena, _, [para, _], _) = tree();
    arena.set_extension(para, u32::MAX as usize - 1);
}
