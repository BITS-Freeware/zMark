//! Persistent cache-line-aligned Structure-of-Arrays B-tree over [`BlockPage`]s.
//!
//! Branching factor `B` is frozen at `16` (exact `64 B` x86_64/`wasm32` and
//! `128 B` Apple Silicon cache-line alignment; height 3 on 1 MiB documents).
//!
//! Leaves are stored directly as `Child::Leaf(Arc<BlockPage>)` with zero
//! internal-node wrapper overhead; internal nodes live directly in
//! `Arc<InternalNode>` with `align(128)` on `aarch64` and `align(64)` on
//! `x86_64`/`wasm32`.

use std::sync::Arc;

use super::EditError;
use super::page::{BlockPage, FLAG_DIRTY_HTML, FLAG_REF_CAPPED, utf16_len_u64};

/// Frozen compile-time branching factor `B = 16`.
pub(crate) const B: usize = 16;

/// Minimum children per non-root internal node (`B / 2`).
const MIN_CHILDREN: usize = B / 2;

#[inline]
fn checked_add_u64(a: u64, b: u64) -> Result<u64, EditError> {
    a.checked_add(b).ok_or(EditError::HtmlLengthOverflow)
}

/// Summary counters for one B-tree subtree.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct NodeSummary {
    pub(crate) bytes: u32,
    pub(crate) utf16: u32,
    pub(crate) html_bytes: u64,
    pub(crate) html_utf16: u64,
    pub(crate) blocks: u32,
    pub(crate) flags: u16,
    pub(crate) leaves: u32,
    pub(crate) ref_expansion: u32,
}

/// Child slot of an [`InternalNode`]: direct `Arc<InternalNode>` or direct
/// `Arc<BlockPage>` (zero extra wrapper allocation for leaves!).
#[derive(Clone)]
pub(crate) enum Child {
    Internal(Arc<InternalNode>),
    Leaf(Arc<BlockPage>),
}

/// Cache-line-aligned SoA internal node.
///
/// `align(128)` on `aarch64` (Apple Silicon M4/M5 128 B cache line) and
/// `align(64)` on `x86_64`/`wasm32`, guaranteeing `ArcInner<InternalNode>`
/// aligns `child_bytes` to a cache-line boundary.
#[cfg_attr(target_arch = "aarch64", repr(C, align(128)))]
#[cfg_attr(not(target_arch = "aarch64"), repr(C, align(64)))]
#[derive(Clone)]
pub(crate) struct InternalNode {
    pub(crate) child_bytes: [u32; B],
    pub(crate) child_utf16: [u32; B],
    pub(crate) child_html_bytes: [u64; B],
    pub(crate) child_html_utf16: [u64; B],
    pub(crate) child_blocks: [u32; B],
    pub(crate) child_flags: [u16; B],
    pub(crate) len: u8,
    pub(crate) height: u8,
    _pad: [u8; 6],
    pub(crate) child_leaves: [u32; B],
    pub(crate) child_ref_expansion: [u32; B],
    pub(crate) children: [Option<Child>; B],
}

#[cfg(target_arch = "aarch64")]
const _: () = {
    assert!(std::mem::align_of::<InternalNode>() == 128);
    assert!(std::mem::size_of::<InternalNode>() == 896);
};
#[cfg(all(not(target_arch = "aarch64"), target_pointer_width = "64"))]
const _: () = {
    assert!(std::mem::align_of::<InternalNode>() == 64);
    assert!(std::mem::size_of::<InternalNode>() == 896);
};
#[cfg(all(not(target_arch = "aarch64"), target_pointer_width = "32"))]
const _: () = {
    assert!(std::mem::align_of::<InternalNode>() == 64);
    assert!(std::mem::size_of::<InternalNode>() == 768);
};

impl InternalNode {
    fn empty(height: u8) -> Self {
        Self {
            child_bytes: [0; B],
            child_utf16: [0; B],
            child_html_bytes: [0; B],
            child_html_utf16: [0; B],
            child_blocks: [0; B],
            child_flags: [0; B],
            len: 0,
            height,
            _pad: [0; 6],
            child_leaves: [0; B],
            child_ref_expansion: [0; B],
            children: std::array::from_fn(|_| None),
        }
    }

    fn push_child(&mut self, child: Child) -> Result<(), EditError> {
        let idx = self.len as usize;
        debug_assert!(idx < B);
        let s = child.summary()?;
        self.child_bytes[idx] = s.bytes;
        self.child_utf16[idx] = s.utf16;
        self.child_html_bytes[idx] = s.html_bytes;
        self.child_html_utf16[idx] = s.html_utf16;
        self.child_blocks[idx] = s.blocks;
        self.child_flags[idx] = s.flags;
        self.child_leaves[idx] = s.leaves;
        self.child_ref_expansion[idx] = s.ref_expansion;
        self.children[idx] = Some(child);
        self.len += 1;
        Ok(())
    }

