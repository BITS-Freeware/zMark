//! Global cross-page dependency indexes owned mutably by `IncrementalDoc`
//! (NEVER cloned on `Snapshot`):
//! - Parent-pointer `OrderTree`
//! - `LinkDefIndex` (first-definition-wins + candidate ref reverse index + `K_INDEX_CAP`)
//! - `HeadingIndex` (unprefixed base slugs + 2-key ownership-transfer closure + `SLUG_WORK_CAP`)
//! - `FootnoteIndex` & `FooterCache` (last-definition-wins, orphans, preserved spelling,
//!   backlink multiplicity, nested definitions, single-`<li>` splice updates, cross-index
//!   footer invalidation).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use zmark_core::extension::Options;
use zmark_core::parser::FragmentScratch;
use zmark_core::problems::Problem;
use zmark_core::{FragmentLinkDefs, ResolvedLinkDef};
use zmark_ext::footnotes::{
    BROKEN_REF_PREFIX, FootnoteItem, capture_footnote_def_item, render_footnote_item_with_ix,
};

use super::btree::BTreeRoot;
use super::order_tree::OrderTree;
use super::page::{
    BlockPage, FnRefOverride, FootnoteRenderOverrides, LocalDef, LocalFootnoteDef,
    LocalFootnoteRef, PageBuildScratch, PageId, compute_heading_slug_with_fn_refs,
};

/// Work cap for incremental index mutations across all stages of a single edit
/// before falling back to direct document-order linear rebuilds.
pub(crate) const K_INDEX_CAP: usize = 512;

/// Shared work admission budget across all `K_INDEX_CAP` stages of one edit
/// (pre-`OrderTree`, `LinkDefIndex`, reverse-edge collection, `update_refs`,
/// and `FootnoteIndex` bucket reconciliation).
#[derive(Clone, Copy, Debug)]
pub(crate) struct IndexWorkBudget {
    used: usize,
    cap: usize,
}

impl IndexWorkBudget {
    #[inline]
    pub(crate) fn new(cap: usize) -> Self {
        Self { used: 0, cap }
    }

    #[inline]
    pub(crate) fn charge(&mut self, units: usize) -> bool {
        self.used = self.used.saturating_add(units);
        self.used <= self.cap
    }

    #[inline]
    #[cfg(test)]
    pub(crate) fn used(&self) -> usize {
        self.used
    }
}

/// Work cap for incremental heading-slug closure visits + probes before
/// falling back to one linear `O(H)` replay over the compact heading table.
pub(crate) const SLUG_WORK_CAP: usize = 512;

/// Total heading-text bytes cap inside incremental slug closure before
/// falling back to linear replay.
pub(crate) const SLUG_TEXT_BYTES_CAP: usize = 64 * 1024;

/// Closing tags appended after the last footnote `<li>`.
pub(crate) const FOOTER_CLOSER: &str = "</ol>\n</section>\n";

/// Document-order occurrence key: `(PageId, local_ordinal)`.
pub(crate) type OccKey = (PageId, u32);

/// One link-definition occurrence in `LinkDefIndex`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DefOcc {
    pub(crate) key: OccKey,
    pub(crate) destination: Arc<str>,
    pub(crate) title: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WinnerVal {
    destination: Arc<str>,
    title: Option<Arc<str>>,
}

/// Inline-1 bucket eliminating ~99.9% of single-element `Vec` heap allocations
/// across `LinkDefIndex`, `HeadingIndex`, and `FootnoteIndex`.
#[derive(Clone, Debug)]
pub(crate) enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> OneOrMany<T> {
    #[inline]
    pub(crate) fn as_slice(&self) -> &[T] {
        match self {
            OneOrMany::One(x) => std::slice::from_ref(x),
            OneOrMany::Many(v) => v.as_slice(),
        }
    }

    #[inline]
    pub(crate) fn as_slice_mut(&mut self) -> &mut [T] {
        match self {
            OneOrMany::One(x) => std::slice::from_mut(x),
            OneOrMany::Many(v) => v.as_mut_slice(),
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        match self {
            OneOrMany::One(_) => 1,
            OneOrMany::Many(v) => v.len(),
        }
    }

    #[inline]
    pub(crate) fn first(&self) -> Option<&T> {
        match self {
            OneOrMany::One(x) => Some(x),
            OneOrMany::Many(v) => v.first(),
        }
    }

    #[inline]
    pub(crate) fn last(&self) -> Option<&T> {
        match self {
            OneOrMany::One(x) => Some(x),
            OneOrMany::Many(v) => v.last(),
        }
    }

    #[inline]
    pub(crate) fn push(&mut self, item: T) {
        match self {
            OneOrMany::Many(v) => {
                v.push(item);
                debug_assert_eq!(v.capacity(), v.len().next_power_of_two());
            }
            OneOrMany::One(_) => {
                // Temporarily swap to transition One -> Many without unsafe.
                let placeholder = OneOrMany::Many(Vec::with_capacity(2));
                let OneOrMany::One(first) = std::mem::replace(self, placeholder) else {
                    unreachable!();
                };
                if let OneOrMany::Many(v) = self {
                    v.push(first);
                    v.push(item);
                    debug_assert_eq!(v.capacity(), 2);
                }
            }
        }
    }

    pub(crate) fn insert(&mut self, idx: usize, item: T) {
        match self {
            OneOrMany::Many(v) => {
                v.insert(idx, item);
                debug_assert_eq!(v.capacity(), v.len().next_power_of_two());
            }
            OneOrMany::One(_) => {
                let placeholder = OneOrMany::Many(Vec::with_capacity(2));
                let OneOrMany::One(first) = std::mem::replace(self, placeholder) else {
                    unreachable!();
                };
                if let OneOrMany::Many(v) = self {
                    if idx == 0 {
                        v.push(item);
                        v.push(first);
                    } else {
                        v.push(first);
                        v.push(item);
                    }
                    debug_assert_eq!(v.capacity(), 2);
                }
            }
        }
    }

    /// Retains elements matching `pred`. Returns `true` if the bucket became empty.
    /// Keeps `Many` capacity canonical at `len.next_power_of_two()` so shrink
    /// operations immediately release spare slots and match `rebuild_from_tree`
    /// identically on rollback.
    pub(crate) fn retain(&mut self, mut pred: impl FnMut(&T) -> bool) -> bool {
        match self {
            OneOrMany::One(x) => !pred(x),
            OneOrMany::Many(v) => {
                v.retain(pred);
                if v.is_empty() {
                    true
                } else if v.len() == 1 {
                    let only = v.pop().unwrap();
                    *self = OneOrMany::One(only);
                    false
                } else {
                    let canonical_cap = v.len().next_power_of_two();
                    if v.capacity() != canonical_cap {
                        resize_vec_capacity_exact(v, canonical_cap);
                    }
                    false
                }
            }
        }
    }

    #[inline]
    pub(crate) fn maybe_shrink(&mut self) {
        if let OneOrMany::Many(v) = self {
            let canonical_cap = v.len().next_power_of_two();
            if v.capacity() != canonical_cap {
                resize_vec_capacity_exact(v, canonical_cap);
            }
        }
    }

    #[inline]
    pub(crate) fn extra_heap_bytes(&self) -> usize {
        match self {
            OneOrMany::One(_) => 0,
            OneOrMany::Many(v) => v.capacity() * std::mem::size_of::<T>(),
        }
    }
}

#[inline]
fn map_push_one_or_many<K: Eq + std::hash::Hash, V>(
    map: &mut HashMap<K, OneOrMany<V>>,
    key: K,
    val: V,
) {
    match map.entry(key) {
        std::collections::hash_map::Entry::Vacant(e) => {
            e.insert(OneOrMany::One(val));
        }
        std::collections::hash_map::Entry::Occupied(mut e) => {
            e.get_mut().push(val);
        }
    }
}

/// Global link reference definition index + candidate reference reverse map.
#[derive(Default, Debug)]
pub(crate) struct LinkDefIndex {
    /// Keyed by normalized label; each bucket is sorted in document order via
    /// `OrderTree::cmp_occ` so `bucket.first()` is ALWAYS the CommonMark §4.7
    /// first-definition-wins winner.
    pub(crate) defs_by_label: HashMap<Arc<str>, OneOrMany<DefOcc>>,
    /// Reverse edges: normalized candidate label -> pages whose inline parse
    /// observed that candidate label.
    pub(crate) refs_by_label: HashMap<Arc<str>, OneOrMany<PageId>>,
}

impl FragmentLinkDefs for LinkDefIndex {
    #[inline]
    fn is_empty(&self) -> bool {
        self.defs_by_label.is_empty()
    }

    #[inline]
    fn get_cost(&self, normalized_label: &str) -> Option<usize> {
        let def = self.defs_by_label.get(normalized_label)?.first()?;
        Some(def.destination.len() + def.title.as_ref().map_or(0, |t| t.len()))
    }

    #[inline]
    fn get_owned(&self, normalized_label: &str) -> Option<(String, Option<String>)> {
        let def = self.defs_by_label.get(normalized_label)?.first()?;
        Some((
            def.destination.to_string(),
            def.title.as_ref().map(ToString::to_string),
        ))
    }
}

/// Zero-alloc `FragmentLinkDefs` wrapper backed by the active `source`'s
/// `SpannedDef`s (for cold open and same-window edits): returns
/// `ResolvedLinkDef::SrcSpans` whenever the global winner lives inside the
/// active `source` slice so Phase-2 allocates ZERO `String`s and `PageArena`
/// stores `PageText::Slice`!
pub(crate) struct LocalBackedLinkDefs<'a, 'idx> {
    pub(crate) global: &'idx LinkDefIndex,
    pub(crate) src: &'a str,
    pub(crate) first_page_id: PageId,
    pub(crate) page_def_starts: &'idx [usize],
    pub(crate) raw_defs: &'idx [zmark_core::node::SpannedDef<'a>],
}

#[inline]
#[allow(clippy::ptr_arg)]
fn cow_src_span(cow: &std::borrow::Cow<'_, str>, src: &str) -> Option<(u32, u32)> {
    let std::borrow::Cow::Borrowed(s) = cow else {
        return None;
    };
    let base = src.as_ptr() as usize;
    let ptr = s.as_ptr() as usize;
    if ptr >= base {
        let start = ptr - base;
        let end = start.saturating_add(s.len());
        if end <= src.len() && src.is_char_boundary(start) && src.is_char_boundary(end) {
            if let (Ok(s32), Ok(e32)) = (u32::try_from(start), u32::try_from(end)) {
                return Some((s32, e32));
            }
        }
    }
    None
}

impl FragmentLinkDefs for LocalBackedLinkDefs<'_, '_> {
    #[inline]
    fn is_empty(&self) -> bool {
        self.global.is_empty()
    }

    #[inline]
    fn get_cost(&self, normalized_label: &str) -> Option<usize> {
        self.global.get_cost(normalized_label)
    }

    #[inline]
    fn get_owned(&self, normalized_label: &str) -> Option<(String, Option<String>)> {
        self.global.get_owned(normalized_label)
    }

