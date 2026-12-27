//! The document tree: nodes in one arena, referred to by index.
//!
//! Storage is compact (decision 0072): a node's kind takes 32 bytes, with
//! the rare large payloads boxed; ids, spans and child ranges are 32-bit,
//! and attributes and owning extensions live in side tables that cost a
//! node 4 bytes each only once some node of the document has them. A
//! source is at most [`MAX_INPUT_BYTES`](crate::parser::MAX_INPUT_BYTES)
//! long, so its offsets fit.

use std::fmt;
use std::num::NonZeroU32;

use crate::extension::{AttrValue, ExtNode, Name};
use crate::node::Node;
use crate::span::Span;

/// A handle to a node in the [`Arena`].
///
/// Nodes are stored in one `Vec` and refer to each other by index, so there
/// is no reference counting and no per-node allocation. A handle takes
/// four bytes, and so does an `Option<NodeId>`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(NonZeroU32);

impl NodeId {
    /// A placeholder for child-list room not yet in use; never a node's
    /// id, because an arena holds fewer nodes.
    const VACANT: NodeId = NodeId(NonZeroU32::MAX);

    /// The numeric index of this node.
    #[must_use]
    pub fn index(self) -> usize {
        self.0.get() as usize - 1
    }

    /// The id of the node at `index`.
    ///
    /// # Panics
    /// When `index` is `u32::MAX - 1` or more: an arena holds fewer
    /// nodes. A document that large needs hundreds of gigabytes first.
    fn at(index: usize) -> NodeId {
        assert!(
            index < MAX_NODES,
            "an arena holds at most {MAX_NODES} nodes"
        );
        // Below `MAX_NODES`, the index plus one fits and is never
        // `VACANT`.
        NodeId(NonZeroU32::MIN.saturating_add(index as u32))
    }
}

/// The most nodes an arena holds: every id but `VACANT`'s.
const MAX_NODES: usize = u32::MAX as usize - 1;

impl fmt::Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeId({})", self.index())
    }
}

/// A position in the arena's storage, which is 32-bit: a source offset
/// or a place in the shared child list.
///
/// # Panics
/// When `at` does not fit in 32 bits. Source offsets fit because a
/// parse refuses a longer source; a child list that long needs
/// hundreds of gigabytes of nodes first.
fn narrow(at: usize) -> u32 {
    match u32::try_from(at) {
        Ok(at) => at,
        Err(_) => panic!("{at} is past the arena's 32-bit storage (inputs are at most 4 GiB)"),
    }
}

/// A source span as stored: 32-bit offsets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Offsets {
    start: u32,
    end: u32,
}

impl Offsets {
    fn pack(span: Span) -> Offsets {
        // The larger offset fits only when both do.
        narrow(span.start.max(span.end));
        Offsets {
            start: span.start as u32,
            end: span.end as u32,
        }
    }

    fn span(self) -> Span {
        Span::new(self.start as usize, self.end as usize)
    }
}

/// What the arena keeps of a node besides its kind: its span, where its
/// children are and its parent, together because a walk reads them
/// together and a new node pushes them at once.
#[derive(Debug, Clone, Copy, Default)]
struct Slot {
    span: Offsets,
    kids: Kids,
    parent: Option<NodeId>,
}

/// Where a node's children sit in the arena's shared child list: `len`
/// ids from `start`, with room for `cap` before the list must move.
#[derive(Debug, Clone, Copy, Default)]
struct Kids {
    start: u32,
    len: u32,
    cap: u32,
}

impl Kids {
    /// The range of `len` ids from `start`, with room for `cap`; `len`
    /// is at most `cap`.
    fn new(start: usize, len: usize, cap: usize) -> Kids {
        // The range's end fits only when its parts do.
        narrow(start + cap);
        Kids {
            start: start as u32,
            len: len as u32,
            cap: cap as u32,
        }
    }

    fn start(self) -> usize {
        self.start as usize
    }

    fn len(self) -> usize {
        self.len as usize
    }

    fn cap(self) -> usize {
        self.cap as usize
    }

    fn range(self) -> std::ops::Range<usize> {
        self.start()..self.start() + self.len()
    }
}

