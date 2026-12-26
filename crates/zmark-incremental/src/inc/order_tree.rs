//! Parent-pointer `B = 16` `OrderTree` for strict `O(log N)` document-order
//! page comparison (`cmp`, `cmp_occ`) and byte-offset / leaf-index queries
//! with zero relabeling and zero midpoint overflow.
//!
//! Lives inside mutable `GlobalIndexes` (NEVER cloned on `Snapshot`!).

use std::cmp::Ordering;
use std::collections::HashMap;

use super::page::PageId;

const ORDER_B: usize = 16;
const ORDER_MIN: usize = 8;

/// Handle to a leaf slot inside [`OrderTree`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct LeafHandle(u32);

#[derive(Clone, Debug)]
struct OrderLeaf {
    page_id: PageId,
    byte_len: u32,
    parent: Option<u32>,
    slot_in_parent: u8,
    alive: bool,
}

#[derive(Clone, Debug)]
struct OrderInternal {
    parent: Option<u32>,
    slot_in_parent: u8,
    height: u8, // 1 = parent of leaves, 2 = grandparent, ...
    len: u8,
    children: [u32; ORDER_B],
    subtree_bytes: [u64; ORDER_B],
    subtree_leaves: [u32; ORDER_B],
    alive: bool,
}

impl OrderInternal {
    fn new(height: u8) -> Self {
        Self {
            parent: None,
            slot_in_parent: 0,
            height,
            len: 0,
            children: [0; ORDER_B],
            subtree_bytes: [0; ORDER_B],
            subtree_leaves: [0; ORDER_B],
            alive: true,
        }
    }