    #[inline]
    fn resolve(&self, normalized_label: &str) -> Option<ResolvedLinkDef> {
        let def = self.global.defs_by_label.get(normalized_label)?.first()?;
        if !self.page_def_starts.is_empty() && def.key.0.0 >= self.first_page_id.0 {
            let rel = (def.key.0.0 - self.first_page_id.0) as usize;
            if rel < self.page_def_starts.len() {
                let raw_idx = self.page_def_starts[rel] + def.key.1 as usize;
                if let Some(spanned) = self.raw_defs.get(raw_idx) {
                    if let Some(dest) = cow_src_span(&spanned.def.destination, self.src) {
                        match &spanned.def.title {
                            None => {
                                return Some(ResolvedLinkDef::SrcSpans { dest, title: None });
                            }
                            Some(t) => {
                                if let Some(t_span) = cow_src_span(t, self.src) {
                                    return Some(ResolvedLinkDef::SrcSpans {
                                        dest,
                                        title: Some(t_span),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        Some(ResolvedLinkDef::Owned(
            def.destination.to_string(),
            def.title.as_ref().map(ToString::to_string),
        ))
    }
}

impl LinkDefIndex {
    fn winner(&self, label: &str) -> Option<WinnerVal> {
        self.defs_by_label.get(label)?.first().map(|d| WinnerVal {
            destination: Arc::clone(&d.destination),
            title: d.title.as_ref().map(Arc::clone),
        })
    }

    /// Rebuilds BOTH `defs_by_label` and `refs_by_label` directly in ONE
    /// document-order pass over `tree` (ZERO comparison-tree insertion!).
    pub(crate) fn rebuild_from_tree(&mut self, tree: &BTreeRoot) {
        self.defs_by_label.clear();
        self.refs_by_label.clear();
        let est = tree.page_count();
        self.refs_by_label.reserve(est);
        tree.for_each_leaf(&mut |page| {
            let pid = page.id;
            for def in page.summary.defs.iter() {
                map_push_one_or_many(
                    &mut self.defs_by_label,
                    Arc::clone(&def.normalized_label),
                    DefOcc {
                        key: (pid, def.local_ordinal),
                        destination: Arc::clone(&def.destination),
                        title: def.title.as_ref().map(Arc::clone),
                    },
                );
            }
            for label in page.summary.candidate_ref_labels.iter() {
                map_push_one_or_many(&mut self.refs_by_label, Arc::clone(label), pid);
            }
        });
    }

    /// Rebuilds ONLY `defs_by_label` directly in ONE document-order pass.
    pub(crate) fn rebuild_defs_from_tree(&mut self, tree: &BTreeRoot) {
        self.defs_by_label.clear();
        tree.for_each_leaf(&mut |page| {
            let pid = page.id;
            for def in page.summary.defs.iter() {
                map_push_one_or_many(
                    &mut self.defs_by_label,
                    Arc::clone(&def.normalized_label),
                    DefOcc {
                        key: (pid, def.local_ordinal),
                        destination: Arc::clone(&def.destination),
                        title: def.title.as_ref().map(Arc::clone),
                    },
                );
            }
        });
    }

    /// Rebuilds ONLY `refs_by_label` directly in ONE document-order pass.
    pub(crate) fn rebuild_refs_from_tree(&mut self, tree: &BTreeRoot) {
        self.refs_by_label.clear();
        let mut est = 0usize;
        tree.for_each_leaf(&mut |p| est += p.summary.candidate_ref_labels.len());
        self.refs_by_label.reserve(est);
        tree.for_each_leaf(&mut |page| {
            let pid = page.id;
            for label in page.summary.candidate_ref_labels.iter() {
                map_push_one_or_many(&mut self.refs_by_label, Arc::clone(label), pid);
            }
        });
    }

    /// Direct insertion helper for cold open (document-order append).
    #[inline]
    pub(crate) fn push_def_in_order(&mut self, label: Arc<str>, occ: DefOcc) {
        map_push_one_or_many(&mut self.defs_by_label, label, occ);
    }

    /// Incrementally updates `defs_by_label` for `removed_pages` -> `added_defs`.
    pub(crate) fn update_defs(
        &mut self,
        removed_pages: &[Arc<BlockPage>],
        added_defs: &[(PageId, &[LocalDef])],
        order: &OrderTree,
        full_tree_for_rebuild: Option<&BTreeRoot>,
        budget: &mut IndexWorkBudget,
    ) -> (Vec<Arc<str>>, bool) {
        let any_old = removed_pages.iter().any(|p| !p.summary.defs.is_empty());
        let any_new = added_defs.iter().any(|(_, defs)| !defs.is_empty());
        if !any_old && !any_new {
            return (Vec::new(), false);
        }

        // Zero-alloc fast path: same page positions and identical definitions ->
        // charge comparison AND bucket scans against shared `budget`.
        if removed_pages.len() == added_defs.len() {
            let mut fast_same = true;
            for (old_p, &(_, new_defs)) in removed_pages.iter().zip(added_defs.iter()) {
                let cmp_len = old_p.summary.defs.len().max(new_defs.len()).max(1);
                if !budget.charge(cmp_len) {
                    if let Some(tree) = full_tree_for_rebuild {
                        self.rebuild_defs_from_tree(tree);
                    }
                    return (Vec::new(), true);
                }
                if old_p.summary.defs.as_ref() != new_defs {
                    fast_same = false;
                    break;
                }
            }
            if fast_same {
                for (old_p, &(new_pid, _)) in removed_pages.iter().zip(added_defs.iter()) {
                    if old_p.id == new_pid {
                        continue;
                    }
                    for def in old_p.summary.defs.iter() {
                        if let Some(bucket) = self.defs_by_label.get_mut(&def.normalized_label) {
                            if !budget.charge(bucket.len()) {
                                if let Some(tree) = full_tree_for_rebuild {
                                    self.rebuild_defs_from_tree(tree);
                                }
                                return (Vec::new(), true);
                            }
                            let old_key = (old_p.id, def.local_ordinal);
                            let new_key = (new_pid, def.local_ordinal);
                            for occ in bucket.as_slice_mut() {
                                if occ.key == old_key {
                                    occ.key = new_key;
                                    break;
                                }
                            }
                        }
                    }
                }
                return (Vec::new(), false);
            }
        }

        let mut touched_labels: HashSet<Arc<str>> = HashSet::new();
        for p in removed_pages {
            for d in p.summary.defs.iter() {
                if !budget.charge(1) {
                    if let Some(tree) = full_tree_for_rebuild {
                        self.rebuild_defs_from_tree(tree);
                    }
                    return (Vec::new(), true);
                }
                touched_labels.insert(Arc::clone(&d.normalized_label));
            }
        }
        for (_, defs) in added_defs {
            for d in *defs {
                if !budget.charge(1) {
                    if let Some(tree) = full_tree_for_rebuild {
                        self.rebuild_defs_from_tree(tree);
                    }
                    return (Vec::new(), true);
                }
                touched_labels.insert(Arc::clone(&d.normalized_label));
            }
        }

        let mut old_winners: HashMap<Arc<str>, Option<WinnerVal>> =
            HashMap::with_capacity(touched_labels.len());
        for label in &touched_labels {
            if !budget.charge(1) {
                if let Some(tree) = full_tree_for_rebuild {
                    self.rebuild_defs_from_tree(tree);
                }
                return (Vec::new(), true);
            }
            old_winners.insert(Arc::clone(label), self.winner(label));
        }

        let removed_ids: HashSet<PageId> = removed_pages.iter().map(|p| p.id).collect();
        let mut exceeded = false;

        for label in &touched_labels {
            if let Some(bucket) = self.defs_by_label.get_mut(label) {
                if !budget.charge(bucket.len()) {
                    exceeded = true;
                    break;
                }
                if bucket.retain(|occ| !removed_ids.contains(&occ.key.0)) {
                    self.defs_by_label.remove(label);
                }
            }
        }

        if !exceeded {
            'outer: for &(pid, defs) in added_defs {
                for def in defs {
                    let occ = DefOcc {
                        key: (pid, def.local_ordinal),
                        destination: Arc::clone(&def.destination),
                        title: def.title.as_ref().map(Arc::clone),
                    };
                    match self.defs_by_label.entry(Arc::clone(&def.normalized_label)) {
                        std::collections::hash_map::Entry::Vacant(e) => {
                            if !budget.charge(1) {
                                exceeded = true;
                                break 'outer;
                            }
                            e.insert(OneOrMany::One(occ));
                        }
                        std::collections::hash_map::Entry::Occupied(mut e) => {
                            let bucket = e.get_mut();
                            if !budget.charge(bucket.len() + 1) {
                                exceeded = true;
                                break 'outer;
                            }
                            let pos = bucket
                                .as_slice()
                                .binary_search_by(|existing| order.cmp_occ(existing.key, occ.key))
                                .unwrap_or_else(|e| e);
                            bucket.insert(pos, occ);
                        }
                    }
                }
            }
        }

        if exceeded {
            if let Some(tree) = full_tree_for_rebuild {
                self.rebuild_defs_from_tree(tree);
            }
        }

        let mut changed = Vec::new();
        for (label, old_w) in old_winners {
            let new_w = self.winner(&label);
            if old_w != new_w {
                changed.push(label);
            }
        }
        (changed, exceeded)
    }

    /// Incrementally updates `refs_by_label` for pages whose candidate labels
    /// changed, charging comparisons and mutations to the shared `budget`.
    pub(crate) fn update_refs(
        &mut self,
        removed_pages: &[Arc<BlockPage>],
        added_pages: &[Arc<BlockPage>],
        budget: &mut IndexWorkBudget,
    ) -> bool {
        // Zero-alloc fast path: 1-for-1 page replacement with identical candidate labels.
        if removed_pages.len() == 1 && added_pages.len() == 1 {
            let old_p = &removed_pages[0];
            let new_p = &added_pages[0];
            let cmp_len = old_p
                .summary
                .candidate_ref_labels
                .len()
                .max(new_p.summary.candidate_ref_labels.len());
            if cmp_len > 0 && !budget.charge(cmp_len) {
                return true;
            }
            if old_p.summary.candidate_ref_labels == new_p.summary.candidate_ref_labels {
                if old_p.id != new_p.id {
                    for label in old_p.summary.candidate_ref_labels.iter() {
                        if let Some(bucket) = self.refs_by_label.get_mut(label) {
                            if !budget.charge(bucket.len()) {
                                return true;
                            }
                            for slot in bucket.as_slice_mut() {
                                if *slot == old_p.id {
                                    *slot = new_p.id;
                                    break;
                                }
                            }
                        }
                    }
                }
                return false;
            }
        }

        let removed_ids: HashSet<PageId> = removed_pages.iter().map(|p| p.id).collect();
        let mut removed_labels: HashSet<&str> = HashSet::new();
        for p in removed_pages {
            for label in p.summary.candidate_ref_labels.iter() {
                if !budget.charge(1) {
                    return true;
                }
                removed_labels.insert(label);
            }
        }
        for label in removed_labels {
            if let Some(bucket) = self.refs_by_label.get_mut(label) {
                if !budget.charge(bucket.len()) {
                    return true;
                }
                if bucket.retain(|pid| !removed_ids.contains(pid)) {
                    self.refs_by_label.remove(label);
                }
            }
        }
        for p in added_pages {
            for label in p.summary.candidate_ref_labels.iter() {
                if !budget.charge(1) {
                    return true;
                }
                map_push_one_or_many(&mut self.refs_by_label, Arc::clone(label), p.id);
            }
        }
        false
    }

    /// Collects all pages referencing any label in `changed_labels` outside
    /// `exclude_ids`, charging every reverse-edge visit against shared `budget`.
    /// Returns `None` if work exceeds budget (caller takes linear full replay).
    pub(crate) fn pages_referencing(
        &self,
        changed_labels: &[Arc<str>],
        exclude_ids: &HashSet<PageId>,
        order: &OrderTree,
        budget: &mut IndexWorkBudget,
    ) -> Option<Vec<PageId>> {
        if changed_labels.is_empty() {
            return Some(Vec::new());
        }
        let mut set: HashSet<PageId> = HashSet::new();
        for label in changed_labels {
            if !budget.charge(1) {
                return None;
            }
            if let Some(pages) = self.refs_by_label.get(label) {
                for &pid in pages.as_slice() {
                    if !budget.charge(1) {
                        return None;
                    }
                    if !exclude_ids.contains(&pid) {
                        set.insert(pid);
                    }
                }
            }
        }
        let mut out: Vec<PageId> = set.into_iter().collect();
        out.sort_by(|&a, &b| order.cmp_pages(a, b));
        Some(out)
    }

    pub(crate) fn maybe_shrink(&mut self) {
        if self.defs_by_label.len() * 4 < self.defs_by_label.capacity()
            && self.defs_by_label.capacity() > 64
        {
            self.defs_by_label.shrink_to_fit();
        }
        if self.refs_by_label.len() * 4 < self.refs_by_label.capacity()
            && self.refs_by_label.capacity() > 64
        {
            self.refs_by_label.shrink_to_fit();
        }
        for v in self.defs_by_label.values_mut() {
            v.maybe_shrink();
        }
        for v in self.refs_by_label.values_mut() {
            v.maybe_shrink();
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        let mut total = canonical_map_capacity(self.defs_by_label.capacity())
            * (std::mem::size_of::<Arc<str>>() + std::mem::size_of::<OneOrMany<DefOcc>>() + 8)
            + canonical_map_capacity(self.refs_by_label.capacity())
                * (std::mem::size_of::<Arc<str>>() + std::mem::size_of::<OneOrMany<PageId>>() + 8);
        for v in self.defs_by_label.values() {
            total += v.extra_heap_bytes();
        }
        for v in self.refs_by_label.values() {
            total += v.extra_heap_bytes();
        }
        total
    }

    #[inline]
    pub(crate) fn caps(&self) -> (usize, usize) {
        (
            canonical_map_capacity(self.defs_by_label.capacity()),
            canonical_map_capacity(self.refs_by_label.capacity()),
        )
    }

    pub(crate) fn restore_caps(&mut self, caps: (usize, usize)) {
        resize_map_capacity_exact(&mut self.defs_by_label, caps.0);
        resize_map_capacity_exact(&mut self.refs_by_label, caps.1);
    }
}

/// One heading occurrence stored in `HeadingIndex`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeadingEntry {
    pub(crate) key: OccKey,
    pub(crate) node_idx: u32,
    pub(crate) base_slug: Arc<str>,
    pub(crate) text_bytes: u32,
    pub(crate) inside_footnote_def: bool,
}

/// Global heading-slug index operating strictly on **unprefixed** base slugs
/// (`id_prefix` applied only at render emission).
#[derive(Default, Debug)]
pub(crate) struct HeadingIndex {
    pub(crate) headings_by_base: HashMap<Arc<str>, OneOrMany<HeadingEntry>>,
    pub(crate) assigned_by_key: HashMap<OccKey, Arc<str>>,
    pub(crate) owner_by_slug: HashMap<Arc<str>, OccKey>,
    pub(crate) base_by_key: HashMap<OccKey, Arc<str>>,
}

/// Strips ONE positive integer suffix `-N` (`N >= 1`, no leading zero) from
/// `slug`, matching `github-slugger`'s `original-{count}` scheme.
pub(crate) fn strip_one_pos_int_suffix(slug: &str) -> Option<&str> {
    let dash = slug.rfind('-')?;
    let suffix = &slug[dash + 1..];
    if suffix.is_empty() || suffix.starts_with('0') || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(&slug[..dash])
}

impl HeadingIndex {
    /// Builds a page's unresolved footnote-reference lookup ONCE per page
    /// (`O(R)` per page instead of `O(H * R)` per heading).
    fn unresolved_refs_for_page<'a>(
        page: &'a BlockPage,
        footnotes: Option<&FootnoteIndex>,
    ) -> Option<HashMap<u32, &'a str>> {
        let fn_idx = footnotes?;
        if page.summary.fn_refs.is_empty() || !page.summary.headings.iter().any(|h| h.has_fn_ref) {
            return None;
        }
        let page_assigns = fn_idx.ref_assignments_by_page.get(&page.id);
        let mut unresolved: HashMap<u32, &'a str> = HashMap::new();
        for r in &page.summary.fn_refs {
            let is_resolved = page_assigns
                .and_then(|v| v.get(r.local_ordinal as usize))
                .and_then(Option::as_ref)
                .is_some();
            if !is_resolved {
                unresolved.insert(r.node_idx, r.raw_label.as_ref());
            }
        }
        (!unresolved.is_empty()).then_some(unresolved)
    }

    #[inline]
    fn effective_heading_base_with_map(
        page: &BlockPage,
        h: &super::page::LocalHeading,
        unresolved: Option<&HashMap<u32, &str>>,
    ) -> (Arc<str>, u32) {
        if !h.has_fn_ref {
            return (Arc::clone(&h.base_slug), h.text_bytes);
        }
        let Some(map) = unresolved else {
            return (Arc::clone(&h.base_slug), h.text_bytes);
        };
        compute_heading_slug_with_fn_refs(&page.arena, &page.src, h.node_idx, map)
    }

    /// Direct linear `O(H + R)` rebuild over `tree` in document order using
    /// `github-slugger 2.0.0` original-base counters, building each page's
    /// unresolved footnote map AT MOST ONCE per page.
    pub(crate) fn rebuild_from_tree(
        &mut self,
        tree: &BTreeRoot,
        footnotes: Option<&FootnoteIndex>,
    ) {
        self.headings_by_base.clear();
        self.assigned_by_key.clear();
        self.owner_by_slug.clear();
        self.base_by_key.clear();

        let mut total_headings = 0usize;
        tree.for_each_leaf(&mut |p| total_headings += p.summary.headings.len());
        self.headings_by_base.reserve(total_headings);
        self.assigned_by_key.reserve(total_headings);
        self.owner_by_slug.reserve(total_headings);
        self.base_by_key.reserve(total_headings);

        let mut occurrences: HashMap<Arc<str>, u64> = HashMap::new();
        tree.for_each_leaf(&mut |page| {
            let pid = page.id;
            if page.summary.headings.is_empty() {
                return;
            }
            let unresolved = Self::unresolved_refs_for_page(page, footnotes);
            for h in page.summary.headings.iter() {
                let key = (pid, h.local_ordinal);
                let (eff_base, eff_bytes) =
                    Self::effective_heading_base_with_map(page, h, unresolved.as_ref());
                let assigned = if !self.owner_by_slug.contains_key(eff_base.as_ref()) {
                    Arc::clone(&eff_base)
                } else {
                    loop {
                        let count = occurrences.entry(Arc::clone(&eff_base)).or_insert(0);
                        *count += 1;
                        let cand: Arc<str> = Arc::from(format!("{eff_base}-{count}"));
                        if !self.owner_by_slug.contains_key(cand.as_ref()) {
                            break cand;
                        }
                    }
                };
                map_push_one_or_many(
                    &mut self.headings_by_base,
                    Arc::clone(&eff_base),
                    HeadingEntry {
                        key,
                        node_idx: h.node_idx,
                        base_slug: Arc::clone(&eff_base),
                        text_bytes: eff_bytes,
                        inside_footnote_def: h.inside_footnote_def,
                    },
                );
                self.assigned_by_key.insert(key, Arc::clone(&assigned));
                self.owner_by_slug.insert(assigned, key);
                self.base_by_key.insert(key, eff_base);
            }
        });
    }

    pub(crate) fn slugs_by_node_for_page<'a>(&'a self, page: &BlockPage) -> Vec<(u32, &'a str)> {
        page.summary
            .headings
            .iter()
            .filter_map(|h| {
                self.assigned_by_key
                    .get(&(page.id, h.local_ordinal))
                    .map(|s| (h.node_idx, s.as_ref()))
            })
            .collect()
    }

    /// Reconciles heading slugs with ownership-transfer 2-key closure and
    /// `SLUG_WORK_CAP` / `SLUG_TEXT_BYTES_CAP` linear fallback.
    /// Returns `(dirty_body_pages_with_leaf_idx, dirty_footnote_pages)` in document order.
    pub(crate) fn reconcile(
        &mut self,
        removed_pages: &[Arc<BlockPage>],
        added_pages: &[Arc<BlockPage>],
        footnotes: Option<&FootnoteIndex>,
        order: &OrderTree,
        tree: &BTreeRoot,
    ) -> (Vec<(usize, PageId)>, Vec<PageId>) {
        let any_old = removed_pages.iter().any(|p| !p.summary.headings.is_empty());
        let any_new = added_pages.iter().any(|p| !p.summary.headings.is_empty());
        if !any_old && !any_new {
            return (Vec::new(), Vec::new());
        }

        let mut work = 0usize;
        let mut text_bytes_work = 0usize;
        let mut fallback_linear = false;

        // Zero-alloc fast path: identical effective heading base slugs on same page positions,
        // fully charged against `SLUG_WORK_CAP` / `SLUG_TEXT_BYTES_CAP` (including
        // per-page unresolved-ref lookup built once per page).
        if removed_pages.len() == added_pages.len() {
            let mut same_headings = true;
            'check_same: for (old_p, new_p) in removed_pages.iter().zip(added_pages.iter()) {
                if old_p.summary.headings.len() != new_p.summary.headings.len() {
                    same_headings = false;
                    break;
                }
                let need_fn_map = new_p.summary.headings.iter().any(|h| h.has_fn_ref);
                let unresolved = if need_fn_map {
                    work += new_p.summary.fn_refs.len();
                    if work > SLUG_WORK_CAP {
                        fallback_linear = true;
                        same_headings = false;
                        break 'check_same;
                    }
                    Self::unresolved_refs_for_page(new_p, footnotes)
                } else {
                    None
                };
                for (oh, nh) in old_p
                    .summary
                    .headings
                    .iter()
                    .zip(new_p.summary.headings.iter())
                {
                    work += 1;
                    text_bytes_work = text_bytes_work.saturating_add(nh.text_bytes as usize);
                    if work > SLUG_WORK_CAP || text_bytes_work > SLUG_TEXT_BYTES_CAP {
                        fallback_linear = true;
                        same_headings = false;
                        break 'check_same;
                    }
                    let old_key = (old_p.id, oh.local_ordinal);
                    let old_base = self.base_by_key.get(&old_key).map(Arc::as_ref);
                    let matches = if !nh.has_fn_ref {
                        old_base == Some(nh.base_slug.as_ref())
                            && oh.local_ordinal == nh.local_ordinal
                    } else {
                        let (new_base, _) =
                            Self::effective_heading_base_with_map(new_p, nh, unresolved.as_ref());
                        old_base == Some(new_base.as_ref()) && oh.local_ordinal == nh.local_ordinal
                    };
                    if !matches {
                        same_headings = false;
                        break 'check_same;
                    }
                }
            }
            if same_headings {
                // Pre-check total bucket scan work BEFORE mutating `assigned_by_key`/`owner_by_slug`.
                let mut rekey_work = work;
                'check_rekey: for (old_p, new_p) in removed_pages.iter().zip(added_pages.iter()) {
                    if old_p.id == new_p.id {
                        continue;
                    }
                    for oh in old_p.summary.headings.iter() {
                        let old_key = (old_p.id, oh.local_ordinal);
                        let blen = self
                            .base_by_key
                            .get(&old_key)
                            .and_then(|b| self.headings_by_base.get(b))
                            .map_or(1, OneOrMany::len);
                        rekey_work += blen;
                        if rekey_work > SLUG_WORK_CAP {
                            fallback_linear = true;
                            break 'check_rekey;
                        }
                    }
                }
                if !fallback_linear {
                    for (old_p, new_p) in removed_pages.iter().zip(added_pages.iter()) {
                        if old_p.id == new_p.id {
                            continue;
                        }
                        for (oh, nh) in old_p
                            .summary
                            .headings
                            .iter()
                            .zip(new_p.summary.headings.iter())
                        {
                            let old_key = (old_p.id, oh.local_ordinal);
                            let new_key = (new_p.id, nh.local_ordinal);
                            if let Some(slug) = self.assigned_by_key.remove(&old_key) {
                                self.owner_by_slug.insert(Arc::clone(&slug), new_key);
                                self.assigned_by_key.insert(new_key, slug);
                            }
                            if let Some(base) = self.base_by_key.remove(&old_key) {
                                self.base_by_key.insert(new_key, Arc::clone(&base));
                                if let Some(bucket) = self.headings_by_base.get_mut(&base) {
                                    if let Some(entry) =
                                        bucket.as_slice_mut().iter_mut().find(|e| e.key == old_key)
                                    {
                                        entry.key = new_key;
                                        entry.node_idx = nh.node_idx;
                                        entry.text_bytes = nh.text_bytes;
                                        entry.inside_footnote_def = nh.inside_footnote_def;
                                    }
                                }
                            }
                        }
                    }
                    return (Vec::new(), Vec::new());
                }
            }
        }

        // Seed dirty_bases from all removed and added headings,
        // charging every visit, bucket mutation, and snapshot against `SLUG_WORK_CAP`.
        let mut dirty_bases: HashSet<Arc<str>> = HashSet::new();
        let mut freed_slugs_from_removed: Vec<Arc<str>> = Vec::new();
        let mut old_owner_snapshot: HashMap<Arc<str>, OccKey> = HashMap::new();
        let mut old_assigned_snapshot: HashMap<OccKey, Arc<str>> = HashMap::new();

        if !fallback_linear {
            let removed_ids: HashSet<PageId> = removed_pages.iter().map(|p| p.id).collect();
            'rem_loop: for p in removed_pages {
                for h in &p.summary.headings {
                    work += 1;
                    text_bytes_work = text_bytes_work.saturating_add(h.text_bytes as usize);
                    if work > SLUG_WORK_CAP || text_bytes_work > SLUG_TEXT_BYTES_CAP {
                        fallback_linear = true;
                        break 'rem_loop;
                    }
                    let key = (p.id, h.local_ordinal);
                    if let Some(prev_base) = self.base_by_key.remove(&key) {
                        dirty_bases.insert(prev_base);
                    } else {
                        dirty_bases.insert(Arc::clone(&h.base_slug));
                    }
                    if let Some(old_slug) = self.assigned_by_key.remove(&key) {
                        self.owner_by_slug.remove(&old_slug);
                        freed_slugs_from_removed.push(old_slug);
                    }
                }
            }
            if !fallback_linear {
                for base in &dirty_bases {
                    if let Some(bucket) = self.headings_by_base.get_mut(base) {
                        work += bucket.len();
                        if work > SLUG_WORK_CAP {
                            fallback_linear = true;
                            break;
                        }
                        if bucket.retain(|e| !removed_ids.contains(&e.key.0)) {
                            self.headings_by_base.remove(base);
                        }
                    }
                }
            }
            if !fallback_linear {
                'add_loop: for p in added_pages {
                    let need_fn_map = p.summary.headings.iter().any(|h| h.has_fn_ref);
                    let unresolved = if need_fn_map {
                        work += p.summary.fn_refs.len();
                        if work > SLUG_WORK_CAP {
                            fallback_linear = true;
                            break 'add_loop;
                        }
                        Self::unresolved_refs_for_page(p, footnotes)
                    } else {
                        None
                    };
                    for h in &p.summary.headings {
                        work += 1;
                        text_bytes_work = text_bytes_work.saturating_add(h.text_bytes as usize);
                        if work > SLUG_WORK_CAP || text_bytes_work > SLUG_TEXT_BYTES_CAP {
                            fallback_linear = true;
                            break 'add_loop;
                        }
                        let key = (p.id, h.local_ordinal);
                        let (eff_base, eff_bytes) =
                            Self::effective_heading_base_with_map(p, h, unresolved.as_ref());
                        dirty_bases.insert(Arc::clone(&eff_base));
                        self.base_by_key.insert(key, Arc::clone(&eff_base));
                        map_push_one_or_many(
                            &mut self.headings_by_base,
                            Arc::clone(&eff_base),
                            HeadingEntry {
                                key,
                                node_idx: h.node_idx,
                                base_slug: eff_base,
                                text_bytes: eff_bytes,
                                inside_footnote_def: h.inside_footnote_def,
                            },
                        );
                    }
                }
            }
            if !fallback_linear {
                for s in &freed_slugs_from_removed {
                    work += 1;
                    if work > SLUG_WORK_CAP {
                        fallback_linear = true;
                        break;
                    }
                    if self.headings_by_base.contains_key(s) {
                        dirty_bases.insert(Arc::clone(s));
                    }
                    if let Some(parent_base) = strip_one_pos_int_suffix(s) {
                        if let Some((existing_k, _)) =
                            self.headings_by_base.get_key_value(parent_base)
                        {
                            dirty_bases.insert(Arc::clone(existing_k));
                        }
                    }
                }
            }
        }

        let mut snapshotted_bases: HashSet<Arc<str>> = HashSet::new();
        let mut final_entries: Vec<HeadingEntry> = Vec::new();
        let mut final_assigned: HashMap<OccKey, Arc<str>> = HashMap::new();

        while !fallback_linear {
            for base in &dirty_bases {
                if snapshotted_bases.insert(Arc::clone(base)) {
                    if let Some(bucket) = self.headings_by_base.get(base) {
                        for entry in bucket.as_slice() {
                            work += 1;
                            text_bytes_work =
                                text_bytes_work.saturating_add(entry.text_bytes as usize);
                            if work > SLUG_WORK_CAP || text_bytes_work > SLUG_TEXT_BYTES_CAP {
                                fallback_linear = true;
                                break;
                            }
                            if let Some(old_slug) = self.assigned_by_key.get(&entry.key) {
                                old_assigned_snapshot.insert(entry.key, Arc::clone(old_slug));
                                old_owner_snapshot.insert(Arc::clone(old_slug), entry.key);
                            }
                        }
                    }
                }
                if fallback_linear {
                    break;
                }
            }
            if fallback_linear {
                break;
            }

            final_entries.clear();
            for base in &dirty_bases {
                if let Some(bucket) = self.headings_by_base.get(base) {
                    for entry in bucket.as_slice() {
                        work += 1;
                        text_bytes_work = text_bytes_work.saturating_add(entry.text_bytes as usize);
                        if work > SLUG_WORK_CAP || text_bytes_work > SLUG_TEXT_BYTES_CAP {
                            fallback_linear = true;
                            break;
                        }
                        final_entries.push(entry.clone());
                    }
                }
                if fallback_linear {
                    break;
                }
            }
            if fallback_linear {
                break;
            }

            final_entries.sort_by(|a, b| order.cmp_occ(a.key, b.key));

            let mut local_occurrences: HashMap<Arc<str>, u64> =
                HashMap::with_capacity(final_entries.len());
            final_assigned.clear();
            let mut new_owners: HashMap<Arc<str>, OccKey> =
                HashMap::with_capacity(final_entries.len());
            let mut expanded = false;

            'replay: for entry in &final_entries {
                let original = &entry.base_slug;
                let mut candidate: Arc<str> = Arc::clone(original);
                loop {
                    work += 1;
                    if work > SLUG_WORK_CAP {
                        fallback_linear = true;
                        break 'replay;
                    }
                    if local_occurrences.contains_key(candidate.as_ref()) {
                        let count = local_occurrences.entry(Arc::clone(original)).or_insert(0);
                        *count += 1;
                        candidate = Arc::from(format!("{original}-{count}"));
                        continue;
                    }
                    if let Some(&out_key) = self.owner_by_slug.get(candidate.as_ref()) {
                        if let Some(out_base) = self.base_by_key.get(&out_key) {
                            if !dirty_bases.contains(out_base) {
                                dirty_bases.insert(Arc::clone(out_base));
                                expanded = true;
                                break 'replay;
                            }
                        }
                    }
                    local_occurrences.insert(Arc::clone(&candidate), 0);
                    new_owners.insert(Arc::clone(&candidate), entry.key);
                    final_assigned.insert(entry.key, candidate);
                    break;
                }
            }

            if fallback_linear {
                break;
            }
            if expanded {
                continue;
            }

            let mut newly_triggered: Vec<Arc<str>> = Vec::new();
            for (old_s, &old_k) in &old_owner_snapshot {
                let changed = match new_owners.get(old_s) {
                    None => true,
                    Some(&new_k) => new_k != old_k,
                };
                if changed {
                    work += 1;
                    if work > SLUG_WORK_CAP {
                        fallback_linear = true;
                        break;
                    }
                    if self.headings_by_base.contains_key(old_s) && !dirty_bases.contains(old_s) {
                        newly_triggered.push(Arc::clone(old_s));
                    }
                    if let Some(parent_base) = strip_one_pos_int_suffix(old_s) {
                        if let Some((existing_k, _)) =
                            self.headings_by_base.get_key_value(parent_base)
                        {
                            if !dirty_bases.contains(existing_k) {
                                newly_triggered.push(Arc::clone(existing_k));
                            }
                        }
                    }
                }
            }
            if fallback_linear {
                break;
            }
            for (new_s, &new_k) in &new_owners {
                let changed = match old_owner_snapshot.get(new_s) {
                    None => true,
                    Some(&old_k) => old_k != new_k,
                };
                if changed {
                    work += 1;
                    if work > SLUG_WORK_CAP {
                        fallback_linear = true;
                        break;
                    }
                    if self.headings_by_base.contains_key(new_s) && !dirty_bases.contains(new_s) {
                        newly_triggered.push(Arc::clone(new_s));
                    }
                    if let Some(parent_base) = strip_one_pos_int_suffix(new_s) {
                        if let Some((existing_k, _)) =
                            self.headings_by_base.get_key_value(parent_base)
                        {
                            if !dirty_bases.contains(existing_k) {
                                newly_triggered.push(Arc::clone(existing_k));
                            }
                        }
                    }
                }
            }
            if fallback_linear {
                break;
            }
            if newly_triggered.is_empty() {
                break;
            }
            for base in newly_triggered {
                dirty_bases.insert(base);
            }
        }

        let added_ids: HashSet<PageId> = added_pages.iter().map(|p| p.id).collect();

        if fallback_linear {
            let prev_assigned = std::mem::take(&mut self.assigned_by_key);
            self.rebuild_from_tree(tree, footnotes);
            // Collect dirty pages + exact leaf indices directly in document order
            // (zero post-fallback sort and zero O(K log N) leaf_index_of climbs).
            let mut body_vec: Vec<(usize, PageId)> = Vec::new();
            let mut fn_vec: Vec<PageId> = Vec::new();
            let mut leaf_idx = 0usize;
            tree.for_each_leaf(&mut |page| {
                let pid = page.id;
                let mut page_body_dirty = false;
                let mut page_fn_dirty = false;
                for h in &page.summary.headings {
                    let key = (pid, h.local_ordinal);
                    let new_s = self.assigned_by_key.get(&key);
                    let old_s = prev_assigned.get(&key);
                    if new_s != old_s {
                        if !added_ids.contains(&pid) {
                            page_body_dirty = true;
                        }
                        if h.inside_footnote_def {
                            page_fn_dirty = true;
                        }
                    }
                }
                if page_body_dirty {
                    body_vec.push((leaf_idx, pid));
                }
                if page_fn_dirty {
                    fn_vec.push(pid);
                }
                leaf_idx += 1;
            });
            return (body_vec, fn_vec);
        }

        let mut dirty_body_pages: HashSet<PageId> = HashSet::new();
        let mut dirty_fn_pages: HashSet<PageId> = HashSet::new();
        for old_slug in old_owner_snapshot.keys() {
            self.owner_by_slug.remove(old_slug);
        }
        for entry in &final_entries {
            if let Some(new_slug) = final_assigned.get(&entry.key) {
                let old_slug = old_assigned_snapshot.get(&entry.key);
                let changed = old_slug != Some(new_slug);
                self.assigned_by_key.insert(entry.key, Arc::clone(new_slug));
                self.owner_by_slug.insert(Arc::clone(new_slug), entry.key);
                if changed {
                    if !added_ids.contains(&entry.key.0) {
                        dirty_body_pages.insert(entry.key.0);
                    }
                    if entry.inside_footnote_def {
                        dirty_fn_pages.insert(entry.key.0);
                    }
                }
            }
        }

        let mut body_vec: Vec<(usize, PageId)> = dirty_body_pages
            .into_iter()
            .filter_map(|pid| order.leaf_index_of(pid).map(|lidx| (lidx, pid)))
            .collect();
        body_vec.sort_unstable_by_key(|&(lidx, _)| lidx);
        let mut fn_vec: Vec<PageId> = dirty_fn_pages.into_iter().collect();
        fn_vec.sort_by(|&a, &b| order.cmp_pages(a, b));
        (body_vec, fn_vec)
    }