/// What a node held before a tracked write touched it: everything a
/// write can change.
#[derive(Debug, Clone)]
struct Snapshot<'a> {
    kind: Node<'a>,
    span: Span,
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
    /// Per-node kind, indexed by node id.
    nodes: Vec<Node<'a>>,
    /// Per-node span, child range and parent, indexed by node id.
    slots: Vec<Slot>,
    /// Every node's children, each node's in one contiguous range.
    /// Ranges a node moved out of stay behind unused.
    kids: Vec<NodeId>,
    /// Per-node place in `attr_lists`, plus one, indexed by node id;
    /// zero when the node has no attributes. Grown only as far as the
    /// last node a hook set an attribute on.
    attr_of: Vec<u32>,
    /// The attribute lists of the nodes that have any.
    attr_lists: Vec<Vec<(Name, AttrValue)>>,
    /// Per-node owning extension, plus one, indexed by node id: the
    /// extension's position in the parse options' extension list, set
    /// when the parse phase claims a built-in node for an extension;
    /// zero when no extension claimed it. Grown only as far as the last
    /// claimed node.
    ext_owner: Vec<u32>,
    /// While changes are tracked, each node a write touched, with what
    /// it held before the first such write (decision 0068).
    changed: Option<Tracked<'a>>,
    /// How many nodes [`release_subtrees`](Self::release_subtrees) emptied.
    released: usize,
    /// How many writes have touched the nodes: every call that notes a
    /// change for [`track_changes`](Self::track_changes), tracked or
    /// not, and every release and compaction. The same count before
    /// and after an extension's pass means the pass changed nothing.
    writes: u64,
    /// Emptied extension nodes from the documents a session parsed
    /// before, for [`extension_node`](Self::extension_node) to fill
    /// instead of allocating (decision 0097). Each keeps its own box,
    /// which is the allocation an extension node reuses.
    #[allow(clippy::vec_box)]
    ext_pool: Vec<Box<ExtNode>>,
}

/// An emptied arena's vectors, which a [`Session`](crate::Session)
/// keeps between documents so the next parse reuses their capacity.
#[derive(Default)]
pub(crate) struct Storage {
    nodes: Vec<Node<'static>>,
    slots: Vec<Slot>,
    kids: Vec<NodeId>,
    attr_of: Vec<u32>,
    attr_lists: Vec<Vec<(Name, AttrValue)>>,
    ext_owner: Vec<u32>,
    #[allow(clippy::vec_box)]
    ext_pool: Vec<Box<ExtNode>>,
}

#[cfg(feature = "_incremental-seam")]
impl Storage {
    /// Caps pooled extension boxes so an isolated large parse never retains
    /// unbounded dead heap across steady-state single-page edits.
    pub(crate) fn trim_ext_pool(&mut self, max: usize) {
        if self.ext_pool.len() > max {
            self.ext_pool.truncate(max);
            self.ext_pool.shrink_to(max);
        }
    }
}

impl<'a> Arena<'a> {
    /// Creates an empty arena.
    #[must_use]
    pub fn new() -> Self {
        Arena {
            nodes: Vec::new(),
            slots: Vec::new(),
            kids: Vec::new(),
            attr_of: Vec::new(),
            attr_lists: Vec::new(),
            ext_owner: Vec::new(),
            changed: None,
            released: 0,
            writes: 0,
            ext_pool: Vec::new(),
        }
    }

    /// An arena that stores its nodes in `storage`'s vectors, which a
    /// [`Session`](crate::Session) kept from an earlier document.
    pub(crate) fn from_storage(storage: Storage) -> Self {
        Arena {
            nodes: crate::session::reuse(storage.nodes),
            slots: storage.slots,
            kids: storage.kids,
            attr_of: storage.attr_of,
            attr_lists: storage.attr_lists,
            ext_owner: storage.ext_owner,
            changed: None,
            released: 0,
            writes: 0,
            ext_pool: storage.ext_pool,
        }
    }

    /// Empties the arena and keeps its vectors' capacity for the next
    /// document a [`Session`](crate::Session) parses.
    pub(crate) fn into_storage(mut self) -> Storage {
        // The extension nodes keep their allocations for the next
        // document's, emptied.
        for node in self.nodes.drain(..) {
            if let Node::Extension(mut ext) = node {
                ext.kind = Name::from_static("");
                ext.attrs.clear();
                self.ext_pool.push(ext);
            }
        }
        let mut storage = Storage {
            nodes: crate::session::reuse(self.nodes),
            slots: self.slots,
            kids: self.kids,
            attr_of: self.attr_of,
            attr_lists: self.attr_lists,
            ext_owner: self.ext_owner,
            ext_pool: self.ext_pool,
        };
        storage.slots.clear();
        storage.kids.clear();
        storage.attr_of.clear();
        storage.attr_lists.clear();
        storage.ext_owner.clear();
        storage
    }

