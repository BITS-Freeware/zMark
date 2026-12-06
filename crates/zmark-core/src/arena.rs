//! The document tree: nodes in one arena, referred to by index.

use crate::extension::{AttrValue, Name};
use crate::node::Node;
use crate::span::Span;

/// A handle to a node in the [`Arena`].
///
/// Nodes are stored in one `Vec` and refer to each other by index, so there
/// is no reference counting and no per-node allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(usize);

impl NodeId {
    /// The numeric index of this node.
    #[must_use]
    pub fn index(self) -> usize {
        self.0
    }
}

/// One stored node: its kind and its source span. Its children live
/// in the arena's shared child list; [`Arena::children`] reads them.
#[derive(Debug, Clone)]
pub struct NodeEntry<'a> {
    /// What kind of node this is.
    pub kind: Node<'a>,
    /// The source span the node was parsed from.
    pub span: Span,
}

/// Where a node's children sit in the arena's shared child list: `len`
/// ids from `start`, with room for `cap` before the list must move.
#[derive(Debug, Clone, Copy, Default)]
struct Kids {
    start: usize,
    len: usize,
    cap: usize,
}

impl Kids {
    fn range(self) -> std::ops::Range<usize> {
        self.start..self.start + self.len
    }
}

/// What a node held before a tracked write touched it: everything a
/// write can change.
#[derive(Debug, Clone)]
struct Snapshot<'a> {
    entry: NodeEntry<'a>,
    children: Vec<NodeId>,
    attrs: Vec<(Name, AttrValue)>,
    owner: Option<usize>,
}

/// The record [`Arena::track_changes`] keeps.
#[derive(Debug, Default)]
struct Tracked<'a> {
    /// The ids in `before`, one bit each, for a constant-time check.
    seen: Vec<u64>,
    /// Each touched node with what it held, in first-touch order.
    before: Vec<(NodeId, Snapshot<'a>)>,
}

/// An arena of nodes.
///
/// The document is an arena tree: nodes live in one `Vec` and refer to each
/// other by index, so there is no reference counting and no per-node
/// allocation. Every node records its source span as byte offsets into the
/// input. Children live in one shared list too: each node owns a range
/// of it, which moves to the list's end, at twice the room, when it
/// outgrows its place (decision 0068).
#[derive(Debug, Default)]
pub struct Arena<'a> {
    nodes: Vec<NodeEntry<'a>>,
    /// Per-node child range in `kids`, indexed by node id.
    ranges: Vec<Kids>,
    /// Every node's children, each node's in one contiguous range.
    /// Ranges a node moved out of stay behind unused.
    kids: Vec<NodeId>,
    /// Per-node extension attributes, indexed by node id. Entries stay
    /// empty (and unallocated) until a hook sets an attribute.
    attrs: Vec<Vec<(crate::extension::Name, crate::extension::AttrValue)>>,
    /// Per-node owning extension, indexed by node id: the extension's
    /// position in the parse options' extension list, set when the parse
    /// phase claims a built-in node for an extension.
    ext_owner: Vec<Option<usize>>,
    /// Per-node parent, indexed by node id. Entries stay `None` until the
    /// node is attached to a container; removal clears the entry again.
    parents: Vec<Option<NodeId>>,
    /// While changes are tracked, each node a write touched, with what
    /// it held before the first such write (decision 0068).
    changed: Option<Tracked<'a>>,
    /// How many nodes [`release_subtrees`](Self::release_subtrees) emptied.
    released: usize,
}

impl<'a> Arena<'a> {
    /// Creates an empty arena.
    #[must_use]
    pub fn new() -> Self {
        Arena {
            nodes: Vec::new(),
            ranges: Vec::new(),
            kids: Vec::new(),
            attrs: Vec::new(),
            ext_owner: Vec::new(),
            parents: Vec::new(),
            changed: None,
            released: 0,
        }
    }