    fn set_child_summary(&mut self, idx: usize, s: NodeSummary) {
        self.child_bytes[idx] = s.bytes;
        self.child_utf16[idx] = s.utf16;
        self.child_html_bytes[idx] = s.html_bytes;
        self.child_html_utf16[idx] = s.html_utf16;
        self.child_blocks[idx] = s.blocks;
        self.child_flags[idx] = s.flags;
        self.child_leaves[idx] = s.leaves;
        self.child_ref_expansion[idx] = s.ref_expansion;
    }

    fn summary(&self) -> Result<NodeSummary, EditError> {
        let n = self.len as usize;
        let mut s = NodeSummary::default();
        for i in 0..n {
            s.bytes = s.bytes.saturating_add(self.child_bytes[i]);
            s.utf16 = s.utf16.saturating_add(self.child_utf16[i]);
            s.html_bytes = checked_add_u64(s.html_bytes, self.child_html_bytes[i])?;
            s.html_utf16 = checked_add_u64(s.html_utf16, self.child_html_utf16[i])?;
            s.blocks = s.blocks.saturating_add(self.child_blocks[i]);
            s.flags |= self.child_flags[i];
            s.leaves = s.leaves.saturating_add(self.child_leaves[i]);
            s.ref_expansion = s.ref_expansion.saturating_add(self.child_ref_expansion[i]);
        }
        Ok(s)
    }

    fn child_ref(&self, idx: usize) -> &Child {
        self.children[idx].as_ref().expect("valid child slot")
    }

    fn take_children(&mut self) -> Vec<Child> {
        let n = self.len as usize;
        let mut out = Vec::with_capacity(n);
        for slot in self.children.iter_mut().take(n) {
            out.push(slot.take().expect("valid child slot"));
        }
        self.len = 0;
        out
    }

    fn from_children(height: u8, kids: Vec<Child>) -> Result<Self, EditError> {
        debug_assert!(!kids.is_empty() && kids.len() <= B);
        let mut node = Self::empty(height);
        for kid in kids {
            node.push_child(kid)?;
        }
        Ok(node)
    }
}

impl Child {
    #[inline]
    pub(crate) fn height(&self) -> u8 {
        match self {
            Child::Leaf(_) => 0,
            Child::Internal(n) => n.height,
        }
    }

    pub(crate) fn summary(&self) -> Result<NodeSummary, EditError> {
        match self {
            Child::Leaf(page) => {
                debug_assert!(page.cached_body_html.is_some() || page.cached_body_html_utf16 == 0);
                Ok(NodeSummary {
                    bytes: page.src.len() as u32,
                    utf16: page.utf16_len,
                    html_bytes: page.cached_body_html.as_ref().map_or(0, |h| h.len() as u64),
                    html_utf16: page.cached_body_html_utf16,
                    blocks: page.top_blocks,
                    flags: page.flags(),
                    leaves: 1,
                    ref_expansion: page.ref_expansion_bytes,
                })
            }
            Child::Internal(n) => n.summary(),
        }
    }
}

/// Persistent root of the `BlockPage` B-tree.
#[derive(Clone, Default)]
pub(crate) struct BTreeRoot {
    pub(crate) root: Option<Child>,
    pub(crate) summary: NodeSummary,
}

impl BTreeRoot {
    #[inline]
    pub(crate) fn empty() -> Self {
        Self::default()
    }

    /// Root-to-leaf descent depth of the B-tree (`0` when empty, `1` for a
    /// single leaf, `height + 1` for internal roots).
    #[inline]
    pub(crate) fn depth(&self) -> usize {
        self.root
            .as_ref()
            .map_or(0, |c| usize::from(c.height()) + 1)
    }

    /// Bulk-constructs a balanced B-tree bottom-up in `O(P)` time.
    pub(crate) fn from_pages(pages: Vec<Arc<BlockPage>>) -> Result<Self, EditError> {
        if pages.is_empty() {
            return Ok(Self::empty());
        }
        let mut level: Vec<Child> = pages.into_iter().map(Child::Leaf).collect();
        let mut height = 1u8;
        while level.len() > 1 {
            let total = level.len();
            let mut next = Vec::with_capacity(total.div_ceil(B));
            let mut iter = level.into_iter();
            let mut i = 0;
            while i < total {
                let rem = total - i;
                let take = if rem > B && rem < B + MIN_CHILDREN {
                    rem / 2
                } else {
                    rem.min(B)
                };
                let mut internal = InternalNode::empty(height);
                for _ in 0..take {
                    internal.push_child(iter.next().expect("valid child count"))?;
                }
                i += take;
                next.push(Child::Internal(Arc::new(internal)));
            }
            level = next;
            height += 1;
        }
        let root = level.pop().unwrap();
        let summary = root.summary()?;
        Ok(Self {
            root: Some(root),
            summary,
        })
    }