    pub(crate) fn maybe_shrink(&mut self) {
        if self.headings_by_base.len() * 4 < self.headings_by_base.capacity()
            && self.headings_by_base.capacity() > 64
        {
            self.headings_by_base.shrink_to_fit();
        }
        if self.assigned_by_key.len() * 4 < self.assigned_by_key.capacity()
            && self.assigned_by_key.capacity() > 64
        {
            self.assigned_by_key.shrink_to_fit();
        }
        if self.owner_by_slug.len() * 4 < self.owner_by_slug.capacity()
            && self.owner_by_slug.capacity() > 64
        {
            self.owner_by_slug.shrink_to_fit();
        }
        if self.base_by_key.len() * 4 < self.base_by_key.capacity()
            && self.base_by_key.capacity() > 64
        {
            self.base_by_key.shrink_to_fit();
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        let mut total = canonical_map_capacity(self.headings_by_base.capacity())
            * (std::mem::size_of::<Arc<str>>()
                + std::mem::size_of::<OneOrMany<HeadingEntry>>()
                + 8)
            + canonical_map_capacity(self.assigned_by_key.capacity())
                * (std::mem::size_of::<OccKey>() + std::mem::size_of::<Arc<str>>() + 8)
            + canonical_map_capacity(self.owner_by_slug.capacity())
                * (std::mem::size_of::<Arc<str>>() + std::mem::size_of::<OccKey>() + 8)
            + canonical_map_capacity(self.base_by_key.capacity())
                * (std::mem::size_of::<OccKey>() + std::mem::size_of::<Arc<str>>() + 8);
        for v in self.headings_by_base.values() {
            total += v.extra_heap_bytes();
        }
        total
    }

    #[inline]
    pub(crate) fn caps(&self) -> (usize, usize, usize, usize) {
        (
            canonical_map_capacity(self.headings_by_base.capacity()),
            canonical_map_capacity(self.assigned_by_key.capacity()),
            canonical_map_capacity(self.owner_by_slug.capacity()),
            canonical_map_capacity(self.base_by_key.capacity()),
        )
    }

    pub(crate) fn restore_caps(&mut self, caps: (usize, usize, usize, usize)) {
        resize_map_capacity_exact(&mut self.headings_by_base, caps.0);
        resize_map_capacity_exact(&mut self.assigned_by_key, caps.1);
        resize_map_capacity_exact(&mut self.owner_by_slug, caps.2);
        resize_map_capacity_exact(&mut self.base_by_key, caps.3);
    }
}

/// One footnote definition occurrence in `FootnoteIndex`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FnDefEntry {
    pub(crate) key: OccKey,
    pub(crate) node_idx: u32,
    pub(crate) raw_label: Arc<str>,
    pub(crate) folded_label: Arc<str>,
    pub(crate) preserved_label: Arc<str>,
    pub(crate) nested_node_indices: Vec<u32>,
}

/// Resolved footnote reference assignment (zero-alloc `Arc<str>` name!).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedFnRef {
    pub(crate) name: Arc<str>,
    pub(crate) ix: u32,
    pub(crate) ref_num: u32,
}

/// Metadata for one referenced footnote definition in first-reference order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveFooterDef {
    pub(crate) key: OccKey,
    pub(crate) node_idx: u32,
    pub(crate) name: Arc<str>,
    pub(crate) ix: u32,
    pub(crate) total_references: u32,
    pub(crate) nested_node_indices: Vec<u32>,
}

/// Cached captured children + rendered `<li>` for one referenced footnote def.
#[derive(Clone)]
pub(crate) struct CachedFooterEntry {
    pub(crate) captured_item: FootnoteItem,
    pub(crate) captured_nested: Vec<Option<FootnoteItem>>,
    pub(crate) start_ix: u32,
    pub(crate) start_written: u32,
    pub(crate) end_ix: u32,
    pub(crate) end_written: u32,
    pub(crate) name: Arc<str>,
    pub(crate) total_references: u32,
    pub(crate) rendered_li: Arc<str>,
    pub(crate) li_utf16_len: u64,
}

/// Result of a single-`<li>` in-place footer update.
pub(crate) struct SingleFooterUpdate {
    pub(crate) byte_offset: u64,
    pub(crate) old_byte_len: u64,
    pub(crate) utf16_offset: u64,
    pub(crate) old_utf16_len: u64,
    pub(crate) new_li: Arc<str>,
}

/// Stack-only snapshot of `FootnoteIndex` container capacities (zero heap
/// allocations on steady-state hot paths).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FooterCaps {
    pub(crate) defs_by_fold: usize,
    pub(crate) ref_assignments_by_page: usize,
    pub(crate) active_footer_defs: usize,
    pub(crate) active_idx_by_key: usize,
    pub(crate) footer_entries: usize,
    pub(crate) footer_li_lens: usize,
    pub(crate) footer_li_utf16_lens: usize,
}

/// Fast branchless UTF-16 code-unit length for footnote `<li>` HTML strings.
///
/// Every footnote `<li>` contains at least one non-ASCII backref arrow (`↩`),
/// so an ASCII-only fast path always misses; counting UTF-8 continuation bytes
/// and 4-byte lead bytes directly avoids UTF-8 decoding and auto-vectorizes.
#[inline]
fn li_utf16_len_u64(s: &str) -> u64 {
    let bytes = s.as_bytes();
    let mut cont = 0usize;
    let mut astral = 0usize;
    for &b in bytes {
        cont += usize::from((b & 0xC0) == 0x80);
        astral += usize::from(b >= 0xF0);
    }
    (bytes.len() - cont + astral) as u64
}

/// Snapshot of cached footer entries captured ONLY during rare cold/lazy-to-eager
/// base-materialization transitions so rollback restores exact pre-edit cache
/// state (clean, dirty surviving entries, deferred state, `active_idx_dirty`,
/// and exact vector/map capacities in either direction).
#[derive(Clone)]
pub(crate) struct FooterCacheSnapshot {
    footer_entries: HashMap<OccKey, CachedFooterEntry>,
    footer_li_lens: Vec<u64>,
    footer_li_utf16_lens: Vec<u64>,
    footer_uniform_utf16_delta: u64,
    footer_non_uniform_count: usize,
    footer_total_bytes: u64,
    footer_total_utf16: u64,
    footer_dirty: bool,
    active_idx_by_key: HashMap<OccKey, usize>,
    active_idx_dirty: bool,
    active_footer_defs: Option<Vec<ActiveFooterDef>>,
    ref_assignments_by_page: Option<HashMap<PageId, Vec<Option<ResolvedFnRef>>>>,
    caps: FooterCaps,
}