    /// Starts recording which nodes later writes change, forgetting any
    /// earlier record. Writes touch the node itself for
    /// [`set_kind`](Self::set_kind), [`set_span`](Self::set_span),
    /// [`set_attr`](Self::set_attr), [`entry_mut`](Self::entry_mut) and
    /// the like, and the parent for a change to a child list; the
    /// arena keeps what each touched node held before, so a node that
    /// ends up as it was, however many writes it took, has not
    /// changed. An incremental update uses this to learn which blocks a
    /// whole-document pass rewrote (decision 0068).
    pub fn track_changes(&mut self) {
        self.changed = Some(Tracked::default());
    }

    /// Stops recording and returns the nodes whose kind, span,
    /// attributes, owner or children differ from what they held when
    /// [`track_changes`](Self::track_changes) was called, in the order
    /// they were first touched; empty when changes were not tracked.
    pub fn take_changes(&mut self) -> Vec<NodeId> {
        let Some(touched) = self.changed.take() else {
            return Vec::new();
        };
        touched
            .before
            .into_iter()
            .filter(|(id, before)| {
                let now = &self.nodes[id.0];
                now.span != before.entry.span
                    || now.kind != before.entry.kind
                    || self.children(*id) != before.children.as_slice()
                    || self.attrs(*id) != before.attrs.as_slice()
                    || self.extension_of(*id) != before.owner
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// Notes that a write is about to touch `id`, while changes are
    /// tracked: the first time, keeps what the node holds now.
    #[inline]
    fn changed(&mut self, id: NodeId) {
        if self.changed.is_some() {
            self.note_change(id);
        }
    }

    /// [`changed`](Self::changed)'s work while changes are tracked,
    /// out of line so the check stays cheap when they are not.
    #[inline(never)]
    fn note_change(&mut self, id: NodeId) {
        let Some(touched) = &self.changed else {
            return;
        };
        let (word, bit) = (id.0 / 64, 1u64 << (id.0 % 64));
        if touched.seen.get(word).is_some_and(|bits| bits & bit != 0) {
            return;
        }
        let snapshot = Snapshot {
            entry: self.nodes[id.0].clone(),
            children: self.children(id).to_vec(),
            attrs: self.attrs(id).to_vec(),
            owner: self.extension_of(id),
        };
        if let Some(touched) = &mut self.changed {
            if touched.seen.len() <= word {
                touched.seen.resize(word + 1, 0);
            }
            touched.seen[word] |= bit;
            touched.before.push((id, snapshot));
        }
    }

    /// Reserves room for `additional` more nodes, so bulk allocation does
    /// not repeatedly move the whole node vector.
    pub fn reserve(&mut self, additional: usize) {
        self.nodes.reserve(additional);
        self.ranges.reserve(additional);
        self.parents.reserve(additional);
        self.kids.reserve(additional);
    }

    /// Allocates a node with no children and returns its id.
    pub fn alloc(&mut self, kind: Node<'a>, span: Span) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(NodeEntry { kind, span });
        self.ranges.push(Kids::default());
        self.parents.push(None);
        id
    }

    /// The stored entry for `id`.
    #[must_use]
    pub fn entry(&self, id: NodeId) -> &NodeEntry<'a> {
        &self.nodes[id.0]
    }

    /// The mutable entry for `id`. While changes are tracked, this
    /// records `id` as changed whatever the caller then does.
    pub fn entry_mut(&mut self, id: NodeId) -> &mut NodeEntry<'a> {
        self.changed(id);
        &mut self.nodes[id.0]
    }

    /// The kind of node `id` holds.
    #[must_use]
    pub fn kind(&self, id: NodeId) -> &Node<'a> {
        &self.nodes[id.0].kind
    }

    /// The source span of node `id`.
    #[must_use]
    pub fn span(&self, id: NodeId) -> Span {
        self.nodes[id.0].span
    }