    #[inline]
    pub(crate) fn page_count(&self) -> usize {
        self.summary.leaves as usize
    }

    #[inline]
    pub(crate) fn total_bytes(&self) -> usize {
        self.summary.bytes as usize
    }

    #[inline]
    pub(crate) fn total_utf16(&self) -> usize {
        self.summary.utf16 as usize
    }

    #[inline]
    pub(crate) fn total_blocks(&self) -> usize {
        self.summary.blocks as usize
    }

    #[inline]
    pub(crate) fn total_html_bytes(&self) -> u64 {
        self.summary.html_bytes
    }

    #[inline]
    pub(crate) fn total_html_utf16(&self) -> u64 {
        self.summary.html_utf16
    }

    #[inline]
    pub(crate) fn has_dirty_html(&self) -> bool {
        (self.summary.flags & FLAG_DIRTY_HTML) != 0
    }

    #[inline]
    pub(crate) fn any_ref_capped(&self) -> bool {
        (self.summary.flags & FLAG_REF_CAPPED) != 0
    }

    #[inline]
    pub(crate) fn total_ref_expansion(&self) -> u64 {
        u64::from(self.summary.ref_expansion)
    }

    /// Finds the leaf at `leaf_index` (`0..page_count`), returning
    /// `(page, byte_start, utf16_start, block_start, html_byte_start, html_utf16_start)`.
    #[allow(clippy::type_complexity)]
    pub(crate) fn get_leaf_with_offsets(
        &self,
        leaf_index: usize,
    ) -> Option<(&Arc<BlockPage>, usize, usize, usize, u64, u64)> {
        let mut node = self.root.as_ref()?;
        if leaf_index >= self.summary.leaves as usize {
            return None;
        }
        let mut rem = leaf_index;
        let mut byte_off = 0usize;
        let mut utf16_off = 0usize;
        let mut block_off = 0usize;
        let mut html_off = 0u64;
        let mut html_utf16_off = 0u64;
        loop {
            match node {
                Child::Leaf(page) => {
                    return Some((
                        page,
                        byte_off,
                        utf16_off,
                        block_off,
                        html_off,
                        html_utf16_off,
                    ));
                }
                Child::Internal(int) => {
                    let mut chosen = int.len as usize - 1;
                    for i in 0..int.len as usize {
                        let cnt = int.child_leaves[i] as usize;
                        if rem < cnt {
                            chosen = i;
                            break;
                        }
                        rem -= cnt;
                        byte_off += int.child_bytes[i] as usize;
                        utf16_off += int.child_utf16[i] as usize;
                        block_off += int.child_blocks[i] as usize;
                        html_off += int.child_html_bytes[i];
                        html_utf16_off += int.child_html_utf16[i];
                    }
                    node = int.child_ref(chosen);
                }
            }
        }
    }

    /// Finds the leaf containing `byte_offset` (`0..=total_bytes`).
    /// Returns `(leaf_index, page_byte_start, page_ref)`.
    pub(crate) fn find_by_byte(
        &self,
        byte_offset: usize,
    ) -> Option<(usize, usize, &Arc<BlockPage>)> {
        let mut node = self.root.as_ref()?;
        let mut rem = byte_offset;
        let mut leaf_idx = 0usize;
        let mut byte_start = 0usize;
        loop {
            match node {
                Child::Leaf(page) => return Some((leaf_idx, byte_start, page)),
                Child::Internal(int) => {
                    let last = int.len as usize - 1;
                    let mut chosen = last;
                    for i in 0..=last {
                        let b = int.child_bytes[i] as usize;
                        if rem < b || i == last {
                            chosen = i;
                            break;
                        }
                        rem -= b;
                        byte_start += b;
                        leaf_idx += int.child_leaves[i] as usize;
                    }
                    node = int.child_ref(chosen);
                }
            }
        }
    }