    /// Starts recording which nodes later writes change, forgetting any
    /// earlier record. Writes touch the node itself for
    /// [`set_kind`](Self::set_kind), [`set_span`](Self::set_span),
    /// [`set_attr`](Self::set_attr), [`kind_mut`](Self::kind_mut) and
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
                self.span(*id) != before.span
                    || self.nodes[id.index()] != before.kind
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
        self.writes = self.writes.wrapping_add(1);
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
        let (word, bit) = (id.index() / 64, 1u64 << (id.index() % 64));
        if touched.seen.get(word).is_some_and(|bits| bits & bit != 0) {
            return;
        }
        let snapshot = Snapshot {
            kind: self.nodes[id.index()].clone(),
            span: self.span(id),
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
        self.slots.reserve(additional);
        self.kids.reserve(additional);
    }

    /// Allocates a node with no children and returns its id.
    ///
    /// # Panics
    /// When the arena already holds `u32::MAX - 1` nodes, or `span` ends
    /// past 4 GiB, which no parsed source reaches.
    pub fn alloc(&mut self, kind: Node<'a>, span: Span) -> NodeId {
        let id = NodeId::at(self.nodes.len());
        self.nodes.push(kind);
        self.slots.push(Slot {
            span: Offsets::pack(span),
            kids: Kids::default(),
            parent: None,
        });
        id
    }