fn clone_vec_preserving_capacity<T: Clone>(v: &Vec<T>) -> Vec<T> {
    let mut out = Vec::with_capacity(v.capacity());
    out.extend_from_slice(v);
    debug_assert_eq!(out.capacity(), v.capacity());
    out
}

pub(crate) fn resize_vec_capacity_exact<T>(v: &mut Vec<T>, target_cap: usize) {
    let target = target_cap.max(v.len());
    if v.capacity() != target {
        let mut resized = Vec::with_capacity(target);
        resized.append(v);
        *v = resized;
    }
    debug_assert_eq!(v.capacity(), target);
}

/// Canonical tombstone-free `HashMap` bucket-tier capacity corresponding to
/// `cap` (matches `HashMap::with_capacity(cap).capacity()` in `hashbrown` so
/// `heap_bytes()` and rollback capacity restoration are invariant to random
/// tombstone placement after `.remove()`/`.retain()`).
#[inline]
pub(crate) fn canonical_map_capacity(cap: usize) -> usize {
    if cap == 0 {
        return 0;
    }
    if cap < 4 {
        return 3;
    }
    if cap < 8 {
        return 7;
    }
    let buckets = (cap.saturating_mul(8) / 7).next_power_of_two();
    (buckets / 8) * 7
}

pub(crate) fn clone_map_preserving_capacity<K: Eq + std::hash::Hash + Clone, V: Clone>(
    m: &HashMap<K, V>,
) -> HashMap<K, V> {
    let target_cap = canonical_map_capacity(m.capacity());
    if target_cap == 0 {
        return HashMap::new();
    }
    if !m.is_empty() {
        let mut cloned = m.clone();
        resize_map_capacity_exact(&mut cloned, target_cap);
        return cloned;
    }
    let mut out = HashMap::with_capacity(target_cap);
    if out.capacity() > target_cap {
        out.shrink_to(target_cap);
    }
    out
}

pub(crate) fn resize_map_capacity_exact<K: Eq + std::hash::Hash, V>(
    m: &mut HashMap<K, V>,
    target_cap: usize,
) {
    let target = canonical_map_capacity(target_cap.max(m.len()));
    let cur = canonical_map_capacity(m.capacity());
    if cur == target {
        return;
    }
    if target == 0 {
        *m = HashMap::new();
        return;
    }
    if cur > target {
        m.shrink_to(target);
    } else {
        m.reserve(target - m.len());
        if canonical_map_capacity(m.capacity()) > target {
            m.shrink_to(target);
        }
    }
    debug_assert_eq!(canonical_map_capacity(m.capacity()), target);
}

/// Outcome of `FootnoteIndex::reconcile`.
pub(crate) struct FootnoteReconcileResult {
    /// Pages outside the edit window whose footnote ref resolution or orphan
    /// status changed, paired with their exact leaf index in strictly ascending
    /// document order.
    pub(crate) dirty_body_pages: Vec<(usize, PageId)>,
    /// Pre-coalesced dirty block ranges for `dirty_body_pages` (computed during the
    /// same walk without extra B-tree lookups!).
    pub(crate) dirty_block_ranges: Vec<Range<usize>>,
    /// Whether any footnote footer entry changed.
    pub(crate) footer_changed: bool,
    /// When ONLY a single entry `idx` in `active_footer_defs` was evicted
    /// (e.g. `fn_body` edit!), holds `Some(idx)` so eager mode can splice just
    /// that 1 `<li>` without rebuilding the entire footer!
    pub(crate) single_evicted_active_idx: Option<usize>,
    /// When lazy mode deferred full numbering scan: `Some(true)` if any
    /// `fn_defs` changed (stale from leaf 0), `Some(false)` if only `fn_refs`
    /// changed (stale from `win_new_start`)!
    pub(crate) deferred_lazy_defs_changed: Option<bool>,
}

/// Bucket of top-level footnote definitions sharing one folded label, plus
/// inline generation-stamped numbering state (`seen_gen`, `ix`, `refs`) so
/// `recompute_numbering_in_place` allocates ZERO temporary `winners` HashMaps!
#[derive(Clone, Debug)]
pub(crate) struct FnBucket {
    pub(crate) entries: OneOrMany<FnDefEntry>,
    pub(crate) seen_gen: u64,
    pub(crate) ix: u32,
    pub(crate) refs: u32,
}

impl FnBucket {
    #[inline]
    fn new(entry: FnDefEntry) -> Self {
        Self {
            entries: OneOrMany::One(entry),
            seen_gen: 0,
            ix: 0,
            refs: 0,
        }
    }
}

/// Global footnote index + cross-index `FooterCache`.
#[derive(Default)]
pub(crate) struct FootnoteIndex {
    /// Folded label -> bucket of all top-level definitions sorted in
    /// `OrderTree::cmp_occ` order so `entries.last()` is ALWAYS the
    /// last-definition winner and `entries[..len-1]` are orphans.
    pub(crate) defs_by_fold: HashMap<Arc<str>, FnBucket>,
    /// Per-page resolved footnote ref assignments indexed by `local_ordinal`
    /// (1 HashMap lookup per page instead of per ref!).
    pub(crate) ref_assignments_by_page: HashMap<PageId, Vec<Option<ResolvedFnRef>>>,
    /// Active (referenced) winning definitions in first-reference `ix` order.
    pub(crate) active_footer_defs: Vec<ActiveFooterDef>,
    /// Map `def_key -> index in active_footer_defs` for O(1) lookup on `fn_body`!
    pub(crate) active_idx_by_key: HashMap<OccKey, usize>,
    /// Whether `active_idx_by_key` needs syncing from `active_footer_defs`
    /// (deferred during lazy `fn_label` edits!).
    pub(crate) active_idx_dirty: bool,
    /// Monotonic generation counter for zero-alloc numbering passes.
    pub(crate) num_gen: u64,
    /// Reusable ordered folded-label scratch buffer for numbering passes.
    pub(crate) ordered_scratch: Vec<Arc<str>>,
    /// Whether full-document footnote numbering was deferred by a lazy edit
    /// (prefix-resumable on demand via `ensure_numbering_through_leaf`).
    pub(crate) numbering_deferred: bool,
    /// Next leaf index to scan when `!numbering_complete`.
    pub(crate) numbering_resume_leaf: usize,
    /// Next `ix` value for prefix-resumable numbering.
    pub(crate) numbering_next_ix: u32,
    /// Generation tag of the in-progress prefix-resumable numbering scan.
    pub(crate) numbering_gen: u64,
    /// Whether any heading in the document contains a `footnote_reference`
    /// (requires eager numbering so `HeadingIndex` sees resolved/unresolved).
    pub(crate) has_heading_with_fn_ref: bool,
    /// Number of overwritten orphan definitions currently in the document.
    pub(crate) orphan_count: usize,
    /// Per-definition cached captured item and rendered `<li>` HTML.
    pub(crate) footer_entries: HashMap<OccKey, CachedFooterEntry>,
    /// Byte length of each `active_footer_defs[i]`'s `rendered_li` (parallel
    /// to `active_footer_defs` when `!footer_dirty`, enabling O(1)-alloc single
    /// `<li>` footer splices with checked `u64` math!).
    pub(crate) footer_li_lens: Vec<u64>,
    /// Lazy parallel UTF-16 code-unit length of each `active_footer_defs[i]`'s
    /// `rendered_li`. Kept empty (`capacity == 0`) whenever all active `<li>`s
    /// share the same `byte_len - utf16_len == footer_uniform_utf16_delta`
    /// (`footer_non_uniform_count == 0`), so steady-state ASCII footnotes pay
    /// zero extra allocation, snapshot copy, or second prefix-sum scan.
    pub(crate) footer_li_utf16_lens: Vec<u64>,
    /// Shared `byte_len - utf16_len` delta across all active `<li>`s when
    /// `footer_non_uniform_count == 0` (typically `2` for single-backref `↩`
    /// ASCII footnotes).
    pub(crate) footer_uniform_utf16_delta: u64,
    /// Number of active `<li>`s whose `byte_len - utf16_len != footer_uniform_utf16_delta`.
    /// Invariant when `!footer_dirty`: `footer_non_uniform_count == 0` iff
    /// `footer_li_utf16_lens.is_empty()`.
    pub(crate) footer_non_uniform_count: usize,
    /// Total byte length of the materialized footer (including `FOOTER_CLOSER`
    /// when non-empty; 0 when no active footnotes).
    pub(crate) footer_total_bytes: u64,
    /// Total UTF-16 code-unit length of the materialized footer (including
    /// `FOOTER_CLOSER` when non-empty; 0 when no active footnotes).
    pub(crate) footer_total_utf16: u64,
    /// Whether footer entries need materialization before returning full HTML.
    pub(crate) footer_dirty: bool,
}

impl FootnoteIndex {
    #[inline]
    pub(crate) fn has_orphans(&self) -> bool {
        self.orphan_count > 0
    }

    #[inline]
    pub(crate) fn footer_byte_len(&self) -> u64 {
        self.footer_total_bytes
    }

    #[inline]
    pub(crate) fn footer_utf16_len(&self) -> u64 {
        self.footer_total_utf16
    }