    #[inline]
    fn totals(&self) -> (u64, u32) {
        let mut b = 0u64;
        let mut l = 0u32;
        for i in 0..self.len as usize {
            b += self.subtree_bytes[i];
            l += self.subtree_leaves[i];
        }
        (b, l)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum RootKind {
    #[default]
    Empty,
    Leaf(u32),
    Internal(u32),
}

/// Parent-pointer `B = 16` B-tree of [`PageId`]s with `HashMap<PageId, LeafHandle>`.
#[derive(Clone, Default, Debug)]
pub(crate) struct OrderTree {
    root: RootKind,
    leaves: Vec<OrderLeaf>,
    free_leaves: Vec<u32>,
    internals: Vec<OrderInternal>,
    free_internals: Vec<u32>,
    page_to_leaf: HashMap<PageId, LeafHandle>,
}

impl OrderTree {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Rebuilds the `OrderTree` bottom-up in `O(P)` directly from document-order
    /// `(PageId, byte_len)` pairs.
    pub(crate) fn rebuild_from_pages(&mut self, pages: impl Iterator<Item = (PageId, u32)>) {
        self.leaves.clear();
        self.free_leaves.clear();
        self.internals.clear();
        self.free_internals.clear();
        self.page_to_leaf.clear();
        self.root = RootKind::Empty;

        let mut leaf_ids = Vec::new();
        for (page_id, byte_len) in pages {
            let idx = self.leaves.len() as u32;
            self.leaves.push(OrderLeaf {
                page_id,
                byte_len,
                parent: None,
                slot_in_parent: 0,
                alive: true,
            });
            self.page_to_leaf.insert(page_id, LeafHandle(idx));
            leaf_ids.push(idx);
        }
        if leaf_ids.is_empty() {
            return;
        }
        if leaf_ids.len() == 1 {
            self.root = RootKind::Leaf(leaf_ids[0]);
            return;
        }

        // Build height 1 internal nodes from leaves.
        let mut level: Vec<(u32, u64, u32)> = Vec::new();
        let mut i = 0usize;
        let total = leaf_ids.len();
        while i < total {
            let rem = total - i;
            let take = if rem > ORDER_B && rem < ORDER_B + ORDER_MIN {
                rem / 2
            } else {
                rem.min(ORDER_B)
            };
            let int_idx = self.internals.len() as u32;
            let mut node = OrderInternal::new(1);
            let mut bytes_sum = 0u64;
            for slot in 0..take {
                let lid = leaf_ids[i + slot];
                let blen = u64::from(self.leaves[lid as usize].byte_len);
                self.leaves[lid as usize].parent = Some(int_idx);
                self.leaves[lid as usize].slot_in_parent = slot as u8;
                node.children[slot] = lid;
                node.subtree_bytes[slot] = blen;
                node.subtree_leaves[slot] = 1;
                bytes_sum += blen;
            }
            node.len = take as u8;
            self.internals.push(node);
            level.push((int_idx, bytes_sum, take as u32));
            i += take;
        }

        let mut height = 2u8;
        while level.len() > 1 {
            let mut next = Vec::new();
            let mut j = 0usize;
            let n = level.len();
            while j < n {
                let rem = n - j;
                let take = if rem > ORDER_B && rem < ORDER_B + ORDER_MIN {
                    rem / 2
                } else {
                    rem.min(ORDER_B)
                };
                let int_idx = self.internals.len() as u32;
                let mut node = OrderInternal::new(height);
                let mut bytes_sum = 0u64;
                let mut leaves_sum = 0u32;
                for slot in 0..take {
                    let (cid, cb, cl) = level[j + slot];
                    self.internals[cid as usize].parent = Some(int_idx);
                    self.internals[cid as usize].slot_in_parent = slot as u8;
                    node.children[slot] = cid;
                    node.subtree_bytes[slot] = cb;
                    node.subtree_leaves[slot] = cl;
                    bytes_sum += cb;
                    leaves_sum += cl;
                }
                node.len = take as u8;
                self.internals.push(node);
                next.push((int_idx, bytes_sum, leaves_sum));
                j += take;
            }
            level = next;
            height += 1;
        }
        self.root = RootKind::Internal(level[0].0);
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.page_to_leaf.len()
    }

    /// Strict `O(log N)` document-order comparison between two live [`PageId`]s
    /// via lockstep parent-pointer LCA walk (zero relabels, zero allocations).
    pub(crate) fn cmp_pages(&self, a: PageId, b: PageId) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        let ha = self.page_to_leaf.get(&a).expect("live page a").0 as usize;
        let hb = self.page_to_leaf.get(&b).expect("live page b").0 as usize;
        let la = &self.leaves[ha];
        let lb = &self.leaves[hb];
        if la.parent == lb.parent {
            return la.slot_in_parent.cmp(&lb.slot_in_parent);
        }
        let mut pa = la.parent.expect("non-root leaf has parent") as usize;
        let mut pb = lb.parent.expect("non-root leaf has parent") as usize;
        loop {
            let ia = &self.internals[pa];
            let ib = &self.internals[pb];
            if ia.parent == ib.parent {
                return ia.slot_in_parent.cmp(&ib.slot_in_parent);
            }
            pa = ia.parent.expect("ancestor exists") as usize;
            pb = ib.parent.expect("ancestor exists") as usize;
        }
    }

    /// Strict `O(log N)` document-order comparison of intra-page occurrences
    /// `(PageId, local_ordinal)`.
    #[inline]
    pub(crate) fn cmp_occ(&self, a: (PageId, u32), b: (PageId, u32)) -> Ordering {
        self.cmp_pages(a.0, b.0).then_with(|| a.1.cmp(&b.1))
    }

    /// Strict `O(log N)` byte offset of `page_id` in the document.
    #[cfg(test)]
    pub(crate) fn byte_offset_of(&self, page_id: PageId) -> Option<usize> {
        let h = self.page_to_leaf.get(&page_id)?.0 as usize;
        let leaf = &self.leaves[h];
        let mut off = 0u64;
        let Some(mut p) = leaf.parent else {
            return Some(0);
        };
        let mut slot = leaf.slot_in_parent as usize;
        loop {
            let int = &self.internals[p as usize];
            for &b in int.subtree_bytes.iter().take(slot) {
                off += b;
            }
            match int.parent {
                Some(gp) => {
                    slot = int.slot_in_parent as usize;
                    p = gp;
                }
                None => return Some(off as usize),
            }
        }
    }

    /// Strict `O(log N)` 0-based leaf index of `page_id` in the document.
    pub(crate) fn leaf_index_of(&self, page_id: PageId) -> Option<usize> {
        let h = self.page_to_leaf.get(&page_id)?.0 as usize;
        let leaf = &self.leaves[h];
        let mut idx = 0u32;
        let Some(mut p) = leaf.parent else {
            return Some(0);
        };
        let mut slot = leaf.slot_in_parent as usize;
        loop {
            let int = &self.internals[p as usize];
            for &l in int.subtree_leaves.iter().take(slot) {
                idx += l;
            }
            match int.parent {
                Some(gp) => {
                    slot = int.slot_in_parent as usize;
                    p = gp;
                }
                None => return Some(idx as usize),
            }
        }
    }

    /// `O(log N)` fast-path 1-for-1 page replacement (zero splits/merges).
    pub(crate) fn replace_single(&mut self, old_id: PageId, new_id: PageId, new_byte_len: u32) {
        let handle = self
            .page_to_leaf
            .remove(&old_id)
            .expect("old page in order tree");
        self.page_to_leaf.insert(new_id, handle);
        let idx = handle.0 as usize;
        let old_len = self.leaves[idx].byte_len;
        self.leaves[idx].page_id = new_id;
        self.leaves[idx].byte_len = new_byte_len;
        if old_len == new_byte_len {
            return;
        }
        let Some(mut p) = self.leaves[idx].parent else {
            return;
        };
        let mut slot = self.leaves[idx].slot_in_parent as usize;
        let mut child_bytes = u64::from(new_byte_len);
        loop {
            let int = &mut self.internals[p as usize];
            int.subtree_bytes[slot] = child_bytes;
            let (sum_b, _) = int.totals();
            match int.parent {
                Some(gp) => {
                    slot = int.slot_in_parent as usize;
                    p = gp;
                    child_bytes = sum_b;
                }
                None => break,
            }
        }
    }

    /// Inserts a new leaf `(page_id, byte_len)` at 0-based `leaf_index` in
    /// strict `O(log N)` time (splitting full nodes on the path to root).
    pub(crate) fn insert_at(&mut self, leaf_index: usize, page_id: PageId, byte_len: u32) {
        let lid = self.alloc_leaf(page_id, byte_len);
        match self.root {
            RootKind::Empty => {
                debug_assert_eq!(leaf_index, 0);
                self.root = RootKind::Leaf(lid);
            }
            RootKind::Leaf(existing) => {
                let int_idx = self.alloc_internal(1);
                let mut node = OrderInternal::new(1);
                let (first, second) = if leaf_index == 0 {
                    (lid, existing)
                } else {
                    (existing, lid)
                };
                node.children[0] = first;
                node.subtree_bytes[0] = u64::from(self.leaves[first as usize].byte_len);
                node.subtree_leaves[0] = 1;
                node.children[1] = second;
                node.subtree_bytes[1] = u64::from(self.leaves[second as usize].byte_len);
                node.subtree_leaves[1] = 1;
                node.len = 2;
                self.leaves[first as usize].parent = Some(int_idx);
                self.leaves[first as usize].slot_in_parent = 0;
                self.leaves[second as usize].parent = Some(int_idx);
                self.leaves[second as usize].slot_in_parent = 1;
                self.internals[int_idx as usize] = node;
                self.root = RootKind::Internal(int_idx);
            }
            RootKind::Internal(root_idx) => {
                // Walk down to height-1 internal node and target slot.
                let mut cur = root_idx;
                let mut rem = leaf_index;
                loop {
                    let h = self.internals[cur as usize].height;
                    let len = self.internals[cur as usize].len as usize;
                    if h == 1 {
                        let slot = rem.min(len);
                        self.insert_into_internal(cur, slot, lid, u64::from(byte_len), 1);
                        break;
                    }
                    let mut chosen = len - 1;
                    for (i, &cnt) in self.internals[cur as usize]
                        .subtree_leaves
                        .iter()
                        .enumerate()
                        .take(len)
                    {
                        let cnt = cnt as usize;
                        if rem <= cnt && (rem < cnt || i == len - 1) {
                            chosen = i;
                            break;
                        }
                        if rem == cnt && i + 1 < len {
                            // Append at end of child i.
                            chosen = i;
                            break;
                        }
                        rem -= cnt;
                    }
                    cur = self.internals[cur as usize].children[chosen];
                }
            }
        }
    }

    /// Removes `page_id` from the tree in `O(log N)` time, rebalancing
    /// underfull nodes via borrow or merge.
    pub(crate) fn remove_page(&mut self, page_id: PageId) {
        let Some(handle) = self.page_to_leaf.remove(&page_id) else {
            return;
        };
        let lid = handle.0;
        let parent = self.leaves[lid as usize].parent;
        let slot = self.leaves[lid as usize].slot_in_parent as usize;
        self.free_leaf(lid);

        let Some(p) = parent else {
            self.root = RootKind::Empty;
            return;
        };
        self.remove_slot_from_internal(p, slot);
    }

    fn alloc_leaf(&mut self, page_id: PageId, byte_len: u32) -> u32 {
        let lid = if let Some(idx) = self.free_leaves.pop() {
            self.leaves[idx as usize] = OrderLeaf {
                page_id,
                byte_len,
                parent: None,
                slot_in_parent: 0,
                alive: true,
            };
            idx
        } else {
            let idx = self.leaves.len() as u32;
            self.leaves.push(OrderLeaf {
                page_id,
                byte_len,
                parent: None,
                slot_in_parent: 0,
                alive: true,
            });
            idx
        };
        self.page_to_leaf.insert(page_id, LeafHandle(lid));
        lid
    }

    fn free_leaf(&mut self, lid: u32) {
        self.leaves[lid as usize].alive = false;
        self.leaves[lid as usize].parent = None;
        self.free_leaves.push(lid);
    }

    fn alloc_internal(&mut self, height: u8) -> u32 {
        if let Some(idx) = self.free_internals.pop() {
            self.internals[idx as usize] = OrderInternal::new(height);
            idx
        } else {
            let idx = self.internals.len() as u32;
            self.internals.push(OrderInternal::new(height));
            idx
        }
    }

    fn free_internal(&mut self, idx: u32) {
        self.internals[idx as usize].alive = false;
        self.internals[idx as usize].parent = None;
        self.internals[idx as usize].len = 0;
        self.free_internals.push(idx);
    }

    fn set_child_parent(&mut self, height: u8, child: u32, parent: u32, slot: u8) {
        if height == 1 {
            self.leaves[child as usize].parent = Some(parent);
            self.leaves[child as usize].slot_in_parent = slot;
        } else {
            self.internals[child as usize].parent = Some(parent);
            self.internals[child as usize].slot_in_parent = slot;
        }
    }

    fn propagate_totals_up(&mut self, mut node_idx: u32) {
        loop {
            let (sum_b, sum_l) = self.internals[node_idx as usize].totals();
            let Some(p) = self.internals[node_idx as usize].parent else {
                break;
            };
            let slot = self.internals[node_idx as usize].slot_in_parent as usize;
            self.internals[p as usize].subtree_bytes[slot] = sum_b;
            self.internals[p as usize].subtree_leaves[slot] = sum_l;
            node_idx = p;
        }
    }

    fn insert_into_internal(
        &mut self,
        node_idx: u32,
        slot: usize,
        child: u32,
        c_bytes: u64,
        c_leaves: u32,
    ) {
        let len = self.internals[node_idx as usize].len as usize;
        let height = self.internals[node_idx as usize].height;
        if len < ORDER_B {
            let node = &mut self.internals[node_idx as usize];
            for i in (slot..len).rev() {
                node.children[i + 1] = node.children[i];
                node.subtree_bytes[i + 1] = node.subtree_bytes[i];
                node.subtree_leaves[i + 1] = node.subtree_leaves[i];
            }
            node.children[slot] = child;
            node.subtree_bytes[slot] = c_bytes;
            node.subtree_leaves[slot] = c_leaves;
            node.len = (len + 1) as u8;
            for i in slot..=len {
                let cid = self.internals[node_idx as usize].children[i];
                self.set_child_parent(height, cid, node_idx, i as u8);
            }
            self.propagate_totals_up(node_idx);
            return;
        }

        // Split full node (ORDER_B + 1 items -> mid and rest).
        let mut all_c = [0u32; ORDER_B + 1];
        let mut all_b = [0u64; ORDER_B + 1];
        let mut all_l = [0u32; ORDER_B + 1];
        {
            let node = &self.internals[node_idx as usize];
            all_c[..slot].copy_from_slice(&node.children[..slot]);
            all_b[..slot].copy_from_slice(&node.subtree_bytes[..slot]);
            all_l[..slot].copy_from_slice(&node.subtree_leaves[..slot]);
            all_c[slot] = child;
            all_b[slot] = c_bytes;
            all_l[slot] = c_leaves;
            all_c[slot + 1..].copy_from_slice(&node.children[slot..ORDER_B]);
            all_b[slot + 1..].copy_from_slice(&node.subtree_bytes[slot..ORDER_B]);
            all_l[slot + 1..].copy_from_slice(&node.subtree_leaves[slot..ORDER_B]);
        }
        let mid = ORDER_B.div_ceil(2);
        let right_len = ORDER_B + 1 - mid;
        let right_idx = self.alloc_internal(height);
        {
            let left = &mut self.internals[node_idx as usize];
            left.children[..mid].copy_from_slice(&all_c[..mid]);
            left.subtree_bytes[..mid].copy_from_slice(&all_b[..mid]);
            left.subtree_leaves[..mid].copy_from_slice(&all_l[..mid]);
            left.len = mid as u8;
        }
        {
            let right = &mut self.internals[right_idx as usize];
            right.children[..right_len].copy_from_slice(&all_c[mid..]);
            right.subtree_bytes[..right_len].copy_from_slice(&all_b[mid..]);
            right.subtree_leaves[..right_len].copy_from_slice(&all_l[mid..]);
            right.len = right_len as u8;
        }
        for (i, &cid) in all_c.iter().enumerate().take(mid) {
            self.set_child_parent(height, cid, node_idx, i as u8);
        }
        for (i, &cid) in all_c[mid..].iter().enumerate().take(right_len) {
            self.set_child_parent(height, cid, right_idx, i as u8);
        }
        let (lb, ll) = self.internals[node_idx as usize].totals();
        let (rb, rl) = self.internals[right_idx as usize].totals();

        match self.internals[node_idx as usize].parent {
            Some(p) => {
                let pslot = self.internals[node_idx as usize].slot_in_parent as usize;
                self.internals[p as usize].subtree_bytes[pslot] = lb;
                self.internals[p as usize].subtree_leaves[pslot] = ll;
                self.insert_into_internal(p, pslot + 1, right_idx, rb, rl);
            }
            None => {
                let new_root = self.alloc_internal(height + 1);
                let mut rnode = OrderInternal::new(height + 1);
                rnode.children[0] = node_idx;
                rnode.subtree_bytes[0] = lb;
                rnode.subtree_leaves[0] = ll;
                rnode.children[1] = right_idx;
                rnode.subtree_bytes[1] = rb;
                rnode.subtree_leaves[1] = rl;
                rnode.len = 2;
                self.internals[new_root as usize] = rnode;
                self.internals[node_idx as usize].parent = Some(new_root);
                self.internals[node_idx as usize].slot_in_parent = 0;
                self.internals[right_idx as usize].parent = Some(new_root);
                self.internals[right_idx as usize].slot_in_parent = 1;
                self.root = RootKind::Internal(new_root);
            }
        }
    }

    fn remove_slot_from_internal(&mut self, node_idx: u32, slot: usize) {
        let height = self.internals[node_idx as usize].height;
        let old_len = self.internals[node_idx as usize].len as usize;
        let new_len = old_len - 1;
        {
            let node = &mut self.internals[node_idx as usize];
            for i in slot..new_len {
                node.children[i] = node.children[i + 1];
                node.subtree_bytes[i] = node.subtree_bytes[i + 1];
                node.subtree_leaves[i] = node.subtree_leaves[i + 1];
            }
            node.len = new_len as u8;
        }
        for i in slot..new_len {
            let cid = self.internals[node_idx as usize].children[i];
            self.set_child_parent(height, cid, node_idx, i as u8);
        }

        let parent = self.internals[node_idx as usize].parent;
        match parent {
            None => {
                // Root internal node.
                if new_len == 0 {
                    self.free_internal(node_idx);
                    self.root = RootKind::Empty;
                } else if new_len == 1 {
                    let only = self.internals[node_idx as usize].children[0];
                    self.free_internal(node_idx);
                    if height == 1 {
                        self.leaves[only as usize].parent = None;
                        self.leaves[only as usize].slot_in_parent = 0;
                        self.root = RootKind::Leaf(only);
                    } else {
                        self.internals[only as usize].parent = None;
                        self.internals[only as usize].slot_in_parent = 0;
                        self.root = RootKind::Internal(only);
                    }
                }
            }
            Some(p) => {
                if new_len >= ORDER_MIN {
                    self.propagate_totals_up(node_idx);
                    return;
                }
                let pslot = self.internals[node_idx as usize].slot_in_parent as usize;
                let plen = self.internals[p as usize].len as usize;
                // Try borrow from left sibling.
                if pslot > 0 {
                    let left_sib = self.internals[p as usize].children[pslot - 1];
                    let ls_len = self.internals[left_sib as usize].len as usize;
                    if ls_len > ORDER_MIN {
                        let moved_c = self.internals[left_sib as usize].children[ls_len - 1];
                        let moved_b = self.internals[left_sib as usize].subtree_bytes[ls_len - 1];
                        let moved_l = self.internals[left_sib as usize].subtree_leaves[ls_len - 1];
                        self.internals[left_sib as usize].len = (ls_len - 1) as u8;
                        let cur = &mut self.internals[node_idx as usize];
                        for i in (0..new_len).rev() {
                            cur.children[i + 1] = cur.children[i];
                            cur.subtree_bytes[i + 1] = cur.subtree_bytes[i];
                            cur.subtree_leaves[i + 1] = cur.subtree_leaves[i];
                        }
                        cur.children[0] = moved_c;
                        cur.subtree_bytes[0] = moved_b;
                        cur.subtree_leaves[0] = moved_l;
                        cur.len = (new_len + 1) as u8;
                        for i in 0..=new_len {
                            let cid = self.internals[node_idx as usize].children[i];
                            self.set_child_parent(height, cid, node_idx, i as u8);
                        }
                        self.propagate_totals_up(left_sib);
                        self.propagate_totals_up(node_idx);
                        return;
                    }
                }
                // Try borrow from right sibling.
                if pslot + 1 < plen {
                    let right_sib = self.internals[p as usize].children[pslot + 1];
                    let rs_len = self.internals[right_sib as usize].len as usize;
                    if rs_len > ORDER_MIN {
                        let moved_c = self.internals[right_sib as usize].children[0];
                        let moved_b = self.internals[right_sib as usize].subtree_bytes[0];
                        let moved_l = self.internals[right_sib as usize].subtree_leaves[0];
                        {
                            let rs = &mut self.internals[right_sib as usize];
                            for i in 0..(rs_len - 1) {
                                rs.children[i] = rs.children[i + 1];
                                rs.subtree_bytes[i] = rs.subtree_bytes[i + 1];
                                rs.subtree_leaves[i] = rs.subtree_leaves[i + 1];
                            }
                            rs.len = (rs_len - 1) as u8;
                        }
                        for i in 0..(rs_len - 1) {
                            let cid = self.internals[right_sib as usize].children[i];
                            self.set_child_parent(height, cid, right_sib, i as u8);
                        }
                        {
                            let cur = &mut self.internals[node_idx as usize];
                            cur.children[new_len] = moved_c;
                            cur.subtree_bytes[new_len] = moved_b;
                            cur.subtree_leaves[new_len] = moved_l;
                            cur.len = (new_len + 1) as u8;
                        }
                        self.set_child_parent(height, moved_c, node_idx, new_len as u8);
                        self.propagate_totals_up(right_sib);
                        self.propagate_totals_up(node_idx);
                        return;
                    }
                }
                // Merge with left sibling or right sibling.
                if pslot > 0 {
                    let left_sib = self.internals[p as usize].children[pslot - 1];
                    self.merge_right_into_left(left_sib, node_idx, p, pslot);
                } else if pslot + 1 < plen {
                    let right_sib = self.internals[p as usize].children[pslot + 1];
                    self.merge_right_into_left(node_idx, right_sib, p, pslot + 1);
                } else {
                    self.propagate_totals_up(node_idx);
                }
            }
        }
    }

    fn merge_right_into_left(
        &mut self,
        left_idx: u32,
        right_idx: u32,
        parent: u32,
        right_slot_in_parent: usize,
    ) {
        let height = self.internals[left_idx as usize].height;
        let l_len = self.internals[left_idx as usize].len as usize;
        let r_len = self.internals[right_idx as usize].len as usize;
        let mut r_c = [0u32; ORDER_B];
        let mut r_b = [0u64; ORDER_B];
        let mut r_l = [0u32; ORDER_B];
        {
            let r = &self.internals[right_idx as usize];
            r_c[..r_len].copy_from_slice(&r.children[..r_len]);
            r_b[..r_len].copy_from_slice(&r.subtree_bytes[..r_len]);
            r_l[..r_len].copy_from_slice(&r.subtree_leaves[..r_len]);
        }
        {
            let l = &mut self.internals[left_idx as usize];
            l.children[l_len..l_len + r_len].copy_from_slice(&r_c[..r_len]);
            l.subtree_bytes[l_len..l_len + r_len].copy_from_slice(&r_b[..r_len]);
            l.subtree_leaves[l_len..l_len + r_len].copy_from_slice(&r_l[..r_len]);
            l.len = (l_len + r_len) as u8;
        }
        for (i, &cid) in r_c.iter().enumerate().take(r_len) {
            self.set_child_parent(height, cid, left_idx, (l_len + i) as u8);
        }
        self.free_internal(right_idx);
        let (lb, ll) = self.internals[left_idx as usize].totals();
        let left_slot = right_slot_in_parent - 1;
        self.internals[parent as usize].subtree_bytes[left_slot] = lb;
        self.internals[parent as usize].subtree_leaves[left_slot] = ll;
        self.remove_slot_from_internal(parent, right_slot_in_parent);
    }

    /// Compacts and shrinks backing storage when live leaf count has fallen
    /// well below capacity (e.g., after a 95% bulk deletion).
    pub(crate) fn maybe_shrink(&mut self, pages: impl Iterator<Item = (PageId, u32)>) {
        let live = self.page_to_leaf.len();
        let need_compact = (live * 4 < self.leaves.capacity() && self.leaves.capacity() > 64)
            || (live * 4 < self.page_to_leaf.capacity() && self.page_to_leaf.capacity() > 64);
        if !need_compact {
            return;
        }
        self.rebuild_from_pages(pages);
        self.leaves.shrink_to_fit();
        self.free_leaves.shrink_to_fit();
        self.internals.shrink_to_fit();
        self.free_internals.shrink_to_fit();
        self.page_to_leaf.shrink_to_fit();
    }

    /// Heap bytes owned by this `OrderTree` (counted in `unique_live_bytes`).
    pub(crate) fn heap_bytes(&self) -> usize {
        self.leaves.capacity() * std::mem::size_of::<OrderLeaf>()
            + self.free_leaves.capacity() * std::mem::size_of::<u32>()
            + self.internals.capacity() * std::mem::size_of::<OrderInternal>()
            + self.free_internals.capacity() * std::mem::size_of::<u32>()
            + super::indexes::canonical_map_capacity(self.page_to_leaf.capacity())
                * (std::mem::size_of::<PageId>() + std::mem::size_of::<LeafHandle>() + 8)
    }

    /// Stack-only snapshot of `OrderTree` container capacities for exact rollback.
    #[inline]
    pub(crate) fn caps(&self) -> OrderCaps {
        OrderCaps {
            leaves: self.leaves.capacity(),
            free_leaves: self.free_leaves.capacity(),
            internals: self.internals.capacity(),
            free_internals: self.free_internals.capacity(),
            page_to_leaf: super::indexes::canonical_map_capacity(self.page_to_leaf.capacity()),
        }
    }

    /// Restores exact container capacities after rollback reconstruction.
    pub(crate) fn restore_caps(&mut self, caps: OrderCaps) {
        super::indexes::resize_vec_capacity_exact(&mut self.leaves, caps.leaves);
        super::indexes::resize_vec_capacity_exact(&mut self.free_leaves, caps.free_leaves);
        super::indexes::resize_vec_capacity_exact(&mut self.internals, caps.internals);
        super::indexes::resize_vec_capacity_exact(&mut self.free_internals, caps.free_internals);
        super::indexes::resize_map_capacity_exact(&mut self.page_to_leaf, caps.page_to_leaf);
    }
}

/// Stack-only snapshot of `OrderTree` container capacities (zero heap allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OrderCaps {
    pub(crate) leaves: usize,
    pub(crate) free_leaves: usize,
    pub(crate) internals: usize,
    pub(crate) free_internals: usize,
    pub(crate) page_to_leaf: usize,
}