    /// An extension node of `kind` with `attrs`, the node
    /// `Node::Extension(Box::new(ExtNode { kind, attrs }))` is, to
    /// [`alloc`](Self::alloc) or [`set_kind`](Self::set_kind). Through
    /// a [`Session`](crate::Session), it takes the storage of an
    /// extension node an earlier document dropped instead of
    /// allocating its own (decision 0097).
    #[inline]
    pub fn extension_node(
        &mut self,
        kind: impl Into<Name>,
        attrs: Vec<(Name, AttrValue)>,
    ) -> Node<'a> {
        let kind = kind.into();
        Node::Extension(match self.ext_pool.pop() {
            Some(mut ext) => {
                ext.kind = kind;
                // A list with room of its own replaces the kept one; an
                // empty one has none and leaves the kept one's.
                if attrs.capacity() > 0 {
                    ext.attrs = attrs;
                }
                ext
            }
            None => Box::new(ExtNode { kind, attrs }),
        })
    }

    /// Allocates an extension node of `kind` with `attrs` (see
    /// [`extension_node`](Self::extension_node)) and returns its id.
    #[inline]
    pub fn alloc_extension(
        &mut self,
        kind: impl Into<Name>,
        attrs: Vec<(Name, AttrValue)>,
        span: Span,
    ) -> NodeId {
        let node = self.extension_node(kind, attrs);
        self.alloc(node, span)
    }

    /// Allocates an extension node of `kind` reusing a pooled `Box<ExtNode>`
    /// and its `attrs` buffer capacity, populating attributes via `fill`.
    /// Not part of the stable API.
    #[cfg(feature = "_incremental-seam")]
    #[doc(hidden)]
    #[inline]
    pub fn alloc_extension_with(
        &mut self,
        kind: impl Into<Name>,
        span: Span,
        fill: impl FnOnce(&mut Vec<(Name, AttrValue)>),
    ) -> NodeId {
        let kind = kind.into();
        let mut ext = match self.ext_pool.pop() {
            Some(mut ext) => {
                ext.kind = kind;
                ext.attrs.clear();
                ext
            }
            None => Box::new(ExtNode {
                kind,
                attrs: Vec::new(),
            }),
        };
        fill(&mut ext.attrs);
        self.alloc(Node::Extension(ext), span)
    }

    /// The kind of node `id` holds.
    #[must_use]
    pub fn kind(&self, id: NodeId) -> &Node<'a> {
        &self.nodes[id.index()]
    }

    /// The kind of node `id` holds, to change in place. While changes
    /// are tracked, this records `id` as changed whatever the caller
    /// then does.
    pub fn kind_mut(&mut self, id: NodeId) -> &mut Node<'a> {
        self.changed(id);
        &mut self.nodes[id.index()]
    }

    /// The source span of node `id`.
    #[must_use]
    pub fn span(&self, id: NodeId) -> Span {
        self.slots[id.index()].span.span()
    }

    /// The children of node `id`, in document order.
    #[must_use]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.kids[self.slots[id.index()].kids.range()]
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
        self.slots[id.index()].parent
    }

    /// Appends `child` as the last child of `parent`.
    pub fn push_child(&mut self, parent: NodeId, child: NodeId) {
        self.changed(parent);
        let range = self.room_for(parent, 1);
        self.kids[range.start() + range.len()] = child;
        self.slots[parent.index()].kids.len += 1;
        self.set_parent(child, parent);
    }

    /// Appends `child` to a `parent` that will hold just this child,
    /// or just one more: a first child gets room for itself alone,
    /// where [`push_child`](Self::push_child) leaves room for a few. A
    /// leaf block's text is such a child.
    pub(crate) fn push_only_child(&mut self, parent: NodeId, child: NodeId) {
        if self.slots[parent.index()].kids.cap() > 0 {
            return self.push_child(parent, child);
        }
        self.changed(parent);
        let start = self.kids.len();
        self.kids.push(child);
        self.slots[parent.index()].kids = Kids::new(start, 1, 1);
        self.set_parent(child, parent);
    }

    /// Makes the node `id` over as a node of `kind` at `span`, keeping
    /// its place under its parent. The inline phase turns a leaf block's
    /// text node into the first inline node of that text this way, so
    /// the text node leaves nothing dead behind.
    pub(crate) fn remake(&mut self, id: NodeId, kind: Node<'a>, span: Span) {
        self.changed(id);
        self.nodes[id.index()] = kind;
        self.slots[id.index()].span = Offsets::pack(span);
    }

    /// Allocates a node with no children whose parent will be `parent`:
    /// a pass that builds a subtree in one go records each node's
    /// parent as it makes the node, and then gives each parent its
    /// whole child list with [`fill_children`](Self::fill_children).
    #[inline]
    pub(crate) fn alloc_under(&mut self, kind: Node<'a>, span: Span, parent: NodeId) -> NodeId {
        let id = NodeId::at(self.nodes.len());
        self.nodes.push(kind);
        self.slots.push(Slot {
            span: Offsets::pack(span),
            kids: Kids::default(),
            parent: Some(parent),
        });
        id
    }

    /// [`remake`](Self::remake) for a node that will be a child of
    /// `parent`, as [`alloc_under`](Self::alloc_under) makes one.
    pub(crate) fn remake_under(&mut self, id: NodeId, kind: Node<'a>, span: Span, parent: NodeId) {
        self.remake(id, kind, span);
        self.set_parent(id, parent);
    }

    /// Gives `parent`, which has no children, `children` as its child
    /// list, in exactly their room when its own is too small. Each child
    /// already records `parent` as its parent, as
    /// [`alloc_under`](Self::alloc_under) and
    /// [`remake_under`](Self::remake_under) leave it.
    pub(crate) fn fill_children(&mut self, parent: NodeId, children: &[NodeId]) {
        debug_assert_eq!(self.slots[parent.index()].kids.len(), 0);
        debug_assert!(
            children
                .iter()
                .all(|&child| self.slots[child.index()].parent == Some(parent))
        );
        if children.is_empty() {
            return;
        }
        self.changed(parent);
        let range = self.slots[parent.index()].kids;
        let (start, cap) = if children.len() <= range.cap() {
            let start = range.start();
            self.kids[start..start + children.len()].copy_from_slice(children);
            (start, range.cap())
        } else {
            let start = self.kids.len();
            self.kids.extend_from_slice(children);
            (start, children.len())
        };
        self.slots[parent.index()].kids = Kids::new(start, children.len(), cap);
    }

    /// Sets the span of node `id`, which the pass running now made, so
    /// no record of changes holds it.
    pub(crate) fn set_new_span(&mut self, id: NodeId, span: Span) {
        self.slots[id.index()].span = Offsets::pack(span);
    }

    /// Removes and returns the last child of `parent`, if any.
    pub fn pop_child(&mut self, parent: NodeId) -> Option<NodeId> {
        if self.slots[parent.index()].kids.len == 0 {
            return None;
        }
        self.changed(parent);
        let range = &mut self.slots[parent.index()].kids;
        range.len -= 1;
        let kid = self.kids[range.start() + range.len()];
        self.clear_parent(kid);
        Some(kid)
    }

    /// Detaches every child of `parent`, keeping the nodes themselves.
    pub fn clear_children(&mut self, parent: NodeId) {
        let range = self.slots[parent.index()].kids;
        if range.len > 0 {
            self.changed(parent);
        }
        for at in range.range() {
            let kid = self.kids[at];
            self.clear_parent(kid);
        }
        self.slots[parent.index()].kids.len = 0;
    }

    /// Detaches every child of `parent` and returns them in order, so
    /// a pass can wrap them in a new node or move them elsewhere.
    pub fn take_children(&mut self, parent: NodeId) -> Vec<NodeId> {
        let range = self.slots[parent.index()].kids;
        if range.len > 0 {
            self.changed(parent);
        }
        let kids = self.kids[range.range()].to_vec();
        self.slots[parent.index()].kids.len = 0;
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
                let (kind, span) = convert(src.kind(original), src.span(original));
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
                        self.slots[id.index()].parent = Some(above);
                    }
                    None => self.push_child(above, id),
                }
                let children = src.children(original);
                if !children.is_empty() {
                    let start = self.kids.len();
                    self.kids.resize(start + children.len(), NodeId::VACANT);
                    self.slots[id.index()].kids = Kids::new(start, children.len(), children.len());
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
    ///
    /// # Panics
    /// When `convert` returns a span that ends past 4 GiB, which no
    /// parsed source reaches.
    #[must_use]
    pub fn into_rebased<'b>(
        self,
        mut convert: impl FnMut(NodeId, Node<'a>, Span) -> (Node<'b>, Span),
    ) -> Arena<'b> {
        let mut slots = self.slots;
        let nodes = self
            .nodes
            .into_iter()
            .zip(slots.iter_mut())
            .enumerate()
            .map(|(at, (kind, slot))| {
                let (kind, span) = convert(NodeId::at(at), kind, slot.span.span());
                slot.span = Offsets::pack(span);
                kind
            })
            .collect();
        Arena {
            nodes,
            slots,
            kids: self.kids,
            attr_of: self.attr_of,
            attr_lists: self.attr_lists,
            ext_owner: self.ext_owner,
            // A record of the old nodes says nothing about the new.
            changed: None,
            released: self.released,
            writes: self.writes,
            ext_pool: self.ext_pool,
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
        self.writes = self.writes.wrapping_add(1);
        let mut stack: Vec<NodeId> = roots.to_vec();
        while let Some(id) = stack.pop() {
            stack.extend_from_slice(self.children(id));
            self.nodes[id.index()] = Node::ThematicBreak;
            self.slots[id.index()] = Slot::default();
            if let Some(attrs) = self.attr_list_mut(id) {
                *attrs = Vec::new();
            }
            if let Some(owner) = self.ext_owner.get_mut(id.index()) {
                *owner = 0;
            }
            self.released += 1;
        }
    }

    /// How many writes have touched the nodes so far: two equal counts
    /// mean nothing changed between the two reads.
    pub(crate) fn writes(&self) -> u64 {
        self.writes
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
        let mut new_root = root;
        while let Some((original, slot)) = stack.pop() {
            let kind = std::mem::replace(&mut old.nodes[original.index()], Node::ThematicBreak);
            let id = new.alloc(kind, old.span(original));
            if let Some(attrs) = old.attr_list_mut(original) {
                if !attrs.is_empty() {
                    *new.attr_slot(id) = std::mem::take(attrs);
                }
            }
            if let Some(owner) = old.extension_of(original) {
                new.set_owner(id, owner);
            }
            match slot {
                Some((at, above)) => {
                    new.kids[at] = id;
                    new.slots[id.index()].parent = Some(above);
                }
                None => new_root = id,
            }
            let children = old.children(original);
            if !children.is_empty() {
                let start = new.kids.len();
                new.kids.resize(start + children.len(), NodeId::VACANT);
                new.slots[id.index()].kids = Kids::new(start, children.len(), children.len());
                stack.extend(
                    children
                        .iter()
                        .enumerate()
                        .rev()
                        .map(|(at, &child)| (child, Some((start + at, id)))),
                );
            }
        }
        new.writes = old.writes.wrapping_add(1);
        new.ext_pool = std::mem::take(&mut old.ext_pool);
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
        let range = self.slots[parent.index()].kids;
        let needed = range.len() + more;
        if needed <= range.cap() {
            return range;
        }
        let cap = needed.max(range.cap() * 2).max(4);
        let start = if range.cap() == 0 {
            // A first child: nothing to move, the room opens at the end.
            self.kids.len()
        } else if range.start() + range.cap() == self.kids.len() {
            range.start()
        } else {
            let start = self.kids.len();
            self.kids.extend_from_within(range.range());
            start
        };
        self.kids.resize(start + cap, NodeId::VACANT);
        let grown = Kids::new(start, range.len(), cap);
        self.slots[parent.index()].kids = grown;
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

    /// Replaces every attribute on a node with `attrs`, in order. A pass
    /// that merges many attributes into one node builds the list and sets
    /// it once; doing the same with [`set_attr`](Self::set_attr) searches
    /// the list on every call, which is quadratic in its length. The names
    /// should be distinct: only the first of two alike is ever found.
    pub fn set_attrs(&mut self, id: NodeId, attrs: Vec<(Name, AttrValue)>) {
        if self.attrs(id) == attrs {
            return;
        }
        self.changed(id);
        *self.attr_slot(id) = attrs;
    }

    /// The named attribute's value on a node, if a hook set one.
    #[must_use]
    pub fn attr(&self, id: NodeId, name: &str) -> Option<&AttrValue> {
        self.attrs(id)
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, value)| value)
    }

    /// The attributes set on a node, in set order; empty when none were.
    #[must_use]
    pub fn attrs(&self, id: NodeId) -> &[(Name, AttrValue)] {
        match self.attr_of.get(id.index()) {
            Some(&list) if list > 0 => &self.attr_lists[list as usize - 1],
            _ => &[],
        }
    }

    /// Marks the node as claimed by the extension at `index` in the
    /// parse options' extension list. A claimed node renders through
    /// that extension's [`Extension::render_override`](crate::extension::Extension::render_override()) hook instead of
    /// its built-in renderer.
    ///
    /// # Panics
    /// When `index` is `u32::MAX - 1` or more; an options value holds
    /// fewer extensions.
    pub fn set_extension(&mut self, id: NodeId, index: usize) {
        if self.extension_of(id) == Some(index) {
            return;
        }
        self.changed(id);
        self.set_owner(id, index);
    }

    /// Whether any node may be claimed by an extension: false when
    /// none was, so [`Self::extension_of`] is `None` for every node.
    pub(crate) fn claims_any(&self) -> bool {
        !self.ext_owner.is_empty()
    }

    /// Every node's kind and parent, in id order.
    pub(crate) fn parents(&self) -> impl Iterator<Item = (&Node<'a>, Option<NodeId>)> {
        self.nodes
            .iter()
            .zip(&self.slots)
            .map(|(kind, slot)| (kind, slot.parent))
    }

    /// The index of the extension that claimed the node during parsing,
    /// if any.
    #[must_use]
    pub fn extension_of(&self, id: NodeId) -> Option<usize> {
        match self.ext_owner.get(id.index()) {
            Some(&owner) if owner > 0 => Some(owner as usize - 1),
            _ => None,
        }
    }

    /// The attribute list of `id`, if it has one.
    fn attr_list_mut(&mut self, id: NodeId) -> Option<&mut Vec<(Name, AttrValue)>> {
        match self.attr_of.get(id.index()) {
            Some(&list) if list > 0 => Some(&mut self.attr_lists[list as usize - 1]),
            _ => None,
        }
    }

    /// The attribute list of `id`, made when it has none.
    fn attr_slot(&mut self, id: NodeId) -> &mut Vec<(Name, AttrValue)> {
        if self.attr_of.len() <= id.index() {
            self.attr_of.resize(id.index() + 1, 0);
        }
        if self.attr_of[id.index()] == 0 {
            self.attr_lists.push(Vec::new());
            self.attr_of[id.index()] = narrow(self.attr_lists.len());
        }
        let list = self.attr_of[id.index()] as usize - 1;
        &mut self.attr_lists[list]
    }

    /// Records the extension at `index` as the owner of `id`.
    fn set_owner(&mut self, id: NodeId, index: usize) {
        if self.ext_owner.len() <= id.index() {
            self.ext_owner.resize(id.index() + 1, 0);
        }
        self.ext_owner[id.index()] = match u32::try_from(index + 1) {
            Ok(owner) if owner < u32::MAX => owner,
            _ => panic!("an extension index past {} cannot own a node", u32::MAX - 2),
        };
    }

    /// Inserts `child` into `parent`'s children at `index`, shifting the
    /// rest right. Post-processing passes splice nodes this way: one
    /// text node becomes text, link and text again.
    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) {
        self.changed(parent);
        let range = self.room_for(parent, 1);
        let at = range.start() + index.min(range.len());
        let end = range.start() + range.len();
        self.kids.copy_within(at..end, at + 1);
        self.kids[at] = child;
        self.slots[parent.index()].kids.len += 1;
        self.set_parent(child, parent);
    }

    /// Removes and returns the child of `parent` at `index`, if there
    /// is one. Post-processing passes drop the swallowed halves of
    /// merged text runs this way.
    pub fn remove_child(&mut self, parent: NodeId, index: usize) -> Option<NodeId> {
        let range = self.slots[parent.index()].kids;
        if index >= range.len() {
            return None;
        }
        self.changed(parent);
        let at = range.start() + index;
        let kid = self.kids[at];
        self.kids
            .copy_within(at + 1..range.start() + range.len(), at);
        self.slots[parent.index()].kids.len -= 1;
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
        self.kids[range.start()..range.start() + children.len()].copy_from_slice(children);
        self.slots[parent.index()].kids.len = narrow(children.len());
        for &kid in children {
            self.set_parent(kid, parent);
        }
    }

    /// Records `parent` as the container of `child`.
    fn set_parent(&mut self, child: NodeId, parent: NodeId) {
        self.slots[child.index()].parent = Some(parent);
    }

    /// Clears the parent record of a detached child.
    fn clear_parent(&mut self, child: NodeId) {
        self.slots[child.index()].parent = None;
    }

    /// Replaces the kind of node `id`, keeping span and children.
    pub fn set_kind(&mut self, id: NodeId, kind: Node<'a>) {
        self.changed(id);
        self.nodes[id.index()] = kind;
    }

    /// Sets the source span of node `id`.
    ///
    /// # Panics
    /// When `span` ends past 4 GiB, which no parsed source reaches.
    pub fn set_span(&mut self, id: NodeId, span: Span) {
        let packed = Offsets::pack(span);
        if self.slots[id.index()].span != packed {
            self.changed(id);
            self.slots[id.index()].span = packed;
        }
    }

    /// Extends the span of node `id` to also cover `other`.
    pub fn extend_span(&mut self, id: NodeId, other: Span) {
        let span = self.span(id).join(other);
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
        (0..self.nodes.len()).map(NodeId::at)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Storage {
    /// Total heap backing capacity retained by this recycled arena storage, in
    /// bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        let attr_inner = self.attr_lists.iter().fold(0usize, |acc, v| {
            acc.saturating_add(
                v.capacity()
                    .saturating_mul(core::mem::size_of::<(Name, AttrValue)>()),
            )
        });
        let ext_inner = self.ext_pool.iter().fold(0usize, |acc, b| {
            acc.saturating_add(core::mem::size_of::<ExtNode>())
                .saturating_add(
                    b.attrs
                        .capacity()
                        .saturating_mul(core::mem::size_of::<(Name, AttrValue)>()),
                )
        });
        self.nodes
            .capacity()
            .saturating_mul(core::mem::size_of::<Node<'static>>())
            .saturating_add(
                self.slots
                    .capacity()
                    .saturating_mul(core::mem::size_of::<Slot>()),
            )
            .saturating_add(
                self.kids
                    .capacity()
                    .saturating_mul(core::mem::size_of::<NodeId>()),
            )
            .saturating_add(
                self.attr_of
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u32>()),
            )
            .saturating_add(
                self.attr_lists
                    .capacity()
                    .saturating_mul(core::mem::size_of::<Vec<(Name, AttrValue)>>()),
            )
            .saturating_add(attr_inner)
            .saturating_add(
                self.ext_owner
                    .capacity()
                    .saturating_mul(core::mem::size_of::<u32>()),
            )
            .saturating_add(
                self.ext_pool
                    .capacity()
                    .saturating_mul(core::mem::size_of::<Box<ExtNode>>()),
            )
            .saturating_add(ext_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::Arena;
    use crate::node::Node;
    use crate::span::Span;
    use std::borrow::Cow;

    fn text(arena: &mut Arena<'static>, content: &'static str) -> super::NodeId {
        arena.alloc(
            Node::Text(Cow::Borrowed(content)),
            Span::new(0, content.len()),
        )
    }

    #[test]
    fn a_filled_child_list_holds_the_children_made_under_it() {
        let mut arena = Arena::new();
        let parent = arena.alloc(Node::Paragraph, Span::new(0, 9));
        let kids: Vec<_> = ["a", "b", "c"]
            .map(|c| arena.alloc_under(Node::Text(Cow::Borrowed(c)), Span::new(0, 1), parent))
            .to_vec();
        arena.fill_children(parent, &kids);
        assert_eq!(arena.children(parent), kids.as_slice());
        assert!(kids.iter().all(|&kid| arena.parent(kid) == Some(parent)));
        assert_eq!(arena.last_child(parent), Some(kids[2]));
        // Nothing is filled from an empty list.
        let empty = arena.alloc(Node::Emphasis, Span::new(0, 2));
        arena.fill_children(empty, &[]);
        assert!(arena.children(empty).is_empty());
    }

    #[test]
    fn a_filled_list_takes_its_old_room_when_the_children_fit() {
        let mut arena = Arena::new();
        let parent = arena.alloc(Node::Paragraph, Span::new(0, 9));
        let only = text(&mut arena, "a");
        arena.push_only_child(parent, only);
        arena.clear_children(parent);
        let places = arena.kids.len();
        let first = arena.alloc_under(Node::Emphasis, Span::new(0, 3), parent);
        arena.fill_children(parent, &[first]);
        assert_eq!(arena.children(parent), [first]);
        assert_eq!(arena.kids.len(), places, "one child fits the old place");
        // Children that do not fit take exactly their own room, and a
        // later child still finds a place.
        arena.clear_children(parent);
        let kids: Vec<_> = ["b", "c", "d"]
            .map(|c| arena.alloc_under(Node::Text(Cow::Borrowed(c)), Span::new(0, 1), parent))
            .to_vec();
        arena.fill_children(parent, &kids);
        assert_eq!(arena.children(parent), kids.as_slice());
        assert_eq!(arena.kids.len(), places + 3);
        let more = text(&mut arena, "e");
        arena.push_child(parent, more);
        assert_eq!(arena.children(parent)[3], more);
    }

    #[test]
    fn an_only_child_takes_exactly_one_place() {
        let mut arena = Arena::new();
        let parent = arena.alloc(Node::Paragraph, Span::new(0, 1));
        let only = text(&mut arena, "a");
        arena.push_only_child(parent, only);
        assert_eq!(arena.children(parent), [only]);
        assert_eq!(arena.parent(only), Some(parent));
        // A second child still fits: the list moves to where it has room.
        let more = text(&mut arena, "b");
        arena.push_only_child(parent, more);
        assert_eq!(arena.children(parent), [only, more]);
    }

    #[test]
    fn a_remade_node_keeps_its_place_under_its_parent() {
        let mut arena = Arena::new();
        let parent = arena.alloc(Node::Paragraph, Span::new(0, 6));
        let child = text(&mut arena, "a");
        arena.push_only_child(parent, child);
        arena.remake(child, Node::Emphasis, Span::new(2, 5));
        assert_eq!(arena.children(parent), [child]);
        assert!(matches!(arena.kind(child), Node::Emphasis));
        assert_eq!(arena.span(child), Span::new(2, 5));
        // Its own child list fills as any node's does.
        let inner = arena.alloc_under(Node::Text(Cow::Borrowed("b")), Span::new(3, 4), child);
        arena.fill_children(child, &[inner]);
        assert_eq!(arena.children(child), [inner]);
        assert_eq!(arena.parent(inner), Some(child));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn kept_storage_counts_the_extension_nodes_it_pools() {
        use super::{AttrValue, ExtNode, Name};
        use core::mem::size_of;
        let mut plain = Arena::new();
        plain.alloc(Node::Paragraph, Span::new(0, 1));
        let plain = plain.into_storage().retained_bytes();
        // The same one node, but an extension node whose attribute list
        // has room for four: the session keeps both for the next
        // document, so both count.
        let mut arena = Arena::new();
        arena.alloc_extension("note", Vec::with_capacity(4), Span::new(0, 1));
        let storage = arena.into_storage();
        assert_eq!(storage.ext_pool.len(), 1);
        let kept = size_of::<ExtNode>() + 4 * size_of::<(Name, AttrValue)>();
        assert!(
            storage.retained_bytes() >= plain + kept,
            "{} retained, {plain} without the extension node, {kept} for it",
            storage.retained_bytes()
        );
    }
}