    /// Finds the leaf containing `utf16_offset` (`0..=total_utf16`).
    /// Returns `(leaf_index, page_byte_start, page_utf16_start, page_ref)`.
    pub(crate) fn find_by_utf16(
        &self,
        utf16_offset: usize,
    ) -> Option<(usize, usize, usize, &Arc<BlockPage>)> {
        let mut node = self.root.as_ref()?;
        let mut rem = utf16_offset;
        let mut leaf_idx = 0usize;
        let mut byte_start = 0usize;
        let mut utf16_start = 0usize;
        loop {
            match node {
                Child::Leaf(page) => return Some((leaf_idx, byte_start, utf16_start, page)),
                Child::Internal(int) => {
                    let last = int.len as usize - 1;
                    let mut chosen = last;
                    for i in 0..=last {
                        let u = int.child_utf16[i] as usize;
                        if rem < u || i == last {
                            chosen = i;
                            break;
                        }
                        rem -= u;
                        byte_start += int.child_bytes[i] as usize;
                        utf16_start += u;
                        leaf_idx += int.child_leaves[i] as usize;
                    }
                    node = int.child_ref(chosen);
                }
            }
        }
    }

    /// Fast-path single-leaf replacement at `leaf_index` using `Arc::make_mut`
    /// (zero internal-node heap allocations when unshared; `<= height` path
    /// copies when shared with a snapshot).
    pub(crate) fn replace_leaf(
        &mut self,
        leaf_index: usize,
        new_page: Arc<BlockPage>,
    ) -> Result<(), EditError> {
        let Some(root) = self.root.as_mut() else {
            return Ok(());
        };
        let summary = replace_leaf_rec(root, leaf_index, new_page)?;
        self.summary = summary;
        Ok(())
    }

    /// Sets `cached_body_html = Some(html)` on leaf `leaf_index` in place via
    /// `Arc::make_mut` (zero `BlockPage` or `InternalNode` clones when unshared).
    pub(crate) fn set_leaf_html(
        &mut self,
        leaf_index: usize,
        html: Arc<str>,
    ) -> Result<(), EditError> {
        let Some(root) = self.root.as_mut() else {
            return Ok(());
        };
        let summary = set_leaf_html_rec(root, leaf_index, html)?;
        self.summary = summary;
        Ok(())
    }

    /// Replaces the contiguous leaf range `start_leaf..end_leaf` with
    /// `replacement` pages, maintaining full B-tree balance.
    pub(crate) fn splice_leaves(
        &mut self,
        start_leaf: usize,
        end_leaf: usize,
        replacement: Vec<Arc<BlockPage>>,
    ) -> Result<(), EditError> {
        debug_assert!(start_leaf <= end_leaf && end_leaf <= self.page_count());
        if end_leaf - start_leaf == 1 && replacement.len() == 1 {
            let page = replacement.into_iter().next().unwrap();
            return self.replace_leaf(start_leaf, page);
        }
        if start_leaf == 0 && end_leaf == self.page_count() {
            *self = Self::from_pages(replacement)?;
            return Ok(());
        }
        let Some(root) = self.root.take() else {
            *self = Self::from_pages(replacement)?;
            return Ok(());
        };
        let (left, rest) = split_at_leaf(root, start_leaf)?;
        let (_, right) = match rest {
            Some(r) => split_at_leaf(r, end_leaf - start_leaf)?,
            None => (None, None),
        };
        let middle = Self::from_pages(replacement)?.root;
        let combined = join_opt(join_opt(left, middle)?, right)?;
        match combined {
            Some(node) => {
                let summary = node.summary()?;
                self.root = Some(node);
                self.summary = summary;
            }
            None => {
                *self = Self::empty();
            }
        }
        Ok(())
    }

    pub(crate) fn for_each_leaf(&self, f: &mut impl FnMut(&Arc<BlockPage>)) {
        if let Some(root) = &self.root {
            for_each_leaf_rec(root, f);
        }
    }

    /// Visits leaves sequentially in `[leaf_start..leaf_end)` until `f` returns
    /// `false`, stopping immediately without touching later leaves.
    pub(crate) fn for_each_leaf_range_while(
        &self,
        leaf_start: usize,
        leaf_end: usize,
        f: &mut impl FnMut(usize, &Arc<BlockPage>) -> bool,
    ) {
        if let Some(root) = &self.root {
            if leaf_start < leaf_end {
                let _ = for_each_leaf_range_while_rec(root, 0, leaf_start, leaf_end, f);
            }
        }
    }

    /// Visits leaves sequentially in `[leaf_start..leaf_end)` in `O(log_B P + k)`
    /// time without repeated root-to-leaf indexed lookups.
    pub(crate) fn for_each_leaf_range(
        &self,
        leaf_start: usize,
        leaf_end: usize,
        f: &mut impl FnMut(usize, &Arc<BlockPage>),
    ) {
        if let Some(root) = &self.root {
            if leaf_start < leaf_end {
                for_each_leaf_range_rec(root, 0, leaf_start, leaf_end, f);
            }
        }
    }