    /// The children of node `id`, in document order.
    #[must_use]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.kids[self.ranges[id.0].range()]
    }

    /// The last child of node `id`, if any.
    #[must_use]
    pub fn last_child(&self, id: NodeId) -> Option<NodeId> {
        self.children(id).last().copied()
    }

    /// The container `id` was last attached to, if any.
    ///
    /// Tree surgery hooks use this to reach a node's container without a
    /// separate walk. It tracks [`push_child`](Self::push_child),
    /// [`insert_child`](Self::insert_child), [`pop_child`](Self::pop_child)
    /// and [`remove_child`](Self::remove_child); a node still held in a
    /// frame but never attached has no parent.
    #[must_use]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.parents[id.0]
    }

    /// Appends `child` as the last child of `parent`.
    pub fn push_child(&mut self, parent: NodeId, child: NodeId) {
        self.changed(parent);
        let range = self.room_for(parent, 1);
        self.kids[range.start + range.len] = child;
        self.ranges[parent.0].len += 1;
        self.set_parent(child, parent);
    }

    /// Removes and returns the last child of `parent`, if any.
    pub fn pop_child(&mut self, parent: NodeId) -> Option<NodeId> {
        if self.ranges[parent.0].len == 0 {
            return None;
        }
        self.changed(parent);
        let range = &mut self.ranges[parent.0];
        range.len -= 1;
        let kid = self.kids[range.start + range.len];
        self.clear_parent(kid);
        Some(kid)
    }

    /// Detaches every child of `parent`, keeping the nodes themselves.
    pub fn clear_children(&mut self, parent: NodeId) {
        let range = self.ranges[parent.0];
        if range.len > 0 {
            self.changed(parent);
        }
        for at in range.range() {
            let kid = self.kids[at];
            self.clear_parent(kid);
        }
        self.ranges[parent.0].len = 0;
    }

    /// Detaches every child of `parent` and returns them in order, so
    /// a pass can wrap them in a new node or move them elsewhere.
    pub fn take_children(&mut self, parent: NodeId) -> Vec<NodeId> {
        let range = self.ranges[parent.0];
        if range.len > 0 {
            self.changed(parent);
        }
        let kids = self.kids[range.range()].to_vec();
        self.ranges[parent.0].len = 0;
        for &kid in &kids {
            self.clear_parent(kid);
        }
        kids
    }

    /// Copies the subtrees under `roots` in `src` into this arena and
    /// appends the copies, in order, to `parent`'s children. `convert`
    /// gives each copied node its kind and span from the original's;
    /// the attributes and the owning extension come along as they are.
    ///
    /// The copies take ids in document order, as appending them one by
    /// one would, and each copied node's children take one range of
    /// exactly their number, filled as they are copied, so a copy moves
    /// no child list and leaves no spare room (decision 0068). The walk
    /// runs from an explicit stack, so nesting costs heap, never call
    /// stack.
    pub fn copy_subtrees<'b>(
        &mut self,
        src: &Arena<'b>,
        roots: &[NodeId],
        parent: NodeId,
        mut convert: impl FnMut(&Node<'b>, Span) -> (Node<'a>, Span),
    ) {
        self.reserve_children(parent, roots.len());
        // `(original, where its id goes in a child range, parent copy)`;
        // the roots go to the end of `parent`'s list instead.
        let mut stack: Vec<(NodeId, Option<usize>, NodeId)> = Vec::new();
        for &root in roots {
            stack.push((root, None, parent));
            while let Some((original, slot, above)) = stack.pop() {
                let entry = &src.nodes[original.0];
                let (kind, span) = convert(&entry.kind, entry.span);
                let id = self.alloc(kind, span);
                let attrs = src.attrs(original);
                if !attrs.is_empty() {
                    self.attr_slot(id).extend_from_slice(attrs);
                }
                if let Some(owner) = src.extension_of(original) {
                    self.set_extension(id, owner);
                }
                match slot {
                    Some(at) => {
                        self.kids[at] = id;
                        self.parents[id.0] = Some(above);
                    }
                    None => self.push_child(above, id),
                }
                let children = src.children(original);
                if !children.is_empty() {
                    let start = self.kids.len();
                    self.kids.resize(start + children.len(), NodeId(0));
                    self.ranges[id.0] = Kids {
                        start,
                        len: children.len(),
                        cap: children.len(),
                    };
                    stack.extend(
                        children
                            .iter()
                            .enumerate()
                            .rev()
                            .map(|(at, &child)| (child, Some(start + at), id)),
                    );
                }
            }
        }
    }

    /// The arena with every node's kind and span replaced by what
    /// `convert` makes of them, given the node's id: a document moving
    /// to a new source takes its nodes along this way instead of
    /// copying them (decision 0068). The child lists, attributes,
    /// owners and parents stay as they are, and the node storage is
    /// reused in place.
    #[must_use]
    pub fn into_rebased<'b>(
        self,
        mut convert: impl FnMut(NodeId, Node<'a>, Span) -> (Node<'b>, Span),
    ) -> Arena<'b> {
        let nodes = self
            .nodes
            .into_iter()
            .enumerate()
            .map(|(at, entry)| {
                let (kind, span) = convert(NodeId(at), entry.kind, entry.span);
                NodeEntry { kind, span }
            })
            .collect();
        Arena {
            nodes,
            ranges: self.ranges,
            kids: self.kids,
            attrs: self.attrs,
            ext_owner: self.ext_owner,
            parents: self.parents,
            // A record of the old nodes says nothing about the new.
            changed: None,
            released: self.released,
        }
    }

    /// Empties every node of the subtrees under `roots`: each keeps its
    /// id but holds nothing (an empty thematic break with no span,
    /// children, attributes, owner or parent), and its text and other
    /// storage is freed. The roots stay in their parent's child list
    /// until the caller replaces it. An update releases the blocks it
    /// replaces this way, and [`compact`](Self::compact) reclaims the
    /// ids once they add up (decision 0068).
    pub fn release_subtrees(&mut self, roots: &[NodeId]) {
        let mut stack: Vec<NodeId> = roots.to_vec();
        while let Some(id) = stack.pop() {
            stack.extend_from_slice(self.children(id));
            self.nodes[id.0] = NodeEntry {
                kind: Node::ThematicBreak,
                span: Span::default(),
            };
            self.ranges[id.0] = Kids::default();
            self.parents[id.0] = None;
            if let Some(attrs) = self.attrs.get_mut(id.0) {
                *attrs = Vec::new();
            }
            if let Some(owner) = self.ext_owner.get_mut(id.0) {
                *owner = None;
            }
            self.released += 1;
        }
    }

    /// How many nodes [`release_subtrees`](Self::release_subtrees) has
    /// emptied since the arena was built or last compacted.
    #[must_use]
    pub fn released(&self) -> usize {
        self.released
    }

    /// Rebuilds the arena with only the nodes reachable from `root`,
    /// renumbered in document order with exactly full child lists, and
    /// returns the root's new id.
    /// Nodes move, so nothing is copied but the ids. Change tracking
    /// is not carried over.
    pub fn compact(&mut self, root: NodeId) -> NodeId {
        let mut old = std::mem::take(self);
        let mut new = Arena::new();
        new.reserve(old.nodes.len() - old.released.min(old.nodes.len()));
        // `(original, where its id goes in a child range, parent copy)`.
        let mut stack: Vec<(NodeId, Option<(usize, NodeId)>)> = vec![(root, None)];
        let mut new_root = NodeId(0);
        while let Some((original, slot)) = stack.pop() {
            let entry = std::mem::replace(
                &mut old.nodes[original.0],
                NodeEntry {
                    kind: Node::ThematicBreak,
                    span: Span::default(),
                },
            );
            let id = new.alloc(entry.kind, entry.span);
            if let Some(attrs) = old.attrs.get_mut(original.0) {
                if !attrs.is_empty() {
                    *new.attr_slot(id) = std::mem::take(attrs);
                }
            }
            if let Some(owner) = old.extension_of(original) {
                *new.owner_slot(id) = Some(owner);
            }
            match slot {
                Some((at, above)) => {
                    new.kids[at] = id;
                    new.parents[id.0] = Some(above);
                }
                None => new_root = id,
            }
            let children = old.children(original);
            if !children.is_empty() {
                let start = new.kids.len();
                new.kids.resize(start + children.len(), NodeId(0));
                new.ranges[id.0] = Kids {
                    start,
                    len: children.len(),
                    cap: children.len(),
                };
                stack.extend(
                    children
                        .iter()
                        .enumerate()
                        .rev()
                        .map(|(at, &child)| (child, Some((start + at, id)))),
                );
            }
        }
        *self = new;
        new_root
    }

    /// Makes room for `additional` more children of `parent`, so a pass
    /// that knows how many it will append moves the list at most once.
    pub fn reserve_children(&mut self, parent: NodeId, additional: usize) {
        self.room_for(parent, additional);
    }

    /// Makes room for `more` children after `parent`'s last one and
    /// returns its range. A range at the list's end grows in place;
    /// any other moves to the end with twice the room, so appends stay
    /// amortized constant and the room left behind stays within a
    /// constant factor of the children in use.
    fn room_for(&mut self, parent: NodeId, more: usize) -> Kids {
        let range = self.ranges[parent.0];
        let needed = range.len + more;
        if needed <= range.cap {
            return range;
        }
        let cap = needed.max(range.cap * 2).max(4);
        let start = if range.start + range.cap == self.kids.len() {
            range.start
        } else {
            let start = self.kids.len();
            self.kids.extend_from_within(range.range());
            start
        };
        self.kids.resize(start + cap, NodeId(0));
        let grown = Kids {
            start,
            len: range.len,
            cap,
        };
        self.ranges[parent.0] = grown;
        grown
    }

    /// Sets an attribute on a node, replacing a same-named attribute and
    /// keeping the first set order otherwise. Attributes carry extension
    /// state on a node the parse phase claimed; the renderer hands them
    /// to the claiming extension's render override.
    pub fn set_attr(&mut self, id: NodeId, name: impl Into<Name>, value: AttrValue) {
        let name = name.into();
        if self.attr(id, &name) == Some(&value) {
            return;
        }
        self.changed(id);
        let slot = self.attr_slot(id);
        if let Some(existing) = slot.iter_mut().find(|(n, _)| *n == name) {
            existing.1 = value;
        } else {
            slot.push((name, value));
        }
    }

    /// The named attribute's value on a node, if a hook set one.
    #[must_use]
    pub fn attr(&self, id: NodeId, name: &str) -> Option<&AttrValue> {
        self.attrs
            .get(id.0)
            .and_then(|attrs| attrs.iter().find(|(n, _)| n == name))
            .map(|(_, value)| value)
    }

    /// The attributes set on a node, in set order; empty when none were.
    #[must_use]
    pub fn attrs(&self, id: NodeId) -> &[(Name, AttrValue)] {
        self.attrs.get(id.0).map_or(&[], Vec::as_slice)
    }

    /// Marks the node as claimed by the extension at `index` in the
    /// parse options' extension list. A claimed node renders through
    /// that extension's [`Extension::render_override`](crate::extension::Extension::render_override()) hook instead of
    /// its built-in renderer.
    pub fn set_extension(&mut self, id: NodeId, index: usize) {
        if self.extension_of(id) == Some(index) {
            return;
        }
        self.changed(id);
        *self.owner_slot(id) = Some(index);
    }

    /// The index of the extension that claimed the node during parsing,
    /// if any.
    #[must_use]
    pub fn extension_of(&self, id: NodeId) -> Option<usize> {
        self.ext_owner.get(id.0).copied().flatten()
    }

    /// The attribute slot for `id`, grown to fit.
    fn attr_slot(&mut self, id: NodeId) -> &mut Vec<(Name, AttrValue)> {
        if self.attrs.len() <= id.0 {
            self.attrs.resize_with(id.0 + 1, Vec::new);
        }
        &mut self.attrs[id.0]
    }

    /// The owner slot for `id`, grown to fit.
    fn owner_slot(&mut self, id: NodeId) -> &mut Option<usize> {
        if self.ext_owner.len() <= id.0 {
            self.ext_owner.resize_with(id.0 + 1, || None);
        }
        &mut self.ext_owner[id.0]
    }

    /// Inserts `child` into `parent`'s children at `index`, shifting the
    /// rest right. Post-processing passes splice nodes this way: one
    /// text node becomes text, link and text again.
    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) {
        self.changed(parent);
        let range = self.room_for(parent, 1);
        let at = range.start + index.min(range.len);
        let end = range.start + range.len;
        self.kids.copy_within(at..end, at + 1);
        self.kids[at] = child;
        self.ranges[parent.0].len += 1;
        self.set_parent(child, parent);
    }

    /// Removes and returns the child of `parent` at `index`, if there
    /// is one. Post-processing passes drop the swallowed halves of
    /// merged text runs this way.
    pub fn remove_child(&mut self, parent: NodeId, index: usize) -> Option<NodeId> {
        let range = self.ranges[parent.0];
        if index >= range.len {
            return None;
        }
        self.changed(parent);
        let at = range.start + index;
        let kid = self.kids[at];
        self.kids.copy_within(at + 1..range.start + range.len, at);
        self.ranges[parent.0].len -= 1;
        self.clear_parent(kid);
        Some(kid)
    }

    /// Replaces all of `parent`'s children with `children`, in order.
    /// A pass that rebuilds a long child list (merging or splitting
    /// text runs) builds the new list and sets it once; doing the same
    /// with `insert_child` and `remove_child` shifts the list on every
    /// call, which is quadratic in the number of children.
    pub fn set_children(&mut self, parent: NodeId, children: Vec<NodeId>) {
        self.set_children_from(parent, &children);
    }

    /// Replaces all of `parent`'s children with a copy of `children`,
    /// in order: [`set_children`](Self::set_children) without handing
    /// over a vector.
    pub fn set_children_from(&mut self, parent: NodeId, children: &[NodeId]) {
        if self.children(parent) == children {
            return;
        }
        self.changed(parent);
        self.clear_children(parent);
        let range = self.room_for(parent, children.len());
        self.kids[range.start..range.start + children.len()].copy_from_slice(children);
        self.ranges[parent.0].len = children.len();
        for &kid in children {
            self.set_parent(kid, parent);
        }
    }

    /// Records `parent` as the container of `child`.
    fn set_parent(&mut self, child: NodeId, parent: NodeId) {
        self.parents[child.0] = Some(parent);
    }

    /// Clears the parent record of a detached child.
    fn clear_parent(&mut self, child: NodeId) {
        self.parents[child.0] = None;
    }

    /// Replaces the kind of node `id`, keeping span and children.
    pub fn set_kind(&mut self, id: NodeId, kind: Node<'a>) {
        self.changed(id);
        self.nodes[id.0].kind = kind;
    }

    /// Sets the source span of node `id`.
    pub fn set_span(&mut self, id: NodeId, span: Span) {
        if self.nodes[id.0].span != span {
            self.changed(id);
            self.nodes[id.0].span = span;
        }
    }

    /// Extends the span of node `id` to also cover `other`.
    pub fn extend_span(&mut self, id: NodeId, other: Span) {
        let span = self.nodes[id.0].span.join(other);
        self.set_span(id, span);
    }

    /// How many nodes the arena holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the arena holds no nodes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Iterates every allocated node in allocation order, including
    /// nodes that are not reachable from the root. Exporters that must
    /// check an invariant over the whole tree use this.
    pub fn iter(&self) -> impl Iterator<Item = NodeId> + '_ {
        (0..self.nodes.len()).map(NodeId)
    }
}