    #[inline]
    pub(crate) fn deferred_state(&self) -> (bool, usize, bool, bool) {
        (
            self.numbering_deferred,
            self.numbering_resume_leaf,
            self.footer_dirty,
            self.active_idx_dirty,
        )
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn footer_entries_len(&self) -> usize {
        self.footer_entries.len()
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn ordered_scratch_len(&self) -> usize {
        self.ordered_scratch.len()
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn ref_assignments_contains(&self, pid: PageId) -> bool {
        self.ref_assignments_by_page.contains_key(&pid)
    }

    #[inline]
    pub(crate) fn footer_caps(&self) -> FooterCaps {
        FooterCaps {
            defs_by_fold: canonical_map_capacity(self.defs_by_fold.capacity()),
            ref_assignments_by_page: canonical_map_capacity(
                self.ref_assignments_by_page.capacity(),
            ),
            active_footer_defs: self.active_footer_defs.capacity(),
            active_idx_by_key: canonical_map_capacity(self.active_idx_by_key.capacity()),
            footer_entries: canonical_map_capacity(self.footer_entries.capacity()),
            footer_li_lens: self.footer_li_lens.capacity(),
            footer_li_utf16_lens: self.footer_li_utf16_lens.capacity(),
        }
    }

    pub(crate) fn restore_caps(&mut self, caps: FooterCaps) {
        resize_map_capacity_exact(&mut self.defs_by_fold, caps.defs_by_fold);
        resize_map_capacity_exact(
            &mut self.ref_assignments_by_page,
            caps.ref_assignments_by_page,
        );
        resize_vec_capacity_exact(&mut self.active_footer_defs, caps.active_footer_defs);
        resize_map_capacity_exact(&mut self.active_idx_by_key, caps.active_idx_by_key);
        resize_map_capacity_exact(&mut self.footer_entries, caps.footer_entries);
        resize_vec_capacity_exact(&mut self.footer_li_lens, caps.footer_li_lens);
        resize_vec_capacity_exact(&mut self.footer_li_utf16_lens, caps.footer_li_utf16_lens);
    }

    pub(crate) fn snapshot_footer_cache(&self) -> Option<FooterCacheSnapshot> {
        let caps = self.footer_caps();
        if !self.numbering_deferred
            && self.footer_entries.is_empty()
            && caps.footer_entries == 0
            && self.footer_li_lens.is_empty()
            && caps.footer_li_lens == 0
            && self.footer_li_utf16_lens.is_empty()
            && caps.footer_li_utf16_lens == 0
            && self.active_idx_by_key.is_empty()
            && caps.active_idx_by_key == 0
            && !self.active_idx_dirty
        {
            return None;
        }
        Some(FooterCacheSnapshot {
            footer_entries: clone_map_preserving_capacity(&self.footer_entries),
            footer_li_lens: clone_vec_preserving_capacity(&self.footer_li_lens),
            footer_li_utf16_lens: clone_vec_preserving_capacity(&self.footer_li_utf16_lens),
            footer_uniform_utf16_delta: self.footer_uniform_utf16_delta,
            footer_non_uniform_count: self.footer_non_uniform_count,
            footer_total_bytes: self.footer_total_bytes,
            footer_total_utf16: self.footer_total_utf16,
            footer_dirty: self.footer_dirty,
            active_idx_by_key: clone_map_preserving_capacity(&self.active_idx_by_key),
            active_idx_dirty: self.active_idx_dirty,
            active_footer_defs: self
                .numbering_deferred
                .then(|| clone_vec_preserving_capacity(&self.active_footer_defs)),
            ref_assignments_by_page: self
                .numbering_deferred
                .then(|| clone_map_preserving_capacity(&self.ref_assignments_by_page)),
            caps,
        })
    }

    pub(crate) fn restore_footer_cache(
        &mut self,
        cache: FooterCacheSnapshot,
        restore_capacities: bool,
    ) {
        self.footer_entries = cache.footer_entries;
        self.footer_li_lens = cache.footer_li_lens;
        self.footer_li_utf16_lens = cache.footer_li_utf16_lens;
        self.footer_uniform_utf16_delta = cache.footer_uniform_utf16_delta;
        self.footer_non_uniform_count = cache.footer_non_uniform_count;
        self.footer_total_bytes = cache.footer_total_bytes;
        self.footer_total_utf16 = cache.footer_total_utf16;
        self.footer_dirty = cache.footer_dirty;
        self.active_idx_by_key = cache.active_idx_by_key;
        self.active_idx_dirty = cache.active_idx_dirty;
        if let Some(defs) = cache.active_footer_defs {
            self.active_footer_defs = defs;
        }
        if let Some(refs) = cache.ref_assignments_by_page {
            self.ref_assignments_by_page = refs;
        }
        if restore_capacities {
            self.restore_caps(cache.caps);
        }
    }

    pub(crate) fn restore_deferred_state(
        &mut self,
        tree: &BTreeRoot,
        numbering_deferred: bool,
        numbering_resume_leaf: usize,
        saved_cache: Option<FooterCacheSnapshot>,
    ) {
        if !numbering_deferred {
            return;
        }
        self.numbering_deferred = true;
        self.numbering_resume_leaf = 0;
        self.numbering_next_ix = 0;
        self.footer_dirty = true;
        self.ref_assignments_by_page = HashMap::new();
        self.active_footer_defs = Vec::new();
        self.active_idx_by_key = HashMap::new();
        self.active_idx_dirty = false;
        self.footer_entries = HashMap::new();
        self.footer_li_lens = Vec::new();
        self.footer_li_utf16_lens = Vec::new();
        self.footer_uniform_utf16_delta = 0;
        self.footer_non_uniform_count = 0;
        self.footer_total_bytes = 0;
        self.footer_total_utf16 = 0;
        if numbering_resume_leaf > 0 {
            self.ensure_numbering_through_leaf(tree, numbering_resume_leaf - 1);
        }
        if let Some(cache) = saved_cache {
            self.restore_footer_cache(cache, true);
        }
    }

    /// Finalizes `active_footer_defs` from the accumulated `ordered_scratch`
    /// prefix once all remaining pages have been numbered or deleted.
    fn finalize_deferred_numbering(&mut self, page_count: usize) {
        let cur_gen = self.numbering_gen;
        self.active_footer_defs.clear();
        for fold in &self.ordered_scratch {
            if let Some(bucket) = self.defs_by_fold.get(fold) {
                if bucket.seen_gen == cur_gen {
                    if let Some(w) = bucket.entries.last() {
                        self.active_footer_defs.push(ActiveFooterDef {
                            key: w.key,
                            node_idx: w.node_idx,
                            name: Arc::clone(&w.preserved_label),
                            ix: bucket.ix,
                            total_references: bucket.refs,
                            nested_node_indices: w.nested_node_indices.clone(),
                        });
                    }
                }
            }
        }
        self.ordered_scratch.clear();
        self.active_idx_dirty = true;
        self.numbering_deferred = false;
        self.numbering_resume_leaf = page_count;
        self.footer_dirty = true;
    }

    /// Maintains `numbering_resume_leaf` whenever ANY edit changes page counts
    /// or touches leaves before/at the partially-resumed deferred numbering
    /// cursor (preventing both double-counting on preceding splits/merges AND
    /// stranded deferred state when the unrendered tail is deleted).
    #[inline]
    pub(crate) fn adjust_deferred_cursor(
        &mut self,
        start_leaf: usize,
        old_len: usize,
        new_len: usize,
        new_page_count: usize,
    ) {
        if !self.numbering_deferred {
            return;
        }
        if new_page_count == 0 {
            self.active_footer_defs.clear();
            self.active_idx_by_key.clear();
            self.active_idx_dirty = false;
            self.ordered_scratch.clear();
            self.numbering_deferred = false;
            self.numbering_resume_leaf = 0;
            self.footer_dirty = true;
            return;
        }
        if self.numbering_resume_leaf == 0 {
            return;
        }
        let old_end = start_leaf + old_len;
        if old_end <= self.numbering_resume_leaf {
            self.numbering_resume_leaf = self.numbering_resume_leaf - old_len + new_len;
        } else if start_leaf < self.numbering_resume_leaf {
            self.numbering_resume_leaf = 0;
            self.ordered_scratch.clear();
            return;
        }
        // If deleting the unrendered tail caused `numbering_resume_leaf`
        // to reach or exceed `new_page_count`, finalize `active_footer_defs`
        // immediately so the footer is never stranded/dropped!
        if self.numbering_resume_leaf >= new_page_count {
            self.finalize_deferred_numbering(new_page_count);
        }
    }

    /// Rebuilds ONLY `defs_by_fold` and `orphan_count` in one linear document-order
    /// pass over `tree` (used when footnote bucket work exceeds `K_INDEX_CAP`).
    fn rebuild_defs_from_tree(&mut self, tree: &BTreeRoot) {
        self.defs_by_fold.clear();
        self.orphan_count = 0;
        let mut total_fn_defs = 0usize;
        tree.for_each_leaf(&mut |p| total_fn_defs += p.summary.fn_defs.len());
        self.defs_by_fold.reserve(total_fn_defs);
        tree.for_each_leaf(&mut |page| {
            let pid = page.id;
            for d in page.summary.fn_defs.iter() {
                let entry = FnDefEntry {
                    key: (pid, d.local_ordinal),
                    node_idx: d.node_idx,
                    raw_label: Arc::clone(&d.raw_label),
                    folded_label: Arc::clone(&d.folded_label),
                    preserved_label: Arc::clone(&d.preserved_label),
                    nested_node_indices: d.nested_node_indices.clone(),
                };
                match self.defs_by_fold.entry(Arc::clone(&d.folded_label)) {
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(FnBucket::new(entry));
                    }
                    std::collections::hash_map::Entry::Occupied(mut e) => {
                        e.get_mut().entries.push(entry);
                        self.orphan_count += 1;
                    }
                }
            }
        });
    }

    fn ensure_active_idx_map(&mut self) {
        if !self.active_idx_dirty {
            return;
        }
        self.active_idx_by_key.clear();
        self.active_idx_by_key
            .reserve(self.active_footer_defs.len());
        for (idx, active) in self.active_footer_defs.iter().enumerate() {
            self.active_idx_by_key.insert(active.key, idx);
        }
        self.active_idx_dirty = false;
    }

    /// Rebuilds the entire footnote index linearly from `tree` in document order.
    pub(crate) fn rebuild_from_tree(&mut self, tree: &BTreeRoot) {
        self.defs_by_fold.clear();
        self.ref_assignments_by_page.clear();
        self.active_footer_defs.clear();
        self.active_idx_by_key.clear();
        self.active_idx_dirty = false;
        self.numbering_deferred = false;
        self.numbering_resume_leaf = 0;
        self.numbering_next_ix = 0;
        self.has_heading_with_fn_ref = false;
        self.footer_entries.clear();
        self.footer_li_lens.clear();
        self.footer_li_utf16_lens.clear();
        self.footer_uniform_utf16_delta = 0;
        self.footer_non_uniform_count = 0;
        self.footer_total_bytes = 0;
        self.footer_total_utf16 = 0;
        self.footer_dirty = true;
        self.orphan_count = 0;

        let mut total_fn_defs = 0usize;
        tree.for_each_leaf(&mut |p| total_fn_defs += p.summary.fn_defs.len());
        self.defs_by_fold.reserve(total_fn_defs);
        self.ref_assignments_by_page.reserve(tree.page_count());

        tree.for_each_leaf(&mut |page| {
            let pid = page.id;
            if page.summary.headings.iter().any(|h| h.has_fn_ref) {
                self.has_heading_with_fn_ref = true;
            }
            for d in &page.summary.fn_defs {
                let entry = FnDefEntry {
                    key: (pid, d.local_ordinal),
                    node_idx: d.node_idx,
                    raw_label: Arc::clone(&d.raw_label),
                    folded_label: Arc::clone(&d.folded_label),
                    preserved_label: Arc::clone(&d.preserved_label),
                    nested_node_indices: d.nested_node_indices.clone(),
                };
                match self.defs_by_fold.entry(Arc::clone(&d.folded_label)) {
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(FnBucket::new(entry));
                    }
                    std::collections::hash_map::Entry::Occupied(mut e) => {
                        e.get_mut().entries.push(entry);
                    }
                }
            }
        });

        let mut dummy_dirty_pages = Vec::new();
        let mut dummy_dirty_ranges = Vec::new();
        self.recompute_numbering_in_place(
            tree,
            &HashSet::new(),
            &mut dummy_dirty_pages,
            &mut dummy_dirty_ranges,
        );
    }

    /// Prefix-resumable footnote numbering: computes exact `ref_assignments_by_page`
    /// ONLY through `target_leaf` (`O(target_leaf)` instead of scanning all 560
    /// pages on `fn_label_lazy_viewport`!).
    pub(crate) fn ensure_numbering_through_leaf(&mut self, tree: &BTreeRoot, target_leaf: usize) {
        if !self.numbering_deferred {
            return;
        }
        let page_count = tree.page_count();
        if page_count == 0 {
            self.active_footer_defs.clear();
            self.active_idx_by_key.clear();
            self.active_idx_dirty = false;
            self.ordered_scratch.clear();
            self.numbering_deferred = false;
            self.numbering_resume_leaf = 0;
            self.footer_dirty = true;
            return;
        }
        if self.numbering_resume_leaf >= page_count {
            self.finalize_deferred_numbering(page_count);
            return;
        }
        if self.numbering_resume_leaf > target_leaf {
            return;
        }
        let end_leaf = (target_leaf + 1).min(page_count);
        if self.numbering_resume_leaf == 0 {
            self.num_gen = self.num_gen.wrapping_add(1);
            if self.num_gen == 0 {
                for b in self.defs_by_fold.values_mut() {
                    b.seen_gen = 0;
                }
                self.num_gen = 1;
            }
            self.numbering_gen = self.num_gen;
            self.numbering_next_ix = 0;
            self.ordered_scratch.clear();
        }
        let cur_gen = self.numbering_gen;
        let mut next_ix = self.numbering_next_ix;

        for leaf_idx in self.numbering_resume_leaf..end_leaf {
            let Some((page, _, _, _, _, _)) = tree.get_leaf_with_offsets(leaf_idx) else {
                break;
            };
            let pid = page.id;
            let page_refs = &page.summary.fn_refs;
            if page_refs.is_empty() {
                continue;
            }
            let entry_vec = self
                .ref_assignments_by_page
                .entry(pid)
                .or_insert_with(|| Vec::with_capacity(page_refs.len()));
            let mut page_changed = entry_vec.len() != page_refs.len();
            if entry_vec.len() != page_refs.len() {
                entry_vec.resize(page_refs.len(), None);
                resize_vec_capacity_exact(entry_vec, page_refs.len());
            }
            for (i, r) in page_refs.iter().enumerate() {
                if let Some(bucket) = self.defs_by_fold.get_mut(r.folded_label.as_ref()) {
                    if let Some(winner) = bucket.entries.last() {
                        let (ix, ref_num) = if bucket.seen_gen != cur_gen {
                            bucket.seen_gen = cur_gen;
                            next_ix += 1;
                            bucket.ix = next_ix;
                            bucket.refs = 1;
                            self.ordered_scratch.push(Arc::clone(&winner.folded_label));
                            (next_ix, 1)
                        } else {
                            bucket.refs += 1;
                            (bucket.ix, bucket.refs)
                        };
                        match &mut entry_vec[i] {
                            Some(prev) => {
                                if prev.ix != ix || prev.ref_num != ref_num {
                                    prev.ix = ix;
                                    prev.ref_num = ref_num;
                                    page_changed = true;
                                }
                                if prev.name.as_ref() != winner.preserved_label.as_ref() {
                                    prev.name = Arc::clone(&winner.preserved_label);
                                    page_changed = true;
                                }
                            }
                            slot @ None => {
                                *slot = Some(ResolvedFnRef {
                                    name: Arc::clone(&winner.preserved_label),
                                    ix,
                                    ref_num,
                                });
                                page_changed = true;
                            }
                        }
                        continue;
                    }
                }
                if entry_vec[i].is_some() {
                    entry_vec[i] = None;
                    page_changed = true;
                }
            }
            if page_changed && !page.summary.fn_defs.is_empty() && !self.footer_entries.is_empty() {
                for d in &page.summary.fn_defs {
                    self.footer_entries.remove(&(pid, d.local_ordinal));
                }
            }
        }

        self.numbering_next_ix = next_ix;
        self.numbering_resume_leaf = end_leaf;

        if end_leaf >= page_count {
            self.finalize_deferred_numbering(page_count);
        }
    }

    /// Completes any deferred lazy footnote numbering scan through EOF.
    pub(crate) fn ensure_numbering_complete(&mut self, tree: &BTreeRoot) {
        if !self.numbering_deferred {
            return;
        }
        let n = tree.page_count();
        self.ensure_numbering_through_leaf(tree, n.saturating_sub(1));
    }

    /// Recomputes footnote numbering across `tree` in ONE pass with ZERO
    /// temporary `winners` HashMap allocations and in-place `ix`/`ref_num`
    /// updates (zero redundant `Arc::clone` when label spelling is unchanged!).
    fn recompute_numbering_in_place(
        &mut self,
        tree: &BTreeRoot,
        exclude_ids: &HashSet<PageId>,
        dirty_pages: &mut Vec<(usize, PageId)>,
        dirty_ranges: &mut Vec<Range<usize>>,
    ) -> bool {
        self.orphan_count = self
            .defs_by_fold
            .values()
            .map(|b| b.entries.len().saturating_sub(1))
            .sum();

        self.num_gen = self.num_gen.wrapping_add(1);
        if self.num_gen == 0 {
            for b in self.defs_by_fold.values_mut() {
                b.seen_gen = 0;
            }
            self.num_gen = 1;
        }
        let cur_gen = self.num_gen;

        let mut next_ix = 0u32;
        let mut ordered_folds = std::mem::take(&mut self.ordered_scratch);
        ordered_folds.clear();
        let mut cur_block = 0usize;
        let mut leaf_idx = 0usize;

        tree.for_each_leaf(&mut |page| {
            let pid = page.id;
            let page_blocks = page.top_blocks as usize;
            let page_refs = &page.summary.fn_refs;
            if !page_refs.is_empty() {
                let entry_vec = self
                    .ref_assignments_by_page
                    .entry(pid)
                    .or_insert_with(|| Vec::with_capacity(page_refs.len()));
                let mut page_changed = entry_vec.len() != page_refs.len();
                if entry_vec.len() != page_refs.len() {
                    entry_vec.resize(page_refs.len(), None);
                    resize_vec_capacity_exact(entry_vec, page_refs.len());
                }
                for (i, r) in page_refs.iter().enumerate() {
                    if let Some(bucket) = self.defs_by_fold.get_mut(r.folded_label.as_ref()) {
                        if let Some(winner) = bucket.entries.last() {
                            let (ix, ref_num) = if bucket.seen_gen != cur_gen {
                                bucket.seen_gen = cur_gen;
                                next_ix += 1;
                                bucket.ix = next_ix;
                                bucket.refs = 1;
                                ordered_folds.push(Arc::clone(&winner.folded_label));
                                (next_ix, 1)
                            } else {
                                bucket.refs += 1;
                                (bucket.ix, bucket.refs)
                            };
                            match &mut entry_vec[i] {
                                Some(prev) => {
                                    if prev.ix != ix || prev.ref_num != ref_num {
                                        prev.ix = ix;
                                        prev.ref_num = ref_num;
                                        page_changed = true;
                                    }
                                    if prev.name.as_ref() != winner.preserved_label.as_ref() {
                                        prev.name = Arc::clone(&winner.preserved_label);
                                        page_changed = true;
                                    }
                                }
                                slot @ None => {
                                    *slot = Some(ResolvedFnRef {
                                        name: Arc::clone(&winner.preserved_label),
                                        ix,
                                        ref_num,
                                    });
                                    page_changed = true;
                                }
                            }
                            continue;
                        }
                    }
                    if entry_vec[i].is_some() {
                        entry_vec[i] = None;
                        page_changed = true;
                    }
                }
                if page_changed && !exclude_ids.contains(&pid) {
                    dirty_pages.push((leaf_idx, pid));
                    if page_blocks > 0 {
                        let r_start = cur_block;
                        let r_end = cur_block + page_blocks;
                        if let Some(last) = dirty_ranges.last_mut() {
                            if r_start <= last.end {
                                last.end = last.end.max(r_end);
                            } else {
                                dirty_ranges.push(r_start..r_end);
                            }
                        } else {
                            dirty_ranges.push(r_start..r_end);
                        }
                    }
                }
            }
            cur_block += page_blocks;
            leaf_idx += 1;
        });

        // Compare & update `active_footer_defs` in place; defer `active_idx_by_key`
        // rebuild via `active_idx_dirty = true` so lazy edits skip 2.9k HashMap inserts!
        let mut active_changed = ordered_folds.len() != self.active_footer_defs.len();
        if !active_changed {
            for (i, fold) in ordered_folds.iter().enumerate() {
                let bucket = &self.defs_by_fold[fold];
                let w = bucket.entries.last().unwrap();
                let prev = &self.active_footer_defs[i];
                if prev.key != w.key
                    || prev.node_idx != w.node_idx
                    || prev.ix != bucket.ix
                    || prev.total_references != bucket.refs
                    || prev.name.as_ref() != w.preserved_label.as_ref()
                    || prev.nested_node_indices != w.nested_node_indices
                {
                    active_changed = true;
                    break;
                }
            }
        }

        if active_changed {
            self.active_footer_defs.clear();
            for fold in ordered_folds.iter() {
                if let Some(bucket) = self.defs_by_fold.get(fold) {
                    if bucket.seen_gen == cur_gen {
                        if let Some(w) = bucket.entries.last() {
                            self.active_footer_defs.push(ActiveFooterDef {
                                key: w.key,
                                node_idx: w.node_idx,
                                name: Arc::clone(&w.preserved_label),
                                ix: bucket.ix,
                                total_references: bucket.refs,
                                nested_node_indices: w.nested_node_indices.clone(),
                            });
                        }
                    }
                }
            }
            self.active_idx_dirty = true;
        }
        ordered_folds.clear();
        self.ordered_scratch = ordered_folds;
        self.numbering_deferred = false;
        self.numbering_resume_leaf = tree.page_count();
        active_changed
    }

    /// Reconciles footnotes after `removed_pages` -> `added_pages`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reconcile(
        &mut self,
        removed_pages: &[Arc<BlockPage>],
        added_pages: &[Arc<BlockPage>],
        ref_invalidated_ids: &HashSet<PageId>,
        changed_link_labels: &[Arc<str>],
        eager: bool,
        order: &OrderTree,
        tree: &BTreeRoot,
        budget: &mut IndexWorkBudget,
    ) -> FootnoteReconcileResult {
        if added_pages
            .iter()
            .any(|p| p.summary.headings.iter().any(|h| h.has_fn_ref))
        {
            self.has_heading_with_fn_ref = true;
        }
        let had_orphans = self.has_orphans();
        let any_old_defs = removed_pages.iter().any(|p| !p.summary.fn_defs.is_empty());
        let any_new_defs = added_pages.iter().any(|p| !p.summary.fn_defs.is_empty());
        let any_old_refs = removed_pages.iter().any(|p| !p.summary.fn_refs.is_empty());
        let any_new_refs = added_pages.iter().any(|p| !p.summary.fn_refs.is_empty());

        // Fast path 1: NO footnote defs or refs touched.
        // (`adjust_deferred_cursor` was already called before `reconcile` so
        // `numbering_resume_leaf` reflects any preceding page splits/merges!)
        if !any_old_defs && !any_new_defs && !any_old_refs && !any_new_refs {
            return FootnoteReconcileResult {
                dirty_body_pages: Vec::new(),
                dirty_block_ranges: Vec::new(),
                footer_changed: false,
                single_evicted_active_idx: None,
                deferred_lazy_defs_changed: None,
            };
        }

        // Fast path 2: Same number of pages AND exact same footnote def/ref labels & structure,
        // fully gated under shared `budget`.
        if !self.numbering_deferred && removed_pages.len() == added_pages.len() {
            let mut sig_unchanged = true;
            let mut fast_budget_ok = true;
            for (old_p, new_p) in removed_pages.iter().zip(added_pages.iter()) {
                let cmp_units = old_p.summary.fn_defs.len().max(new_p.summary.fn_defs.len())
                    + old_p.summary.fn_refs.len().max(new_p.summary.fn_refs.len());
                if cmp_units > 0 && !budget.charge(cmp_units) {
                    fast_budget_ok = false;
                    sig_unchanged = false;
                    break;
                }
                if !same_fn_def_sig(&old_p.summary.fn_defs, &new_p.summary.fn_defs)
                    || !same_fn_ref_sig(&old_p.summary.fn_refs, &new_p.summary.fn_refs)
                {
                    sig_unchanged = false;
                    break;
                }
                for (od, nd) in old_p
                    .summary
                    .fn_defs
                    .iter()
                    .zip(new_p.summary.fn_defs.iter())
                {
                    if old_p.id != new_p.id || od.node_idx != nd.node_idx {
                        let blen = self
                            .defs_by_fold
                            .get(&od.folded_label)
                            .map_or(1, |b| b.entries.len());
                        if !budget.charge(blen) {
                            fast_budget_ok = false;
                            sig_unchanged = false;
                            break;
                        }
                    }
                }
                if !fast_budget_ok {
                    break;
                }
            }
            if sig_unchanged && fast_budget_ok && self.active_idx_dirty {
                // Charge rebuilding `active_idx_by_key` against shared `budget`
                // before mutating.
                if !budget.charge(self.active_footer_defs.len()) {
                    fast_budget_ok = false;
                    sig_unchanged = false;
                }
            }
            if sig_unchanged && fast_budget_ok {
                self.ensure_active_idx_map();
                let mut evicted_count = 0usize;
                let mut single_active_idx: Option<usize> = None;

                for (old_p, new_p) in removed_pages.iter().zip(added_pages.iter()) {
                    let old_id = old_p.id;
                    let new_id = new_p.id;
                    let page_link_touched = ref_invalidated_ids.contains(&old_id)
                        || (!changed_link_labels.is_empty()
                            && changed_link_labels.iter().any(|lbl| {
                                old_p
                                    .summary
                                    .candidate_ref_labels
                                    .binary_search(lbl)
                                    .is_ok()
                                    || new_p
                                        .summary
                                        .candidate_ref_labels
                                        .binary_search(lbl)
                                        .is_ok()
                            }));

                    if !old_p.summary.fn_defs.is_empty() {
                        for (od, nd) in old_p
                            .summary
                            .fn_defs
                            .iter()
                            .zip(new_p.summary.fn_defs.iter())
                        {
                            let old_key = (old_id, od.local_ordinal);
                            let new_key = (new_id, nd.local_ordinal);

                            // Re-key FnDefEntry in defs_by_fold.
                            if old_key != new_key || od.node_idx != nd.node_idx {
                                if let Some(bucket) = self.defs_by_fold.get_mut(&od.folded_label) {
                                    if let Some(entry) = bucket
                                        .entries
                                        .as_slice_mut()
                                        .iter_mut()
                                        .find(|e| e.key == old_key)
                                    {
                                        entry.key = new_key;
                                        entry.node_idx = nd.node_idx;
                                        entry.nested_node_indices = nd.nested_node_indices.clone();
                                    }
                                }
                            }

                            // Re-key ActiveFooterDef via O(1) active_idx_by_key lookup!
                            let active_idx_opt = if old_key == new_key {
                                self.active_idx_by_key.get(&old_key).copied()
                            } else if let Some(idx) = self.active_idx_by_key.remove(&old_key) {
                                self.active_idx_by_key.insert(new_key, idx);
                                Some(idx)
                            } else {
                                None
                            };
                            if let Some(aidx) = active_idx_opt {
                                let active = &mut self.active_footer_defs[aidx];
                                active.key = new_key;
                                active.node_idx = nd.node_idx;
                                active.nested_node_indices = nd.nested_node_indices.clone();

                                // Check whether THIS footnote definition's own bytes
                                // (or any link reference on its page) actually changed!
                                let bytes_same = !page_link_touched
                                    && od.content_span.slice(&old_p.src)
                                        == nd.content_span.slice(&new_p.src);
                                if bytes_same {
                                    // ZERO footer work: simply re-key cached entry!
                                    if old_key != new_key {
                                        if let Some(cached) = self.footer_entries.remove(&old_key) {
                                            self.footer_entries.insert(new_key, cached);
                                        }
                                    }
                                } else {
                                    // This specific footnote def's body changed!
                                    self.footer_entries.remove(&old_key);
                                    evicted_count += 1;
                                    single_active_idx =
                                        if evicted_count == 1 { Some(aidx) } else { None };
                                }
                            } else if old_key != new_key {
                                self.footer_entries.remove(&old_key);
                            }
                        }
                    }

                    // Re-key ref_assignments_by_page in O(1)!
                    if old_id != new_id && !old_p.summary.fn_refs.is_empty() {
                        if let Some(assigns) = self.ref_assignments_by_page.remove(&old_id) {
                            self.ref_assignments_by_page.insert(new_id, assigns);
                        }
                    }
                }

                let footer_changed = evicted_count > 0;
                if footer_changed {
                    self.footer_dirty = true;
                }
                return FootnoteReconcileResult {
                    dirty_body_pages: Vec::new(),
                    dirty_block_ranges: Vec::new(),
                    footer_changed,
                    single_evicted_active_idx: single_active_idx,
                    deferred_lazy_defs_changed: None,
                };
            }
        }

        // General path: charge `defs_same` comparison AND removed-page eviction
        // loops against the ONE shared `budget` before mutating,
        // falling back to linear rebuild on overflow, and track every evicted
        // cached footer entry.
        let mut fn_cap_exceeded = false;
        let mut defs_same = removed_pages.len() == added_pages.len();
        if defs_same {
            for (o, n) in removed_pages.iter().zip(added_pages.iter()) {
                let cmp_units = o.summary.fn_defs.len().max(n.summary.fn_defs.len());
                if cmp_units > 0 && !budget.charge(cmp_units) {
                    defs_same = false;
                    fn_cap_exceeded = true;
                    break;
                }
                if !same_fn_def_sig(&o.summary.fn_defs, &n.summary.fn_defs) {
                    defs_same = false;
                    break;
                }
            }
        }
        let removed_ids: HashSet<PageId> = removed_pages.iter().map(|p| p.id).collect();
        let added_ids: HashSet<PageId> = added_pages.iter().map(|p| p.id).collect();
        // Pages in `added_pages` that STILL have at least one footnote ref.
        // Any reparsed page whose new `fn_refs` is empty (including same-`PageId`
        // remote link invalidation!) MUST drop its obsolete `ref_assignments_by_page`
        // entry so stale vectors are never retained.
        let added_with_refs: HashSet<PageId> = added_pages
            .iter()
            .filter(|p| !p.summary.fn_refs.is_empty())
            .map(|p| p.id)
            .collect();

        let mut evicted_cached_footer = false;

        if !fn_cap_exceeded {
            'evict_loop: for p in removed_pages {
                if !budget.charge(1 + p.summary.fn_defs.len()) {
                    fn_cap_exceeded = true;
                    break 'evict_loop;
                }
                for d in &p.summary.fn_defs {
                    if self
                        .footer_entries
                        .remove(&(p.id, d.local_ordinal))
                        .is_some()
                    {
                        evicted_cached_footer = true;
                    }
                }
                if !added_with_refs.contains(&p.id) {
                    self.ref_assignments_by_page.remove(&p.id);
                }
            }
        }