    /// Copies the raw source bytes in `byte_start..byte_end` into `out` in
    /// `O(log_B P + (byte_end - byte_start))` time without requiring UTF-8
    /// character boundaries (used for byte-exact front-matter seam checks).
    pub(crate) fn copy_bytes_range(&self, byte_start: usize, byte_end: usize, out: &mut Vec<u8>) {
        if let Some(root) = &self.root {
            if byte_start < byte_end {
                copy_bytes_range_rec(root, 0, byte_start, byte_end, out);
            }
        }
    }

    pub(crate) fn collect_leaves_range(
        &self,
        leaf_start: usize,
        leaf_end: usize,
        out: &mut Vec<Arc<BlockPage>>,
    ) {
        if let Some(root) = &self.root {
            if leaf_start < leaf_end {
                collect_range_rec(root, 0, leaf_start, leaf_end, out);
            }
        }
    }

    pub(crate) fn collect_source(&self) -> String {
        let mut out = String::with_capacity(self.total_bytes());
        self.for_each_leaf(&mut |page| out.push_str(&page.src));
        out
    }

    pub(crate) fn unique_live_bytes(
        &self,
        seen_nodes: &mut std::collections::HashSet<usize>,
        seen_pages: &mut std::collections::HashSet<usize>,
    ) -> usize {
        match &self.root {
            Some(root) => count_live_bytes_rec(root, seen_nodes, seen_pages),
            None => 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn assert_invariants(&self) {
        if let Some(root) = &self.root {
            let s = check_node_invariants(root, true);
            assert_eq!(s, self.summary);
        } else {
            assert_eq!(self.summary, NodeSummary::default());
        }
    }
}

fn replace_leaf_rec(
    node: &mut Child,
    mut rem_leaf: usize,
    new_page: Arc<BlockPage>,
) -> Result<NodeSummary, EditError> {
    match node {
        Child::Leaf(slot) => {
            *slot = new_page;
            node.summary()
        }
        Child::Internal(int_arc) => {
            let int = Arc::make_mut(int_arc);
            let mut chosen = int.len as usize - 1;
            for (i, &cnt) in int.child_leaves.iter().enumerate().take(int.len as usize) {
                let cnt = cnt as usize;
                if rem_leaf < cnt {
                    chosen = i;
                    break;
                }
                rem_leaf -= cnt;
            }
            let child = int.children[chosen].as_mut().expect("valid child");
            let child_summary = replace_leaf_rec(child, rem_leaf, new_page)?;
            int.set_child_summary(chosen, child_summary);
            int.summary()
        }
    }
}

fn set_leaf_html_rec(
    node: &mut Child,
    mut rem_leaf: usize,
    html: Arc<str>,
) -> Result<NodeSummary, EditError> {
    match node {
        Child::Leaf(slot) => {
            let page = Arc::make_mut(slot);
            page.cached_body_html_utf16 = utf16_len_u64(&html);
            page.cached_body_html = Some(html);
            node.summary()
        }
        Child::Internal(int_arc) => {
            let int = Arc::make_mut(int_arc);
            let mut chosen = int.len as usize - 1;
            for (i, &cnt) in int.child_leaves.iter().enumerate().take(int.len as usize) {
                let cnt = cnt as usize;
                if rem_leaf < cnt {
                    chosen = i;
                    break;
                }
                rem_leaf -= cnt;
            }
            let child = int.children[chosen].as_mut().expect("valid child");
            let child_summary = set_leaf_html_rec(child, rem_leaf, html)?;
            int.set_child_summary(chosen, child_summary);
            int.summary()
        }
    }
}

fn split_at_leaf(
    node: Child,
    mut leaf_index: usize,
) -> Result<(Option<Child>, Option<Child>), EditError> {
    let total = node.summary()?.leaves as usize;
    if leaf_index == 0 {
        return Ok((None, Some(node)));
    }
    if leaf_index >= total {
        return Ok((Some(node), None));
    }
    match node {
        Child::Leaf(_) => unreachable!("leaf has 1 element"),
        Child::Internal(int) => {
            let n = int.len as usize;
            let mut split_child = 0usize;
            for (i, &cnt) in int.child_leaves.iter().enumerate().take(n) {
                let cnt = cnt as usize;
                if leaf_index <= cnt {
                    split_child = i;
                    break;
                }
                leaf_index -= cnt;
            }
            let height = int.height;
            let mut left_kids = Vec::with_capacity(split_child + 1);
            for i in 0..split_child {
                left_kids.push(int.child_ref(i).clone());
            }
            let mid_child = int.child_ref(split_child).clone();
            let mut right_kids = Vec::with_capacity(n - split_child);
            for i in (split_child + 1)..n {
                right_kids.push(int.child_ref(i).clone());
            }

            let (mid_l, mid_r) = split_at_leaf(mid_child, leaf_index)?;
            let left_prefix = node_from_kids_balanced(height, left_kids)?;
            let left = join_opt(left_prefix, mid_l)?;
            let right_suffix = node_from_kids_balanced(height, right_kids)?;
            let right = join_opt(mid_r, right_suffix)?;
            Ok((left, right))
        }
    }
}

fn node_from_kids_balanced(height: u8, mut kids: Vec<Child>) -> Result<Option<Child>, EditError> {
    match kids.len() {
        0 => Ok(None),
        1 => Ok(Some(kids.pop().unwrap())),
        _ => Ok(Some(Child::Internal(Arc::new(
            InternalNode::from_children(height, kids)?,
        )))),
    }
}

fn join_opt(left: Option<Child>, right: Option<Child>) -> Result<Option<Child>, EditError> {
    match (left, right) {
        (None, r) => Ok(r),
        (l, None) => Ok(l),
        (Some(l), Some(r)) => Ok(Some(join(l, r)?)),
    }
}

fn join(left: Child, right: Child) -> Result<Child, EditError> {
    let lh = left.height();
    let rh = right.height();
    if lh == rh {
        return join_same_height(left, right);
    }
    if lh > rh {
        let mut merged = join_left_taller(left, right)?;
        if merged.len() == 1 {
            Ok(merged.pop().unwrap())
        } else {
            Ok(Child::Internal(Arc::new(InternalNode::from_children(
                lh + 1,
                merged,
            )?)))
        }
    } else {
        let mut merged = join_right_taller(left, right)?;
        if merged.len() == 1 {
            Ok(merged.pop().unwrap())
        } else {
            Ok(Child::Internal(Arc::new(InternalNode::from_children(
                rh + 1,
                merged,
            )?)))
        }
    }
}

fn join_same_height(left: Child, right: Child) -> Result<Child, EditError> {
    let h = left.height();
    if h == 0 {
        return Ok(Child::Internal(Arc::new(InternalNode::from_children(
            1,
            vec![left, right],
        )?)));
    }
    let mut l_kids = unwrap_internal_children(left);
    let r_kids = unwrap_internal_children(right);
    if l_kids.len() + r_kids.len() <= B {
        l_kids.extend(r_kids);
        Ok(Child::Internal(Arc::new(InternalNode::from_children(
            h, l_kids,
        )?)))
    } else if l_kids.len() < MIN_CHILDREN || r_kids.len() < MIN_CHILDREN {
        l_kids.extend(r_kids);
        let mid = l_kids.len() / 2;
        let right_half = l_kids.split_off(mid);
        let ln = Child::Internal(Arc::new(InternalNode::from_children(h, l_kids)?));
        let rn = Child::Internal(Arc::new(InternalNode::from_children(h, right_half)?));
        Ok(Child::Internal(Arc::new(InternalNode::from_children(
            h + 1,
            vec![ln, rn],
        )?)))
    } else {
        let ln = Child::Internal(Arc::new(InternalNode::from_children(h, l_kids)?));
        let rn = Child::Internal(Arc::new(InternalNode::from_children(h, r_kids)?));
        Ok(Child::Internal(Arc::new(InternalNode::from_children(
            h + 1,
            vec![ln, rn],
        )?)))
    }
}

fn join_left_taller(left: Child, right: Child) -> Result<Vec<Child>, EditError> {
    let lh = left.height();
    let rh = right.height();
    let mut kids = unwrap_internal_children(left);
    if lh == rh + 1 {
        if rh == 0 {
            kids.push(right);
        } else {
            let last = kids.pop().unwrap();
            let mut l_sub = unwrap_internal_children(last);
            let r_sub = unwrap_internal_children(right);
            if l_sub.len() + r_sub.len() <= B {
                l_sub.extend(r_sub);
                kids.push(Child::Internal(Arc::new(InternalNode::from_children(
                    rh, l_sub,
                )?)));
            } else if l_sub.len() < MIN_CHILDREN || r_sub.len() < MIN_CHILDREN {
                l_sub.extend(r_sub);
                let mid = l_sub.len() / 2;
                let right_half = l_sub.split_off(mid);
                kids.push(Child::Internal(Arc::new(InternalNode::from_children(
                    rh, l_sub,
                )?)));
                kids.push(Child::Internal(Arc::new(InternalNode::from_children(
                    rh, right_half,
                )?)));
            } else {
                kids.push(Child::Internal(Arc::new(InternalNode::from_children(
                    rh, l_sub,
                )?)));
                kids.push(Child::Internal(Arc::new(InternalNode::from_children(
                    rh, r_sub,
                )?)));
            }
        }
    } else {
        let last = kids.pop().unwrap();
        let replaced = join_left_taller(last, right)?;
        kids.extend(replaced);
    }
    pack_internal_level(lh, kids)
}

fn join_right_taller(left: Child, right: Child) -> Result<Vec<Child>, EditError> {
    let lh = left.height();
    let rh = right.height();
    let mut kids = unwrap_internal_children(right);
    if rh == lh + 1 {
        if lh == 0 {
            kids.insert(0, left);
        } else {
            let first = kids.remove(0);
            let mut l_sub = unwrap_internal_children(left);
            let r_sub = unwrap_internal_children(first);
            if l_sub.len() + r_sub.len() <= B {
                l_sub.extend(r_sub);
                kids.insert(
                    0,
                    Child::Internal(Arc::new(InternalNode::from_children(lh, l_sub)?)),
                );
            } else if l_sub.len() < MIN_CHILDREN || r_sub.len() < MIN_CHILDREN {
                l_sub.extend(r_sub);
                let mid = l_sub.len() / 2;
                let right_half = l_sub.split_off(mid);
                kids.insert(
                    0,
                    Child::Internal(Arc::new(InternalNode::from_children(lh, right_half)?)),
                );
                kids.insert(
                    0,
                    Child::Internal(Arc::new(InternalNode::from_children(lh, l_sub)?)),
                );
            } else {
                kids.insert(
                    0,
                    Child::Internal(Arc::new(InternalNode::from_children(lh, r_sub)?)),
                );
                kids.insert(
                    0,
                    Child::Internal(Arc::new(InternalNode::from_children(lh, l_sub)?)),
                );
            }
        }
    } else {
        let first = kids.remove(0);
        let replaced = join_right_taller(left, first)?;
        for (i, n) in replaced.into_iter().enumerate() {
            kids.insert(i, n);
        }
    }
    pack_internal_level(rh, kids)
}

fn pack_internal_level(height: u8, mut kids: Vec<Child>) -> Result<Vec<Child>, EditError> {
    if kids.len() <= B {
        Ok(vec![Child::Internal(Arc::new(
            InternalNode::from_children(height, kids)?,
        ))])
    } else {
        let mid = kids.len() / 2;
        let right_half = kids.split_off(mid);
        Ok(vec![
            Child::Internal(Arc::new(InternalNode::from_children(height, kids)?)),
            Child::Internal(Arc::new(InternalNode::from_children(height, right_half)?)),
        ])
    }
}

fn unwrap_internal_children(node: Child) -> Vec<Child> {
    let Child::Internal(int_arc) = node else {
        unreachable!("expected internal node")
    };
    match Arc::try_unwrap(int_arc) {
        Ok(mut int) => int.take_children(),
        Err(shared) => (0..shared.len as usize)
            .map(|i| shared.child_ref(i).clone())
            .collect(),
    }
}

fn for_each_leaf_rec(node: &Child, f: &mut impl FnMut(&Arc<BlockPage>)) {
    match node {
        Child::Leaf(page) => f(page),
        Child::Internal(int) => {
            for i in 0..int.len as usize {
                for_each_leaf_rec(int.child_ref(i), f);
            }
        }
    }
}

fn for_each_leaf_range_while_rec(
    node: &Child,
    base_leaf: usize,
    start: usize,
    end: usize,
    f: &mut impl FnMut(usize, &Arc<BlockPage>) -> bool,
) -> bool {
    match node {
        Child::Leaf(page) => {
            if base_leaf >= start && base_leaf < end {
                f(base_leaf, page)
            } else {
                true
            }
        }
        Child::Internal(int) => {
            let mut cur = base_leaf;
            for i in 0..int.len as usize {
                let cnt = int.child_leaves[i] as usize;
                let child_end = cur + cnt;
                if child_end > start
                    && cur < end
                    && !for_each_leaf_range_while_rec(int.child_ref(i), cur, start, end, f)
                {
                    return false;
                }
                cur = child_end;
                if cur >= end {
                    break;
                }
            }
            true
        }
    }
}

fn for_each_leaf_range_rec(
    node: &Child,
    base_leaf: usize,
    start: usize,
    end: usize,
    f: &mut impl FnMut(usize, &Arc<BlockPage>),
) {
    match node {
        Child::Leaf(page) => {
            if base_leaf >= start && base_leaf < end {
                f(base_leaf, page);
            }
        }
        Child::Internal(int) => {
            let mut cur = base_leaf;
            for i in 0..int.len as usize {
                let cnt = int.child_leaves[i] as usize;
                let child_end = cur + cnt;
                if child_end > start && cur < end {
                    for_each_leaf_range_rec(int.child_ref(i), cur, start, end, f);
                }
                cur = child_end;
                if cur >= end {
                    break;
                }
            }
        }
    }
}

fn copy_bytes_range_rec(
    node: &Child,
    base_byte: usize,
    start: usize,
    end: usize,
    out: &mut Vec<u8>,
) {
    match node {
        Child::Leaf(page) => {
            let leaf_end = base_byte + page.src.len();
            if leaf_end > start && base_byte < end {
                let lo = start.saturating_sub(base_byte);
                let hi = (end - base_byte).min(page.src.len());
                out.extend_from_slice(&page.src.as_bytes()[lo..hi]);
            }
        }
        Child::Internal(int) => {
            let mut cur = base_byte;
            for i in 0..int.len as usize {
                let len = int.child_bytes[i] as usize;
                let child_end = cur + len;
                if child_end > start && cur < end {
                    copy_bytes_range_rec(int.child_ref(i), cur, start, end, out);
                }
                cur = child_end;
                if cur >= end {
                    break;
                }
            }
        }
    }
}

fn collect_range_rec(
    node: &Child,
    base_leaf: usize,
    start: usize,
    end: usize,
    out: &mut Vec<Arc<BlockPage>>,
) {
    match node {
        Child::Leaf(page) => {
            if base_leaf >= start && base_leaf < end {
                out.push(Arc::clone(page));
            }
        }
        Child::Internal(int) => {
            let mut cur = base_leaf;
            for i in 0..int.len as usize {
                let cnt = int.child_leaves[i] as usize;
                let child_end = cur + cnt;
                if child_end > start && cur < end {
                    collect_range_rec(int.child_ref(i), cur, start, end, out);
                }
                cur = child_end;
                if cur >= end {
                    break;
                }
            }
        }
    }
}

fn count_live_bytes_rec(
    node: &Child,
    seen_nodes: &mut std::collections::HashSet<usize>,
    seen_pages: &mut std::collections::HashSet<usize>,
) -> usize {
    let arc_header = 2 * std::mem::size_of::<usize>();
    match node {
        Child::Leaf(page) => {
            let page_ptr = Arc::as_ptr(page) as usize;
            if seen_pages.insert(page_ptr) {
                page.live_bytes()
            } else {
                0
            }
        }
        Child::Internal(int) => {
            let ptr = Arc::as_ptr(int) as usize;
            if !seen_nodes.insert(ptr) {
                return 0;
            }
            let node_alloc = (arc_header + std::mem::size_of::<InternalNode>())
                .next_multiple_of(std::mem::align_of::<InternalNode>());
            let mut total = node_alloc;
            for i in 0..int.len as usize {
                total += count_live_bytes_rec(int.child_ref(i), seen_nodes, seen_pages);
            }
            total
        }
    }
}

#[cfg(test)]
fn check_node_invariants(node: &Child, is_root: bool) -> NodeSummary {
    match node {
        Child::Leaf(page) => {
            let expected_u16 = page.cached_body_html.as_deref().map_or(0, utf16_len_u64);
            assert_eq!(page.cached_body_html_utf16, expected_u16);
            node.summary().expect("valid leaf summary")
        }
        Child::Internal(int) => {
            let len = int.len as usize;
            if is_root {
                assert!((2..=B).contains(&len), "root len {len}");
            } else {
                assert!(
                    (MIN_CHILDREN..=B).contains(&len),
                    "internal len {len} out of {MIN_CHILDREN}..={B}"
                );
            }
            for i in 0..len {
                let child = int.child_ref(i);
                assert_eq!(child.height() + 1, int.height);
                let cs = check_node_invariants(child, false);
                assert_eq!(int.child_bytes[i], cs.bytes);
                assert_eq!(int.child_utf16[i], cs.utf16);
                assert_eq!(int.child_html_bytes[i], cs.html_bytes);
                assert_eq!(int.child_html_utf16[i], cs.html_utf16);
                assert_eq!(int.child_blocks[i], cs.blocks);
                assert_eq!(int.child_flags[i], cs.flags);
                assert_eq!(int.child_leaves[i], cs.leaves);
                assert_eq!(int.child_ref_expansion[i], cs.ref_expansion);
            }
            int.summary().expect("valid internal summary")
        }
    }
}