        if !fn_cap_exceeded {
            'fn_rem: for p in removed_pages {
                for d in &p.summary.fn_defs {
                    if !budget.charge(1) {
                        fn_cap_exceeded = true;
                        break 'fn_rem;
                    }
                    if let Some(bucket) = self.defs_by_fold.get_mut(&d.folded_label) {
                        if !budget.charge(bucket.entries.len()) {
                            fn_cap_exceeded = true;
                            break 'fn_rem;
                        }
                        let before_orph = bucket.entries.len().saturating_sub(1);
                        let empty = bucket.entries.retain(|e| !removed_ids.contains(&e.key.0));
                        let after_orph = if empty {
                            0
                        } else {
                            bucket.entries.len().saturating_sub(1)
                        };
                        self.orphan_count = self.orphan_count - before_orph + after_orph;
                        if empty {
                            self.defs_by_fold.remove(&d.folded_label);
                        }
                    }
                }
            }
        }

        if !fn_cap_exceeded {
            'fn_add: for p in added_pages {
                for d in &p.summary.fn_defs {
                    if !budget.charge(1) {
                        fn_cap_exceeded = true;
                        break 'fn_add;
                    }
                    let entry = FnDefEntry {
                        key: (p.id, d.local_ordinal),
                        node_idx: d.node_idx,
                        raw_label: Arc::clone(&d.raw_label),
                        folded_label: Arc::clone(&d.folded_label),
                        preserved_label: Arc::clone(&d.preserved_label),
                        nested_node_indices: d.nested_node_indices.clone(),
                    };
                    match self.defs_by_fold.entry(Arc::clone(&d.folded_label)) {
                        std::collections::hash_map::Entry::Vacant(e) => {
                            e.insert(FnBucket::new(entry));
                        }
                        std::collections::hash_map::Entry::Occupied(mut e) => {
                            let bucket = e.get_mut();
                            if !budget.charge(bucket.entries.len()) {
                                fn_cap_exceeded = true;
                                break 'fn_add;
                            }
                            let before_orph = bucket.entries.len().saturating_sub(1);
                            let pos = bucket
                                .entries
                                .as_slice()
                                .binary_search_by(|existing| order.cmp_occ(existing.key, entry.key))
                                .unwrap_or_else(|idx| idx);
                            bucket.entries.insert(pos, entry);
                            let after_orph = bucket.entries.len().saturating_sub(1);
                            self.orphan_count = self.orphan_count - before_orph + after_orph;
                        }
                    }
                }
            }
        }

        if fn_cap_exceeded {
            self.rebuild_defs_from_tree(tree);
            // Retain surviving pages' cached ref assignments (dropping any
            // reparsed page that lost all footnote refs, even when same-`PageId`
            // remote link invalidation kept its ID) and untouched footer
            // entries in one linear pass!
            self.ref_assignments_by_page
                .retain(|pid, _| !removed_ids.contains(pid) || added_with_refs.contains(pid));
            let before_fe = self.footer_entries.len();
            self.footer_entries
                .retain(|k, _| !removed_ids.contains(&k.0));
            if self.footer_entries.len() != before_fe {
                evicted_cached_footer = true;
                self.footer_li_lens.clear();
                self.footer_li_utf16_lens.clear();
                self.footer_uniform_utf16_delta = 0;
                self.footer_non_uniform_count = 0;
                self.footer_total_bytes = 0;
                self.footer_total_utf16 = 0;
                self.footer_dirty = true;
            }
        }

        // Lazy fast path (`fn_label_lazy_viewport`!): defer full-document
        // numbering scan until `render_block_range` (prefix-only!) or `html()`!
        if !eager && !self.has_heading_with_fn_ref && !had_orphans && !self.has_orphans() {
            self.numbering_deferred = true;
            self.numbering_resume_leaf = 0;
            self.ordered_scratch.clear();
            self.footer_dirty = true;
            return FootnoteReconcileResult {
                dirty_body_pages: Vec::new(),
                dirty_block_ranges: Vec::new(),
                footer_changed: true,
                single_evicted_active_idx: None,
                deferred_lazy_defs_changed: Some(!defs_same),
            };
        }

        let mut dirty_body_pages = Vec::new();
        let mut dirty_block_ranges = Vec::new();
        let active_changed = self.recompute_numbering_in_place(
            tree,
            &added_ids,
            &mut dirty_body_pages,
            &mut dirty_block_ranges,
        );

        // Any surviving page whose footnote ref numbering shifted may ALSO hold
        // a footnote definition containing a footnote reference — evict its
        // cached footer entry so the embedded reference HTML updates cleanly!
        let mut evicted_shifted_def = false;
        if !dirty_body_pages.is_empty() && !self.footer_entries.is_empty() {
            let dirty_set: HashSet<PageId> = dirty_body_pages.iter().map(|&(_, pid)| pid).collect();
            let before = self.footer_entries.len();
            self.footer_entries.retain(|k, _| !dirty_set.contains(&k.0));
            evicted_shifted_def = self.footer_entries.len() != before;
        }

        // If orphan status changed, collect pages + exact leaf indices directly
        // in document order via one linear leaf walk (zero comparison sort and
        // zero O(K log N) leaf_index_of climbs).
        if had_orphans || self.has_orphans() {
            let mut merged: Vec<(usize, PageId)> = Vec::with_capacity(dirty_body_pages.len());
            let mut cursor = 0usize;
            let mut leaf_idx = 0usize;
            tree.for_each_leaf(&mut |page| {
                let pid = page.id;
                let in_dirty =
                    if cursor < dirty_body_pages.len() && dirty_body_pages[cursor].1 == pid {
                        cursor += 1;
                        true
                    } else {
                        false
                    };
                if in_dirty || (!page.summary.fn_defs.is_empty() && !added_ids.contains(&pid)) {
                    merged.push((leaf_idx, pid));
                }
                leaf_idx += 1;
            });
            dirty_body_pages = merged;
            dirty_block_ranges.clear();
        }

        // Invariant: any active definition missing a cached entry (e.g. an
        // indirectly reparsed same-`PageId` def whose body changed) MUST mark
        // the footer dirty and emit a footer patch!
        let mut missing_active_count = 0usize;
        let mut single_missing_idx = None;
        if !active_changed && !self.footer_dirty {
            for (idx, active) in self.active_footer_defs.iter().enumerate() {
                if !self.footer_entries.contains_key(&active.key) {
                    missing_active_count += 1;
                    single_missing_idx = if missing_active_count == 1 {
                        Some(idx)
                    } else {
                        None
                    };
                }
            }
        }
        let footer_changed = active_changed
            || evicted_cached_footer
            || evicted_shifted_def
            || missing_active_count > 0
            || had_orphans != self.has_orphans();
        if footer_changed {
            self.footer_dirty = true;
        }
        let single_evicted_active_idx = if !active_changed
            && !evicted_shifted_def
            && had_orphans == self.has_orphans()
            && missing_active_count == 1
        {
            single_missing_idx
        } else {
            None
        };
        FootnoteReconcileResult {
            dirty_body_pages,
            dirty_block_ranges,
            footer_changed,
            single_evicted_active_idx,
            deferred_lazy_defs_changed: None,
        }
    }

    /// Evicts cached footer entries for pages whose embedded heading slugs
    /// changed after heading reconciliation. Returns `(footer_changed, single_active_idx)`.
    pub(crate) fn evict_footer_for_pages(&mut self, pages: &[PageId]) -> (bool, Option<usize>) {
        if pages.is_empty() {
            return (false, None);
        }
        let page_set: HashSet<PageId> = pages.iter().copied().collect();
        let mut evicted_count = 0usize;
        let mut single_idx = None;
        for (idx, active) in self.active_footer_defs.iter().enumerate() {
            if page_set.contains(&active.key.0) {
                self.footer_entries.remove(&active.key);
                evicted_count += 1;
                single_idx = if evicted_count == 1 { Some(idx) } else { None };
            }
        }
        if evicted_count > 0 {
            self.footer_dirty = true;
            (true, single_idx)
        } else {
            (false, None)
        }
    }

    /// Returns `(node_idx, Option<(name, ix, ref_num)>)` for all footnote
    /// references on `page` (1 HashMap lookup per page!).
    pub(crate) fn ref_overrides_for_page<'a>(&'a self, page: &BlockPage) -> Vec<FnRefOverride<'a>> {
        if page.summary.fn_refs.is_empty() {
            return Vec::new();
        }
        let assigns = self.ref_assignments_by_page.get(&page.id);
        page.summary
            .fn_refs
            .iter()
            .map(|r| {
                let assigned = assigns
                    .and_then(|v| v.get(r.local_ordinal as usize))
                    .and_then(Option::as_ref)
                    .map(|res| (res.name.as_ref(), res.ix, res.ref_num));
                (r.node_idx, assigned)
            })
            .collect()
    }

    pub(crate) fn push_broken_ref_problems(
        &self,
        page: &BlockPage,
        page_byte_start: usize,
        out: &mut Vec<Problem>,
    ) {
        if page.summary.fn_refs.is_empty() {
            return;
        }
        for r in &page.summary.fn_refs {
            if !self.defs_by_fold.contains_key(r.folded_label.as_ref()) {
                out.push(Problem::new(
                    format!("{BROKEN_REF_PREFIX}'[^{}]'", r.raw_label),
                    r.parent_span.to_span(page_byte_start),
                ));
            }
        }
    }

    /// Captures and renders ONE single `active_footer_defs[active_idx]` entry
    /// in place (for `fn_body` edits!), returning `Some(SingleFooterUpdate)`
    /// with both UTF-8 byte and UTF-16 code-unit offsets/lengths if
    /// `(end_ix, end_written)` did not shift any subsequent footer entry!
    /// Returns `None` if a full footer pass is required instead.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_update_single_footer_entry(
        &mut self,
        active_idx: usize,
        options: &Options,
        fn_id_prefix: &str,
        heading_ext_idx: Option<usize>,
        heading_id_prefix: &str,
        headings: &HeadingIndex,
        order: &OrderTree,
        tree: &BTreeRoot,
        scratch: &mut FragmentScratch,
        build_scratch: &mut PageBuildScratch,
    ) -> Result<Option<SingleFooterUpdate>, super::EditError> {
        if self.footer_li_lens.len() != self.active_footer_defs.len()
            || (self.footer_non_uniform_count == 0 && !self.footer_li_utf16_lens.is_empty())
            || (self.footer_non_uniform_count > 0
                && self.footer_li_utf16_lens.len() != self.active_footer_defs.len())
            || active_idx >= self.active_footer_defs.len()
        {
            return Ok(None);
        }
        // Determine `(start_ix, start_written)` from the immediately preceding entry
        // (or `(0, 0)` for index 0) and the expected `(expected_end_ix, expected_end_written)`
        // from the immediately following entry (if any).
        let (start_ix, start_written) = if active_idx == 0 {
            (0, 0)
        } else {
            let prev_key = self.active_footer_defs[active_idx - 1].key;
            let Some(prev) = self.footer_entries.get(&prev_key) else {
                return Ok(None);
            };
            (prev.end_ix, prev.end_written)
        };
        let next_expected = if active_idx + 1 < self.active_footer_defs.len() {
            let next_key = self.active_footer_defs[active_idx + 1].key;
            let Some(next) = self.footer_entries.get(&next_key) else {
                return Ok(None);
            };
            Some((next.start_ix, next.start_written))
        } else {
            None
        };

        let def = &self.active_footer_defs[active_idx];
        let Some(leaf_idx) = order.leaf_index_of(def.key.0) else {
            return Ok(None);
        };
        let Some((page, _, _, _, _, _)) = tree.get_leaf_with_offsets(leaf_idx) else {
            return Ok(None);
        };
        let Some((mut item, captured_nested)) = self.capture_one_def(
            page,
            def,
            options,
            fn_id_prefix,
            heading_ext_idx,
            heading_id_prefix,
            headings,
            scratch,
            build_scratch,
        ) else {
            return Ok(None);
        };
        item.name = def.name.to_string();
        item.total_references = i64::from(def.total_references);

        let mut li = String::new();
        let (end_ix, end_written) = render_footnote_item_with_ix(
            fn_id_prefix,
            start_ix,
            start_written,
            &item,
            &captured_nested,
            &mut li,
        );

        // If nested footnotes changed `end_ix`/`end_written`, subsequent entries
        // shifted and we need a full footer pass.
        if let Some((exp_ix, exp_written)) = next_expected {
            if end_ix != exp_ix || end_written != exp_written {
                return Ok(None);
            }
        }

        let new_li: Arc<str> = Arc::from(li);
        let new_li_len = new_li.len() as u64;
        let new_li_utf16_len = li_utf16_len_u64(&new_li);
        let old_li_len = self.footer_li_lens[active_idx];
        // `footer_total_bytes` already bounds the sum of all `footer_li_lens`,
        // so `wrapping_add` cannot overflow and auto-vectorizes cleanly.
        let li_offset: u64 = self.footer_li_lens[..active_idx]
            .iter()
            .copied()
            .fold(0u64, u64::wrapping_add);
        debug_assert!(li_offset <= self.footer_total_bytes);
        let uniform_d = self.footer_uniform_utf16_delta;
        let (old_li_utf16_len, li_utf16_offset) = if self.footer_li_utf16_lens.is_empty() {
            let old_u16 = old_li_len
                .checked_sub(uniform_d)
                .ok_or(super::EditError::HtmlLengthOverflow)?;
            let prefix_delta = (active_idx as u64)
                .checked_mul(uniform_d)
                .ok_or(super::EditError::HtmlLengthOverflow)?;
            let u16_off = li_offset
                .checked_sub(prefix_delta)
                .ok_or(super::EditError::HtmlLengthOverflow)?;
            (old_u16, u16_off)
        } else {
            let old_u16 = self.footer_li_utf16_lens[active_idx];
            let u16_off: u64 = self.footer_li_utf16_lens[..active_idx]
                .iter()
                .copied()
                .fold(0u64, u64::wrapping_add);
            debug_assert!(u16_off <= self.footer_total_utf16);
            (old_u16, u16_off)
        };
        let new_total = self
            .footer_total_bytes
            .checked_sub(old_li_len)
            .and_then(|v| v.checked_add(new_li_len))
            .ok_or(super::EditError::HtmlLengthOverflow)?;
        let new_total_utf16 = self
            .footer_total_utf16
            .checked_sub(old_li_utf16_len)
            .and_then(|v| v.checked_add(new_li_utf16_len))
            .ok_or(super::EditError::HtmlLengthOverflow)?;
        let old_delta = old_li_len - old_li_utf16_len;
        let new_delta = new_li_len - new_li_utf16_len;
        if self.footer_li_utf16_lens.is_empty() {
            if new_delta != uniform_d {
                let mut u16_lens = Vec::with_capacity(self.footer_li_lens.len());
                for &b in &self.footer_li_lens {
                    u16_lens.push(b - uniform_d);
                }
                u16_lens[active_idx] = new_li_utf16_len;
                self.footer_li_utf16_lens = u16_lens;
                self.footer_non_uniform_count = 1;
            }
        } else {
            match (old_delta != uniform_d, new_delta != uniform_d) {
                (false, true) => self.footer_non_uniform_count += 1,
                (true, false) => self.footer_non_uniform_count -= 1,
                _ => {}
            }
            if self.footer_non_uniform_count == 0 {
                self.footer_li_utf16_lens = Vec::new();
            } else {
                self.footer_li_utf16_lens[active_idx] = new_li_utf16_len;
            }
        }
        self.footer_li_lens[active_idx] = new_li_len;
        self.footer_total_bytes = new_total;
        self.footer_total_utf16 = new_total_utf16;
        self.footer_entries.insert(
            def.key,
            CachedFooterEntry {
                captured_item: item,
                captured_nested,
                start_ix,
                start_written,
                end_ix,
                end_written,
                name: Arc::clone(&def.name),
                total_references: def.total_references,
                rendered_li: Arc::clone(&new_li),
                li_utf16_len: new_li_utf16_len,
            },
        );
        self.footer_dirty = false;
        Ok(Some(SingleFooterUpdate {
            byte_offset: li_offset,
            old_byte_len: old_li_len,
            utf16_offset: li_utf16_offset,
            old_utf16_len: old_li_utf16_len,
            new_li,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn capture_one_def(
        &self,
        page: &BlockPage,
        def: &ActiveFooterDef,
        options: &Options,
        fn_id_prefix: &str,
        heading_ext_idx: Option<usize>,
        heading_id_prefix: &str,
        headings: &HeadingIndex,
        scratch: &mut FragmentScratch,
        build_scratch: &mut PageBuildScratch,
    ) -> Option<(FootnoteItem, Vec<Option<FootnoteItem>>)> {
        let ref_overrides = Self::build_ref_overrides_for_page(page, &self.ref_assignments_by_page);
        let heading_overrides = headings.slugs_by_node_for_page(page);
        Self::capture_one_def_with_overrides(
            page,
            def,
            &ref_overrides,
            &heading_overrides,
            options,
            fn_id_prefix,
            heading_ext_idx,
            heading_id_prefix,
            scratch,
            build_scratch,
        )
    }

    fn build_ref_overrides_for_page<'a>(
        page: &BlockPage,
        ref_assignments_by_page: &'a HashMap<PageId, Vec<Option<ResolvedFnRef>>>,
    ) -> Vec<FnRefOverride<'a>> {
        if page.summary.fn_refs.is_empty() {
            return Vec::new();
        }
        let assigns = ref_assignments_by_page.get(&page.id);
        page.summary
            .fn_refs
            .iter()
            .map(|r| {
                let assigned = assigns
                    .and_then(|v| v.get(r.local_ordinal as usize))
                    .and_then(Option::as_ref)
                    .map(|res| (res.name.as_ref(), res.ix, res.ref_num));
                (r.node_idx, assigned)
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn capture_one_def_with_overrides(
        page: &BlockPage,
        def: &ActiveFooterDef,
        ref_overrides: &[FnRefOverride<'_>],
        heading_overrides: &[(u32, &str)],
        options: &Options,
        fn_id_prefix: &str,
        heading_ext_idx: Option<usize>,
        heading_id_prefix: &str,
        scratch: &mut FragmentScratch,
        build_scratch: &mut PageBuildScratch,
    ) -> Option<(FootnoteItem, Vec<Option<FootnoteItem>>)> {
        let mut def_overrides: Vec<(u32, &str, i64, Option<u32>, bool)> =
            Vec::with_capacity(1 + def.nested_node_indices.len());
        def_overrides.push((
            def.node_idx,
            def.name.as_ref(),
            i64::from(def.total_references),
            Some(def.ix),
            false,
        ));
        for &nested_node in &def.nested_node_indices {
            let mut lbl = "";
            match &page.arena.nodes[nested_node as usize].kind {
                super::page::PageNodeKind::FootnoteDef(t) => {
                    lbl = t.as_str(&page.src);
                }
                super::page::PageNodeKind::Extension(ext_idx) => {
                    let ext = &page.arena.ext_nodes[*ext_idx as usize];
                    if let Some((_, zmark_core::extension::AttrValue::Str(s))) =
                        ext.attrs.iter().find(|(k, _)| k == "label")
                    {
                        lbl = s.as_str();
                    }
                }
                _ => {}
            }
            def_overrides.push((nested_node, lbl, 0, None, true));
        }
        let overrides = FootnoteRenderOverrides {
            refs_by_node: ref_overrides,
            defs_by_node: &def_overrides,
            headings_by_node: heading_overrides,
        };
        let arena = scratch.take_arena();
        let mini_doc = page.arena.materialize_for_render(
            &page.src,
            arena,
            heading_ext_idx,
            heading_id_prefix,
            &overrides,
            Some(def.node_idx as usize),
            &mut build_scratch.mat_stack,
        );
        let (captured_item, captured_nested) =
            capture_footnote_def_item(options, fn_id_prefix, &mini_doc);
        scratch.keep_arena(mini_doc.arena);
        captured_item.map(|item| (item, captured_nested))
    }

    /// Ensures every entry in `active_footer_defs` has an up-to-date cached
    /// `rendered_li`, updates `footer_li_lens` and `footer_total_bytes`, and
    /// optionally appends the full footer HTML into `out_opt`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ensure_footer_materialized(
        &mut self,
        options: &Options,
        fn_id_prefix: &str,
        heading_ext_idx: Option<usize>,
        heading_id_prefix: &str,
        headings: &HeadingIndex,
        order: &OrderTree,
        tree: &BTreeRoot,
        scratch: &mut FragmentScratch,
        build_scratch: &mut PageBuildScratch,
        mut out_opt: Option<&mut String>,
    ) -> Result<(), super::EditError> {
        if self.active_footer_defs.is_empty() {
            self.footer_entries = HashMap::new();
            self.footer_li_lens = Vec::new();
            self.footer_li_utf16_lens = Vec::new();
            self.active_idx_by_key = HashMap::new();
            self.active_footer_defs = Vec::new();
            if self.ref_assignments_by_page.is_empty() {
                self.ref_assignments_by_page = HashMap::new();
            }
            self.active_idx_dirty = false;
            self.footer_uniform_utf16_delta = 0;
            self.footer_non_uniform_count = 0;
            self.footer_total_bytes = 0;
            self.footer_total_utf16 = 0;
            self.footer_dirty = false;
            return Ok(());
        }

        let utf16_lens_ready = if self.footer_non_uniform_count == 0 {
            self.footer_li_utf16_lens.is_empty()
        } else {
            self.footer_li_utf16_lens.len() == self.active_footer_defs.len()
        };
        if !self.footer_dirty
            && self.footer_li_lens.len() == self.active_footer_defs.len()
            && utf16_lens_ready
        {
            debug_assert!(
                self.active_footer_defs
                    .iter()
                    .all(|a| self.footer_entries.contains_key(&a.key))
            );
            if let Some(out) = out_opt {
                self.append_cached_footer_into(out)?;
            }
            return Ok(());
        }

        // Keep `active_idx_by_key` warm whenever full footer materialization
        // runs so steady-state `fn_body` edits stay O(1) under `IndexWorkBudget`.
        self.ensure_active_idx_map();

        // Mark dirty before mutating `footer_li_*` so an unwind or early error
        // mid-loop never leaves partially populated lengths marked clean.
        self.footer_dirty = true;
        let len = self.active_footer_defs.len();
        self.footer_li_lens.clear();
        self.footer_li_lens.reserve_exact(len);
        self.footer_li_utf16_lens.clear();
        let mut uniform_delta: Option<u64> = None;
        let mut non_uniform_count = 0usize;
        let mut total_bytes = 0u64;
        let mut total_utf16 = 0u64;
        let mut cur_ix = 0u32;
        let mut cur_written = 0u32;

        #[inline]
        fn push_li_lens(
            byte_lens: &mut Vec<u64>,
            utf16_lens: &mut Vec<u64>,
            uniform_delta: &mut Option<u64>,
            non_uniform_count: &mut usize,
            total_expected: usize,
            byte_len: u64,
            utf16_len: u64,
        ) {
            let delta = byte_len - utf16_len;
            let expected_d = match *uniform_delta {
                Some(d) => d,
                None => {
                    *uniform_delta = Some(delta);
                    delta
                }
            };
            if delta != expected_d {
                *non_uniform_count += 1;
                if utf16_lens.is_empty() {
                    if utf16_lens.capacity() < total_expected {
                        utf16_lens.reserve_exact(total_expected - utf16_lens.len());
                    }
                    for &b in byte_lens.iter() {
                        utf16_lens.push(b - expected_d);
                    }
                }
                byte_lens.push(byte_len);
                utf16_lens.push(utf16_len);
            } else if !utf16_lens.is_empty() {
                byte_lens.push(byte_len);
                utf16_lens.push(utf16_len);
            } else {
                byte_lens.push(byte_len);
            }
        }

        // Reuse per-page ref & heading override vectors across all active
        // definition captures on the same page (`O(R + H + D log(R + H))`
        // instead of `O(D(R + H))` on a single container with many defs!).
        type PageOverrides<'a> = (Vec<FnRefOverride<'a>>, Vec<(u32, &'a str)>);
        let ref_assignments = &self.ref_assignments_by_page;
        let mut page_overrides_cache: HashMap<PageId, PageOverrides<'_>> = HashMap::new();

        for i in 0..len {
            let def_key = self.active_footer_defs[i].key;
            let def_total_refs = self.active_footer_defs[i].total_references;
            let need_capture = !self.footer_entries.contains_key(&def_key);

            if need_capture {
                if let Some(leaf_idx) = order.leaf_index_of(def_key.0) {
                    if let Some((page, _, _, _, _, _)) = tree.get_leaf_with_offsets(leaf_idx) {
                        let (ref_ov, head_ov) =
                            page_overrides_cache.entry(def_key.0).or_insert_with(|| {
                                (
                                    Self::build_ref_overrides_for_page(page, ref_assignments),
                                    headings.slugs_by_node_for_page(page),
                                )
                            });
                        let captured = Self::capture_one_def_with_overrides(
                            page,
                            &self.active_footer_defs[i],
                            ref_ov,
                            head_ov,
                            options,
                            fn_id_prefix,
                            heading_ext_idx,
                            heading_id_prefix,
                            scratch,
                            build_scratch,
                        );
                        if let Some((mut item, captured_nested)) = captured {
                            let def_name = Arc::clone(&self.active_footer_defs[i].name);
                            item.name = def_name.to_string();
                            item.total_references = i64::from(def_total_refs);
                            let mut li = String::new();
                            let (end_ix, end_written) = render_footnote_item_with_ix(
                                fn_id_prefix,
                                cur_ix,
                                cur_written,
                                &item,
                                &captured_nested,
                                &mut li,
                            );
                            let li_arc: Arc<str> = Arc::from(li);
                            if let Some(out) = out_opt.as_deref_mut() {
                                out.push_str(&li_arc);
                            }
                            let li_len = li_arc.len() as u64;
                            let li_utf16_len = li_utf16_len_u64(&li_arc);
                            push_li_lens(
                                &mut self.footer_li_lens,
                                &mut self.footer_li_utf16_lens,
                                &mut uniform_delta,
                                &mut non_uniform_count,
                                len,
                                li_len,
                                li_utf16_len,
                            );
                            total_bytes = total_bytes
                                .checked_add(li_len)
                                .ok_or(super::EditError::HtmlLengthOverflow)?;
                            total_utf16 = total_utf16
                                .checked_add(li_utf16_len)
                                .ok_or(super::EditError::HtmlLengthOverflow)?;
                            self.footer_entries.insert(
                                def_key,
                                CachedFooterEntry {
                                    captured_item: item,
                                    captured_nested,
                                    start_ix: cur_ix,
                                    start_written: cur_written,
                                    end_ix,
                                    end_written,
                                    name: def_name,
                                    total_references: def_total_refs,
                                    rendered_li: li_arc,
                                    li_utf16_len,
                                },
                            );
                            cur_ix = end_ix;
                            cur_written = end_written;
                            continue;
                        }
                    }
                }
            }

            let def_name = Arc::clone(&self.active_footer_defs[i].name);
            if let Some(entry) = self.footer_entries.get_mut(&def_key) {
                if entry.start_ix == cur_ix
                    && entry.start_written == cur_written
                    && entry.total_references == def_total_refs
                    && entry.name == def_name
                {
                    if let Some(out) = out_opt.as_deref_mut() {
                        out.push_str(&entry.rendered_li);
                    }
                    let li_len = entry.rendered_li.len() as u64;
                    let li_utf16_len = entry.li_utf16_len;
                    push_li_lens(
                        &mut self.footer_li_lens,
                        &mut self.footer_li_utf16_lens,
                        &mut uniform_delta,
                        &mut non_uniform_count,
                        len,
                        li_len,
                        li_utf16_len,
                    );
                    total_bytes = total_bytes
                        .checked_add(li_len)
                        .ok_or(super::EditError::HtmlLengthOverflow)?;
                    total_utf16 = total_utf16
                        .checked_add(li_utf16_len)
                        .ok_or(super::EditError::HtmlLengthOverflow)?;
                    cur_ix = entry.end_ix;
                    cur_written = entry.end_written;
                } else {
                    entry.captured_item.name = def_name.to_string();
                    entry.captured_item.total_references = i64::from(def_total_refs);
                    let mut li = String::new();
                    let (end_ix, end_written) = render_footnote_item_with_ix(
                        fn_id_prefix,
                        cur_ix,
                        cur_written,
                        &entry.captured_item,
                        &entry.captured_nested,
                        &mut li,
                    );
                    entry.start_ix = cur_ix;
                    entry.start_written = cur_written;
                    entry.end_ix = end_ix;
                    entry.end_written = end_written;
                    entry.name = def_name;
                    entry.total_references = def_total_refs;
                    entry.rendered_li = Arc::from(li);
                    entry.li_utf16_len = li_utf16_len_u64(&entry.rendered_li);
                    if let Some(out) = out_opt.as_deref_mut() {
                        out.push_str(&entry.rendered_li);
                    }
                    let li_len = entry.rendered_li.len() as u64;
                    let li_utf16_len = entry.li_utf16_len;
                    push_li_lens(
                        &mut self.footer_li_lens,
                        &mut self.footer_li_utf16_lens,
                        &mut uniform_delta,
                        &mut non_uniform_count,
                        len,
                        li_len,
                        li_utf16_len,
                    );
                    total_bytes = total_bytes
                        .checked_add(li_len)
                        .ok_or(super::EditError::HtmlLengthOverflow)?;
                    total_utf16 = total_utf16
                        .checked_add(li_utf16_len)
                        .ok_or(super::EditError::HtmlLengthOverflow)?;
                    cur_ix = end_ix;
                    cur_written = end_written;
                }
            }
        }
        // Canonical post-loop pruning ensures clean `footer_entries`
        // ALWAYS matches `active_footer_defs` exactly (never retaining stale
        // inactive entries or `HashMap` tombstones after active-set shrinks).
        if self.footer_entries.len() > self.active_footer_defs.len() {
            let mut kept = HashMap::with_capacity(self.active_footer_defs.len());
            for active in &self.active_footer_defs {
                if let Some(entry) = self.footer_entries.remove(&active.key) {
                    kept.insert(active.key, entry);
                }
            }
            self.footer_entries = kept;
        }
        if cur_ix > 0 {
            if let Some(out) = out_opt {
                out.push_str(FOOTER_CLOSER);
            }
            debug_assert!(FOOTER_CLOSER.is_ascii());
            total_bytes = total_bytes
                .checked_add(FOOTER_CLOSER.len() as u64)
                .ok_or(super::EditError::HtmlLengthOverflow)?;
            total_utf16 = total_utf16
                .checked_add(FOOTER_CLOSER.len() as u64)
                .ok_or(super::EditError::HtmlLengthOverflow)?;
        }
        if self.footer_li_utf16_lens.is_empty() && self.footer_li_utf16_lens.capacity() > 0 {
            self.footer_li_utf16_lens = Vec::new();
        }
        self.footer_uniform_utf16_delta = uniform_delta.unwrap_or(0);
        self.footer_non_uniform_count = non_uniform_count;
        self.footer_total_bytes = total_bytes;
        self.footer_total_utf16 = total_utf16;
        self.footer_dirty = false;
        Ok(())
    }

    /// Appends the already-materialized footer `<li>`s + closing tags into `out`,
    /// failing closed with [`EditError::HtmlLengthOverflow`] if the footer size
    /// cannot fit in `usize`.
    pub(crate) fn append_cached_footer_into(
        &self,
        out: &mut String,
    ) -> Result<(), super::EditError> {
        if self.active_footer_defs.is_empty() || self.footer_total_bytes == 0 {
            return Ok(());
        }
        let cap = usize::try_from(self.footer_total_bytes)
            .map_err(|_| super::EditError::HtmlLengthOverflow)?;
        out.reserve(cap);
        for active in &self.active_footer_defs {
            if let Some(entry) = self.footer_entries.get(&active.key) {
                out.push_str(&entry.rendered_li);
            }
        }
        out.push_str(FOOTER_CLOSER);
        Ok(())
    }

    pub(crate) fn maybe_shrink(&mut self) {
        self.ensure_active_idx_map();
        if self.defs_by_fold.len() * 4 < self.defs_by_fold.capacity()
            && self.defs_by_fold.capacity() > 64
        {
            self.defs_by_fold.shrink_to_fit();
        }
        if self.ref_assignments_by_page.len() * 4 < self.ref_assignments_by_page.capacity()
            && self.ref_assignments_by_page.capacity() > 64
        {
            self.ref_assignments_by_page.shrink_to_fit();
        }
        if self.active_footer_defs.len() * 4 < self.active_footer_defs.capacity()
            && self.active_footer_defs.capacity() > 64
        {
            self.active_footer_defs.shrink_to_fit();
        }
        if self.active_idx_by_key.len() * 4 < self.active_idx_by_key.capacity()
            && self.active_idx_by_key.capacity() > 64
        {
            self.active_idx_by_key.shrink_to_fit();
        }
        // NEVER discard live `ordered_scratch` while deferred numbering
        // is still in progress!
        if !self.numbering_deferred && self.ordered_scratch.capacity() > 64 {
            self.ordered_scratch = Vec::new();
        }
        if self.footer_entries.len() > self.active_idx_by_key.len() {
            self.footer_entries
                .retain(|k, _| self.active_idx_by_key.contains_key(k));
        }
        if self.footer_entries.len() * 4 < self.footer_entries.capacity()
            && self.footer_entries.capacity() > 64
        {
            self.footer_entries.shrink_to_fit();
        }
        if self.footer_li_lens.len() * 4 < self.footer_li_lens.capacity()
            && self.footer_li_lens.capacity() > 64
        {
            self.footer_li_lens.shrink_to_fit();
        }
        if self.footer_li_utf16_lens.is_empty() {
            if self.footer_li_utf16_lens.capacity() > 0 {
                self.footer_li_utf16_lens = Vec::new();
            }
        } else if self.footer_li_utf16_lens.len() * 4 < self.footer_li_utf16_lens.capacity()
            && self.footer_li_utf16_lens.capacity() > 64
        {
            self.footer_li_utf16_lens.shrink_to_fit();
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        let mut total = canonical_map_capacity(self.defs_by_fold.capacity())
            * (std::mem::size_of::<Arc<str>>() + std::mem::size_of::<FnBucket>() + 8)
            + canonical_map_capacity(self.ref_assignments_by_page.capacity())
                * (std::mem::size_of::<PageId>()
                    + std::mem::size_of::<Vec<Option<ResolvedFnRef>>>()
                    + 8)
            + self.active_footer_defs.capacity() * std::mem::size_of::<ActiveFooterDef>()
            + canonical_map_capacity(self.active_idx_by_key.capacity())
                * (std::mem::size_of::<OccKey>() + std::mem::size_of::<usize>() + 8)
            + canonical_map_capacity(self.footer_entries.capacity())
                * (std::mem::size_of::<OccKey>() + std::mem::size_of::<CachedFooterEntry>() + 8)
            + self.footer_li_lens.capacity() * std::mem::size_of::<u64>()
            + self.footer_li_utf16_lens.capacity() * std::mem::size_of::<u64>();
        for b in self.defs_by_fold.values() {
            total += b.entries.extra_heap_bytes();
            for e in b.entries.as_slice() {
                total += e.nested_node_indices.capacity() * std::mem::size_of::<u32>();
            }
        }
        for v in self.ref_assignments_by_page.values() {
            total += v.capacity() * std::mem::size_of::<Option<ResolvedFnRef>>();
        }
        for entry in self.footer_entries.values() {
            total += entry.rendered_li.len();
            for (_, h) in &entry.captured_item.children {
                total += h.len();
            }
        }
        total
    }
}

fn same_fn_def_sig(a: &[LocalFootnoteDef], b: &[LocalFootnoteDef]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.local_ordinal == y.local_ordinal
                && x.folded_label == y.folded_label
                && x.preserved_label == y.preserved_label
                && x.raw_label == y.raw_label
                && x.nested_node_indices.len() == y.nested_node_indices.len()
        })
}

fn same_fn_ref_sig(a: &[LocalFootnoteRef], b: &[LocalFootnoteRef]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.local_ordinal == y.local_ordinal
                && x.folded_label == y.folded_label
                && x.raw_label == y.raw_label
        })
}

/// All mutable global indexes owned by `IncrementalDoc` (NOT cloned on `Snapshot`).
#[derive(Default)]
pub(crate) struct GlobalIndexes {
    pub(crate) order: OrderTree,
    pub(crate) link_defs: LinkDefIndex,
    pub(crate) headings: HeadingIndex,
    pub(crate) footnotes: FootnoteIndex,
}

impl GlobalIndexes {
    /// Rebuilds all global indexes linearly in document order from `tree`.
    /// When `skip_defs_rebuild` is `true`, `link_defs.defs_by_label` was
    /// already populated during cold open and only `refs_by_label` is built!
    pub(crate) fn rebuild_from_tree_ex(
        &mut self,
        tree: &BTreeRoot,
        has_headings: bool,
        has_footnotes: bool,
        skip_defs_rebuild: bool,
    ) {
        let mut order_entries = Vec::with_capacity(tree.page_count());
        tree.for_each_leaf(&mut |p| order_entries.push((p.id, p.src.len() as u32)));
        self.order.rebuild_from_pages(order_entries.into_iter());
        if skip_defs_rebuild {
            self.link_defs.rebuild_refs_from_tree(tree);
        } else {
            self.link_defs.rebuild_from_tree(tree);
        }
        if has_footnotes {
            self.footnotes.rebuild_from_tree(tree);
        } else {
            self.footnotes = FootnoteIndex::default();
        }
        if has_headings {
            let fn_ref = has_footnotes.then_some(&self.footnotes);
            self.headings.rebuild_from_tree(tree, fn_ref);
        } else {
            self.headings = HeadingIndex::default();
        }
    }

    pub(crate) fn rebuild_from_tree(
        &mut self,
        tree: &BTreeRoot,
        has_headings: bool,
        has_footnotes: bool,
    ) {
        self.rebuild_from_tree_ex(tree, has_headings, has_footnotes, false);
    }

    /// Shrinks retained `HashMap`/`Vec`/`OrderTree` capacities after bulk
    /// deletions (Bucket 2 `<= 650 KiB` retention gate).
    pub(crate) fn maybe_shrink(&mut self, tree: &BTreeRoot) {
        let mut order_entries = Vec::with_capacity(tree.page_count());
        tree.for_each_leaf(&mut |p| order_entries.push((p.id, p.src.len() as u32)));
        self.order.maybe_shrink(order_entries.into_iter());
        self.link_defs.maybe_shrink();
        self.headings.maybe_shrink();
        self.footnotes.maybe_shrink();
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.order.heap_bytes()
            + self.link_defs.heap_bytes()
            + self.headings.heap_bytes()
            + self.footnotes.heap_bytes()
    }
}

#[cfg(test)]
mod lazy_utf16_footer_tests {
    use super::super::{EagerEditReport, IncrementalDoc};
    use zmark_core::basic_html::render_with;
    use zmark_core::extension::Options;
    use zmark_core::parser::parse_with;

    fn apply_utf16_splices(base_html: &str, report: &EagerEditReport) -> String {
        let mut u16_buf: Vec<u16> = base_html.encode_utf16().collect();
        if let Some(footer) = &report.footer_patch {
            let rep: Vec<u16> = footer.new_html.encode_utf16().collect();
            u16_buf.splice(footer.old_html_utf16_range.clone(), rep);
        }
        for splice in report.patches.iter().rev() {
            let rep: Vec<u16> = splice.new_html.encode_utf16().collect();
            u16_buf.splice(splice.old_html_utf16_range.clone(), rep);
        }
        String::from_utf16(&u16_buf).expect("valid UTF-16")
    }

    #[test]
    fn lazy_footer_utf16_lens_single_li_transitions() {
        let mut opts = Options::new();
        opts.extension(zmark_ext::footnotes());

        let mut src = String::new();
        for i in 0..32 {
            src.push_str(&format!(
                "Paragraph {i:02} referencing [^f{i:02}].\n\n[^f{i:02}]: ASCII footnote body {i:02}.\n\n"
            ));
        }

        let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        let mut html = doc.html();
        assert_eq!(
            doc.indexes.footnotes.footer_li_utf16_lens.capacity(),
            0,
            "uniform-delta ASCII materialized footer must keep footer_li_utf16_lens at 0 capacity"
        );
        // Every active single-backref ASCII <li> contains one `↩` (3 UTF-8 bytes, 1 UTF-16 unit -> delta 2).
        assert_eq!(doc.indexes.footnotes.footer_uniform_utf16_delta, 2);
        assert_eq!(doc.indexes.footnotes.footer_non_uniform_count, 0);
        assert_eq!(
            doc.indexes.footnotes.footer_total_bytes - doc.indexes.footnotes.footer_total_utf16,
            32 * 2
        );

        // 1. ASCII -> ASCII single-<li> edit: keeps footer_li_utf16_lens at 0 capacity.
        let p5 = doc.source().find("ASCII footnote body 05.").unwrap();
        let rep1 = doc
            .apply_edit_eager(
                p5..p5 + "ASCII footnote body 05.".len(),
                "Updated ASCII body 05!",
            )
            .unwrap();
        assert!(!rep1.fell_back_to_full);
        let fp1 = rep1.footer_patch.as_ref().expect("single-<li> patch");
        assert!(!fp1.new_html.contains("</section>"));
        assert_eq!(
            fp1.old_html_range.start - fp1.old_html_utf16_range.start,
            5 * 2
        );
        assert_eq!(
            (fp1.old_html_range.end - fp1.old_html_range.start)
                - (fp1.old_html_utf16_range.end - fp1.old_html_utf16_range.start),
            2
        );
        assert_eq!(
            doc.indexes.footnotes.footer_li_utf16_lens.capacity(),
            0,
            "ASCII -> ASCII single-<li> edit must keep footer_li_utf16_lens at 0 capacity"
        );
        let u16_1 = apply_utf16_splices(&html, &rep1);
        html = rep1.try_apply_to(&html).unwrap();
        let exp1 = render_with(&parse_with(&doc.source(), &opts), &opts);
        assert_eq!(html, exp1);
        assert_eq!(u16_1, exp1);

        // 2. ASCII -> non-ASCII single-<li> edit (`café 🎉 日本語` inserted into [^f05]):
        //    must emit exact UTF-16 splice on THIS edit, lazily populate
        //    footer_li_utf16_lens, AND emit exact diverged UTF-16 splice on a
        //    subsequent single-<li> edit to a LATER footnote ([^f20])!
        let p5_upd = doc.source().find("Updated ASCII body 05!").unwrap();
        let rep2 = doc
            .apply_edit_eager(
                p5_upd..p5_upd + "Updated ASCII body 05!".len(),
                "Non-ASCII café 🎉 日本語 body 05!",
            )
            .unwrap();
        assert!(!rep2.fell_back_to_full);
        let fp2 = rep2.footer_patch.as_ref().expect("single-<li> patch");
        assert!(!fp2.new_html.contains("</section>"));
        assert_eq!(
            doc.indexes.footnotes.footer_li_utf16_lens.len(),
            32,
            "ASCII -> non-ASCII single-<li> edit must lazily populate footer_li_utf16_lens"
        );
        assert_eq!(doc.indexes.footnotes.footer_non_uniform_count, 1);
        let u16_2 = apply_utf16_splices(&html, &rep2);
        html = rep2.try_apply_to(&html).unwrap();
        let exp2 = render_with(&parse_with(&doc.source(), &opts), &opts);
        assert_eq!(html, exp2);
        assert_eq!(u16_2, exp2);

        // Edit a LATER footnote ([^f20]) to ALSO be non-ASCII (`🚀`): UTF-16
        // offset must reflect [^f05]'s non-ASCII delta, and non_uniform_count becomes 2!
        let p20 = doc.source().find("ASCII footnote body 20.").unwrap();
        let rep3 = doc
            .apply_edit_eager(
                p20..p20 + "ASCII footnote body 20.".len(),
                "Later 🚀 body 20 updated!",
            )
            .unwrap();
        assert!(!rep3.fell_back_to_full);
        let fp3 = rep3.footer_patch.as_ref().expect("single-<li> patch");
        assert!(!fp3.new_html.contains("</section>"));
        assert_eq!(doc.indexes.footnotes.footer_non_uniform_count, 2);
        let u16_3 = apply_utf16_splices(&html, &rep3);
        html = rep3.try_apply_to(&html).unwrap();
        let exp3 = render_with(&parse_with(&doc.source(), &opts), &opts);
        assert_eq!(html, exp3);
        assert_eq!(u16_3, exp3);

        // 3a. Revert [^f05] back to ASCII while [^f20] is still non-ASCII:
        //     non_uniform_count drops 2 -> 1 and footer_li_utf16_lens stays live!
        let p5_nonascii = doc
            .source()
            .find("Non-ASCII café 🎉 日本語 body 05!")
            .unwrap();
        let rep4 = doc
            .apply_edit_eager(
                p5_nonascii..p5_nonascii + "Non-ASCII café 🎉 日本語 body 05!".len(),
                "Back to ASCII body 05.",
            )
            .unwrap();
        assert!(!rep4.fell_back_to_full);
        assert_eq!(doc.indexes.footnotes.footer_non_uniform_count, 1);
        assert_eq!(doc.indexes.footnotes.footer_li_utf16_lens.len(), 32);
        let u16_4 = apply_utf16_splices(&html, &rep4);
        html = rep4.try_apply_to(&html).unwrap();
        let exp4 = render_with(&parse_with(&doc.source(), &opts), &opts);
        assert_eq!(html, exp4);
        assert_eq!(u16_4, exp4);

        // 3b. Revert [^f20] back to ASCII: non_uniform_count hits 0 -> reclaims
        //     footer_li_utf16_lens (capacity == 0) immediately!
        let p20_upd = doc.source().find("Later 🚀 body 20 updated!").unwrap();
        let rep5 = doc
            .apply_edit_eager(
                p20_upd..p20_upd + "Later 🚀 body 20 updated!".len(),
                "Final ASCII body 20.",
            )
            .unwrap();
        assert!(!rep5.fell_back_to_full);
        assert_eq!(doc.indexes.footnotes.footer_non_uniform_count, 0);
        assert_eq!(
            doc.indexes.footnotes.footer_li_utf16_lens.capacity(),
            0,
            "non-ASCII -> uniform-ASCII transition must reclaim footer_li_utf16_lens"
        );
        let u16_5 = apply_utf16_splices(&html, &rep5);
        html = rep5.try_apply_to(&html).unwrap();
        let exp5 = render_with(&parse_with(&doc.source(), &opts), &opts);
        assert_eq!(html, exp5);
        assert_eq!(u16_5, exp5);

        // 4. Verify subsequent edit stays on the 0-cap uniform-delta fast path.
        let p25 = doc.source().find("ASCII footnote body 25.").unwrap();
        let rep6 = doc
            .apply_edit_eager(
                p25..p25 + "ASCII footnote body 25.".len(),
                "Final ASCII body 25.",
            )
            .unwrap();
        assert!(!rep6.fell_back_to_full);
        assert_eq!(doc.indexes.footnotes.footer_li_utf16_lens.capacity(), 0);
        let u16_6 = apply_utf16_splices(&html, &rep6);
        html = rep6.try_apply_to(&html).unwrap();
        let exp6 = render_with(&parse_with(&doc.source(), &opts), &opts);
        assert_eq!(html, exp6);
        assert_eq!(u16_6, exp6);
    }

    #[test]
    fn li_utf16_len_u64_matches_encode_utf16_for_all_utf8_widths() {
        for sample in [
            "",
            "plain ascii <li id=\"fn-1\"><p>hi</p></li>\n",
            "backref ↩ arrow",
            "café naïve résumé",
            "日本語と中文テスト",
            "emoji 🎉 🚀 👨‍👩‍👧‍👦 🏳️‍🌈",
            "<li id=\"fn-1\"><p>café 🎉 日本語 <a href=\"#fnref-1\">↩</a></p></li>\n",
        ] {
            assert_eq!(
                super::li_utf16_len_u64(sample),
                sample.encode_utf16().count() as u64,
                "mismatch for {sample:?}"
            );
        }
    }
}
