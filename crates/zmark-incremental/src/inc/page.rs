//! Unified `BlockPage` representation, compact lifetime-free `PageArena` /
//! `PageText`, CommonMark line-ending utilities, UTF-16 offset conversion,
//! and single-page HTML materialization.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{AttrValue, ExtNode, Name, Options};
use zmark_core::node::{
    CodeBlockData, HeadingData, HtmlBlockData, ItemData, LinkData, LinkRef, LinkRefKind, ListData,
    Node,
};
use zmark_core::parser::{Document, FragmentScratch, render_document_reusing};
use zmark_core::span::Span;

/// Monotonically assigned, never-reused identifier for a [`BlockPage`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct PageId(pub(crate) u64);

/// Byte span relative to a single [`BlockPage`]'s `src`.
/// Invariant: `start <= end <= page.src.len()`, both on UTF-8 char boundaries.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) struct RelSpan {
    pub(crate) start: u32,
    pub(crate) end: u32,
}

impl RelSpan {
    #[inline]
    pub(crate) fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    #[inline]
    pub(crate) fn to_span(self, base: usize) -> Span {
        Span::new(base + self.start as usize, base + self.end as usize)
    }

    #[inline]
    pub(crate) fn slice(self, src: &str) -> &str {
        &src[self.start as usize..self.end as usize]
    }
}

/// One step in `BlockPage::try_render_body_html_direct`'s iterative stack.
pub(crate) enum DirectRenderStep {
    Block(u32, bool),
    Item(u32, bool),
    Inline(u32),
    TableRow(u32, bool),
    TableCell(u32, bool),
    Cr,
    Close(&'static str),
    CloseHeading(u8),
}

/// Reusable scratch buffers for building `PageArena`s and extracting
/// `PageSummary`s without per-page temporary `Vec`/`String` allocations.
#[derive(Default)]
pub(crate) struct PageBuildScratch {
    pub(crate) core_stack: Vec<(NodeId, usize)>,
    pub(crate) ast_stack: Vec<(u32, u32, Option<usize>)>,
    pub(crate) text_stack: Vec<u32>,
    pub(crate) heading_text_buf: String,
    pub(crate) label_buf: String,
    pub(crate) mat_stack: Vec<(u32, NodeId)>,
    pub(crate) direct_steps: Vec<DirectRenderStep>,
    pub(crate) tmp_nodes: Vec<PageNode>,
    pub(crate) tmp_kids: Vec<u32>,
    pub(crate) tmp_links: Vec<PageLink>,
    pub(crate) tmp_code_blocks: Vec<PageCodeBlock>,
    pub(crate) tmp_html_blocks: Vec<PageHtmlBlock>,
    pub(crate) tmp_ext_nodes: Vec<ExtNode>,
    pub(crate) tmp_ext_owners: Vec<(u32, u16)>,
    pub(crate) tmp_attr_lists: Vec<PageAttrEntry>,
    pub(crate) tmp_local_defs: Vec<LocalDef>,
    pub(crate) tmp_headings: Vec<LocalHeading>,
    pub(crate) tmp_fn_defs: Vec<LocalFootnoteDef>,
    pub(crate) tmp_fn_refs: Vec<LocalFootnoteRef>,
    pub(crate) tmp_top_blocks: Vec<NodeId>,
    pub(crate) tmp_def_starts: Vec<usize>,
    pub(crate) tmp_page_ids: Vec<PageId>,
    pub(crate) tmp_replaced: Vec<Arc<BlockPage>>,
    pub(crate) tmp_new_window: Vec<Arc<BlockPage>>,
    pub(crate) tmp_partitions: Vec<(usize, usize, usize, usize)>,
}

impl PageBuildScratch {
    /// Releases any `Arc<BlockPage>` references held in temporary scratch Vecs
    /// unconditionally so deleted pages are never pinned across replay exits.
    #[inline]
    pub(crate) fn clear_owned_pages(&mut self) {
        self.tmp_replaced.clear();
        self.tmp_new_window.clear();
    }

    pub(crate) fn trim_to_normal(&mut self) {
        self.clear_owned_pages();
        if self.core_stack.capacity() > 256 {
            self.core_stack = Vec::new();
        }
        if self.ast_stack.capacity() > 256 {
            self.ast_stack = Vec::new();
        }
        if self.text_stack.capacity() > 256 {
            self.text_stack = Vec::new();
        }
        if self.heading_text_buf.capacity() > 4096 {
            self.heading_text_buf = String::new();
        }
        if self.label_buf.capacity() > 256 {
            self.label_buf = String::new();
        }
        if self.mat_stack.capacity() > 256 {
            self.mat_stack = Vec::new();
        }
        if self.direct_steps.capacity() > 256 {
            self.direct_steps = Vec::new();
        }
        if self.tmp_nodes.capacity() > 512 {
            self.tmp_nodes = Vec::new();
        }
        if self.tmp_kids.capacity() > 512 {
            self.tmp_kids = Vec::new();
        }
        if self.tmp_links.capacity() > 128 {
            self.tmp_links = Vec::new();
        }
        if self.tmp_code_blocks.capacity() > 64 {
            self.tmp_code_blocks = Vec::new();
        }
        if self.tmp_html_blocks.capacity() > 64 {
            self.tmp_html_blocks = Vec::new();
        }
        if self.tmp_ext_nodes.capacity() > 128 {
            self.tmp_ext_nodes = Vec::new();
        }
        if self.tmp_ext_owners.capacity() > 128 {
            self.tmp_ext_owners = Vec::new();
        }
        if self.tmp_attr_lists.capacity() > 128 {
            self.tmp_attr_lists = Vec::new();
        }
        if self.tmp_local_defs.capacity() > 64 {
            self.tmp_local_defs = Vec::new();
        }
        if self.tmp_headings.capacity() > 64 {
            self.tmp_headings = Vec::new();
        }
        if self.tmp_fn_defs.capacity() > 64 {
            self.tmp_fn_defs = Vec::new();
        }
        if self.tmp_fn_refs.capacity() > 64 {
            self.tmp_fn_refs = Vec::new();
        }
        if self.tmp_top_blocks.capacity() > 256 {
            self.tmp_top_blocks = Vec::new();
        }
        if self.tmp_def_starts.capacity() > 64 {
            self.tmp_def_starts = Vec::new();
        }
        if self.tmp_page_ids.capacity() > 64 {
            self.tmp_page_ids = Vec::new();
        }
        if self.tmp_replaced.capacity() > 64 {
            self.tmp_replaced = Vec::new();
        }
        if self.tmp_new_window.capacity() > 64 {
            self.tmp_new_window = Vec::new();
        }
        if self.tmp_partitions.capacity() > 64 {
            self.tmp_partitions = Vec::new();
        }
    }
}

/// Compact lifetime-free string storage for nodes inside a [`BlockPage`].
///
/// `Slice` indexes `this_page.src` directly; any decoded entity, backslash
/// escape, NUL-replaced line, tab-synthesized text, static literal, or
/// cross-page link destination/title MUST use `Owned`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum PageText {
    Slice { start: u32, end: u32 },
    Owned(Box<str>),
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<PageText>() == 16);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::size_of::<PageText>() <= 16);

impl PageText {
    /// Resolves this text against `page_src` with zero allocation.
    #[inline]
    pub(crate) fn as_str<'a>(&'a self, page_src: &'a str) -> &'a str {
        match self {
            PageText::Slice { start, end } => &page_src[*start as usize..*end as usize],
            PageText::Owned(s) => s,
        }
    }

    /// Converts a `Cow<'_, str>` from a core parse of `page_src` into a
    /// [`PageText`]. Only slices strictly inside `page_src` on valid UTF-8
    /// boundaries become `Slice`; everything else becomes `Owned`.
    pub(crate) fn from_cow(cow: Cow<'_, str>, page_src: &str) -> Self {
        match cow {
            Cow::Borrowed(s) => {
                let base = page_src.as_ptr() as usize;
                let ptr = s.as_ptr() as usize;
                if ptr >= base {
                    let start = ptr - base;
                    let end = start.saturating_add(s.len());
                    if end <= page_src.len()
                        && page_src.is_char_boundary(start)
                        && page_src.is_char_boundary(end)
                    {
                        if let (Ok(s32), Ok(e32)) = (u32::try_from(start), u32::try_from(end)) {
                            return PageText::Slice {
                                start: s32,
                                end: e32,
                            };
                        }
                    }
                }
                PageText::Owned(s.into())
            }
            Cow::Owned(s) => PageText::Owned(s.into_boxed_str()),
        }
    }

    /// Heap bytes owned outside `page_src`.
    #[inline]
    pub(crate) fn owned_heap_bytes(&self) -> usize {
        match self {
            PageText::Slice { .. } => 0,
            PageText::Owned(s) => s.len(),
        }
    }
}

/// Lifetime-free code block payload inside a [`PageArena`].
#[derive(Clone, Debug)]
pub(crate) struct PageCodeBlock {
    pub(crate) fenced: bool,
    pub(crate) fence_char: u8,
    pub(crate) info: Option<PageText>,
    pub(crate) literal: PageText,
}

/// Lifetime-free HTML block payload inside a [`PageArena`].
#[derive(Clone, Debug)]
pub(crate) struct PageHtmlBlock {
    pub(crate) kind: u8,
    pub(crate) literal: PageText,
}

/// Lifetime-free link reference provenance inside a [`PageArena`].
#[derive(Clone, Debug)]
pub(crate) struct PageLinkRef {
    pub(crate) label: PageText,
    pub(crate) kind: LinkRefKind,
}

/// Lifetime-free link/image payload inside a [`PageArena`].
#[derive(Clone, Debug)]
pub(crate) struct PageLink {
    pub(crate) url: PageText,
    pub(crate) title: Option<PageText>,
    pub(crate) image: bool,
    pub(crate) reference: Option<PageLinkRef>,
}

/// Lifetime-free mirror of [`zmark_core::node::Node`].
/// Heavy payloads (`Link`, `CodeBlock`, `HtmlBlock`, generic `Extension`) live
/// in flat side arrays on [`PageArena`] indexed by `u32`, while standard
/// `footnote_definition` / `footnote_reference` nodes store their label inline
/// as a zero-alloc [`PageText`] slice into `page.src`!
#[derive(Clone, Debug)]
pub(crate) enum PageNodeKind {
    Document,
    BlockQuote,
    List(ListData),
    Item(ItemData),
    Heading(HeadingData),
    ThematicBreak,
    Paragraph,
    CodeBlock(u32),
    HtmlBlock(u32),
    Text(PageText),
    CodeSpan(PageText),
    InlineHtml(PageText),
    SoftBreak,
    HardBreak,
    Emphasis,
    Strong,
    Link(u32),
    FootnoteDef(PageText),
    FootnoteRef(PageText),
    Strikethrough,
    TableRow(bool),
    TableCell(bool, u8),
    Extension(u32),
}

/// One compact node slot in a [`PageArena`] (sparse extension owners and attrs
/// live in side tables on `PageArena` so common nodes stay ~40 bytes).
#[derive(Clone, Debug)]
pub(crate) struct PageNode {
    pub(crate) kind: PageNodeKind,
    pub(crate) span: RelSpan,
    pub(crate) first_child: u32,
    pub(crate) child_len: u32,
}

/// Sparse attribute list entry stored on [`PageArena`].
pub(crate) type PageAttrEntry = (u32, Box<[(Name, AttrValue)]>);

/// Resolved footnote reference override for one node index:
/// `(node_idx, Option<(preserved_name, ix, ref_num)>)`.
pub(crate) type FnRefOverride<'a> = (u32, Option<(&'a str, u32, u32)>);

/// Compact lifetime-free mini-arena storing the AST of one [`BlockPage`].
#[derive(Clone, Default, Debug)]
pub(crate) struct PageArena {
    /// Node 0 is always `PageNodeKind::Document` when non-empty.
    pub(crate) nodes: Box<[PageNode]>,
    /// Contiguous child index array.
    pub(crate) kids: Box<[u32]>,
    /// Flat link payload table indexed by `PageNodeKind::Link(u32)`.
    pub(crate) links: Box<[PageLink]>,
    /// Flat code-block payload table indexed by `PageNodeKind::CodeBlock(u32)`.
    pub(crate) code_blocks: Box<[PageCodeBlock]>,
    /// Flat HTML-block payload table indexed by `PageNodeKind::HtmlBlock(u32)`.
    pub(crate) html_blocks: Box<[PageHtmlBlock]>,
    /// Flat non-footnote extension node table indexed by `PageNodeKind::Extension(u32)`.
    pub(crate) ext_nodes: Box<[ExtNode]>,
    /// Sparse `(node_idx, ext_owner)` side table (sorted by `node_idx`).
    pub(crate) ext_owners: Box<[(u32, u16)]>,
    /// Sparse `(node_idx, attrs)` side table (sorted by `node_idx`).
    pub(crate) attr_lists: Box<[PageAttrEntry]>,
}

impl PageArena {
    /// Converts a range of top-level blocks from a core `Arena` into a compact
    /// lifetime-free [`PageArena`], staging through `build_scratch` so each
    /// slice allocates ONCE with exact size (zero Vec doubling, zero slack).
    pub(crate) fn from_core_blocks(
        core: &Arena<'_>,
        top_blocks: &[NodeId],
        src_base: usize,
        page_src: &str,
        build_scratch: &mut PageBuildScratch,
    ) -> Self {
        if top_blocks.is_empty() {
            return Self::default();
        }
        build_scratch.tmp_nodes.clear();
        build_scratch.tmp_kids.clear();
        build_scratch.tmp_links.clear();
        build_scratch.tmp_code_blocks.clear();
        build_scratch.tmp_html_blocks.clear();
        build_scratch.tmp_ext_nodes.clear();
        build_scratch.tmp_ext_owners.clear();
        build_scratch.tmp_attr_lists.clear();
        build_scratch.core_stack.clear();

        build_scratch.tmp_nodes.push(PageNode {
            kind: PageNodeKind::Document,
            span: RelSpan::new(0, page_src.len() as u32),
            first_child: 0,
            child_len: top_blocks.len() as u32,
        });
        let root_kids_start = build_scratch.tmp_kids.len();
        build_scratch
            .tmp_kids
            .resize(root_kids_start + top_blocks.len(), 0);

        // Allocate all nodes in STRICT DFS pre-order (`0, 1, 2, ..., N-1`) so:
        // 1. Every subtree occupies a contiguous integer interval `[u, u+size)`,
        // 2. `extract_page_ast_summary` produces strictly ascending `node_idx`
        //    vectors (`fn_defs`, `fn_refs`, `headings`) for O(log N) subtree start
        //    and amortized O(1) monotonic DFS cursors in `materialize_children`,
        // 3. `ext_owners`/`attr_lists` stay strictly sorted by `node_idx`, and
        // 4. All DFS walks stream forward sequentially through `nodes`.
        for (slot, &core_id) in top_blocks.iter().enumerate().rev() {
            build_scratch
                .core_stack
                .push((core_id, root_kids_start + slot));
        }
        while let Some((core_id, kid_slot)) = build_scratch.core_stack.pop() {
            let page_idx = push_core_node(build_scratch, core, core_id, src_base, page_src);
            build_scratch.tmp_kids[kid_slot] = page_idx as u32;
            let core_kids = core.children(core_id);
            if core_kids.is_empty() {
                continue;
            }
            let start = build_scratch.tmp_kids.len();
            build_scratch.tmp_kids.resize(start + core_kids.len(), 0);
            build_scratch.tmp_nodes[page_idx].first_child = start as u32;
            build_scratch.tmp_nodes[page_idx].child_len = core_kids.len() as u32;
            for (i, &child_core) in core_kids.iter().enumerate().rev() {
                build_scratch.core_stack.push((child_core, start + i));
            }
        }
        Self {
            nodes: build_scratch.tmp_nodes.drain(..).collect(),
            kids: build_scratch.tmp_kids.drain(..).collect(),
            links: drain_to_boxed_slice(&mut build_scratch.tmp_links),
            code_blocks: drain_to_boxed_slice(&mut build_scratch.tmp_code_blocks),
            html_blocks: drain_to_boxed_slice(&mut build_scratch.tmp_html_blocks),
            ext_nodes: drain_to_boxed_slice(&mut build_scratch.tmp_ext_nodes),
            ext_owners: drain_to_boxed_slice(&mut build_scratch.tmp_ext_owners),
            attr_lists: drain_to_boxed_slice(&mut build_scratch.tmp_attr_lists),
        }
    }

    #[inline]
    pub(crate) fn children(&self, idx: usize) -> &[u32] {
        if idx >= self.nodes.len() {
            return &[];
        }
        let n = &self.nodes[idx];
        let start = n.first_child as usize;
        let end = start + n.child_len as usize;
        &self.kids[start..end]
    }

    #[inline]
    fn ext_owner_of(&self, node_idx: u32) -> Option<u16> {
        if self.ext_owners.is_empty() {
            return None;
        }
        self.ext_owners
            .binary_search_by_key(&node_idx, |&(idx, _)| idx)
            .ok()
            .map(|pos| self.ext_owners[pos].1)
    }

    #[inline]
    fn attrs_of(&self, node_idx: u32) -> Option<&[(Name, AttrValue)]> {
        if self.attr_lists.is_empty() {
            return None;
        }
        self.attr_lists
            .binary_search_by_key(&node_idx, |&(idx, _)| idx)
            .ok()
            .map(|pos| self.attr_lists[pos].1.as_ref())
    }

    /// Materializes this page's AST into a temporary core [`Document`] reusing
    /// `arena` from `FragmentScratch::take_arena()` (zero arena allocations on
    /// warm edits!).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn materialize_for_render<'a>(
        &'a self,
        page_src: &'a str,
        mut arena: Arena<'a>,
        heading_ext_idx: Option<usize>,
        heading_id_prefix: &str,
        fn_overrides: &FootnoteRenderOverrides<'_>,
        only_subtree: Option<usize>,
        mat_stack: &mut Vec<(u32, NodeId)>,
    ) -> Document<'a> {
        arena.reserve(self.nodes.len() + 1);
        let root = arena.alloc(Node::Document, Span::new(0, page_src.len()));
        if self.nodes.is_empty() {
            return Document::from_parts(
                arena,
                root,
                HashMap::new(),
                Vec::new(),
                Vec::new(),
                page_src,
            );
        }

        match only_subtree {
            Some(target) => {
                let single = [target as u32];
                materialize_children(
                    self,
                    page_src,
                    &single,
                    root,
                    &mut arena,
                    heading_ext_idx,
                    heading_id_prefix,
                    fn_overrides,
                    true,
                    mat_stack,
                );
            }
            None => {
                materialize_children(
                    self,
                    page_src,
                    self.children(0),
                    root,
                    &mut arena,
                    heading_ext_idx,
                    heading_id_prefix,
                    fn_overrides,
                    false,
                    mat_stack,
                );
            }
        }

        Document::from_parts(
            arena,
            root,
            HashMap::new(),
            Vec::new(),
            Vec::new(),
            page_src,
        )
    }

    /// Estimates owned heap bytes inside this `PageArena`.
    pub(crate) fn heap_bytes(&self) -> usize {
        let mut total = self.nodes.len() * std::mem::size_of::<PageNode>()
            + self.kids.len() * std::mem::size_of::<u32>()
            + self.links.len() * std::mem::size_of::<PageLink>()
            + self.code_blocks.len() * std::mem::size_of::<PageCodeBlock>()
            + self.html_blocks.len() * std::mem::size_of::<PageHtmlBlock>()
            + self.ext_nodes.len() * std::mem::size_of::<ExtNode>()
            + self.ext_owners.len() * std::mem::size_of::<(u32, u16)>()
            + self.attr_lists.len() * std::mem::size_of::<PageAttrEntry>();
        for node in &self.nodes {
            total += match &node.kind {
                PageNodeKind::Text(t)
                | PageNodeKind::CodeSpan(t)
                | PageNodeKind::InlineHtml(t)
                | PageNodeKind::FootnoteDef(t)
                | PageNodeKind::FootnoteRef(t) => t.owned_heap_bytes(),
                _ => 0,
            };
        }
        for l in &self.links {
            total += l.url.owned_heap_bytes()
                + l.title.as_ref().map_or(0, PageText::owned_heap_bytes)
                + l.reference
                    .as_ref()
                    .map_or(0, |r| r.label.owned_heap_bytes());
        }
        for cb in &self.code_blocks {
            total += cb.literal.owned_heap_bytes()
                + cb.info.as_ref().map_or(0, PageText::owned_heap_bytes);
        }
        for hb in &self.html_blocks {
            total += hb.literal.owned_heap_bytes();
        }
        for ext in &self.ext_nodes {
            total += ext.attrs.capacity() * std::mem::size_of::<(Name, AttrValue)>();
        }
        for (_, attrs) in &self.attr_lists {
            total += attrs.len() * std::mem::size_of::<(Name, AttrValue)>();
        }
        total
    }
}

/// Per-node overrides passed during `PageArena::materialize_for_render`.
#[derive(Default)]
pub(crate) struct FootnoteRenderOverrides<'a> {
    /// For each `footnote_reference` node index in this page: `Some((name, ix, ref_num))`
    /// if resolved, or `None` if unresolved (renders literal `[^{label}]`).
    pub(crate) refs_by_node: &'a [FnRefOverride<'a>],
    /// For each `footnote_definition` node index in this page when capturing a
    /// single footer definition: `(name, total_references, ix, nested)`.
    pub(crate) defs_by_node: &'a [(u32, &'a str, i64, Option<u32>, bool)],
    /// For each heading node index in this page: `(node_idx, unprefixed_slug)`.
    pub(crate) headings_by_node: &'a [(u32, &'a str)],
}

/// Monotonic DFS pre-order cursor lookup: both `PageSummary` overrides
/// and `materialize_children` walk the tree in identical DFS pre-order, so
/// every heading/ref/def lookup is amortized `O(1)` instead of `O(R^2)`.
#[inline]
fn find_monotonic<'a, T>(
    slice: &'a [T],
    cursor: &mut usize,
    target: u32,
    key: impl Fn(&T) -> u32,
) -> Option<&'a T> {
    while *cursor < slice.len() && key(&slice[*cursor]) < target {
        *cursor += 1;
    }
    if *cursor < slice.len() && key(&slice[*cursor]) == target {
        let item = &slice[*cursor];
        *cursor += 1;
        return Some(item);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn materialize_children<'a>(
    page_arena: &'a PageArena,
    page_src: &'a str,
    roots: &[u32],
    parent_core: NodeId,
    arena: &mut Arena<'a>,
    heading_ext_idx: Option<usize>,
    heading_id_prefix: &str,
    fn_overrides: &FootnoteRenderOverrides<'_>,
    rendering_footnote_def: bool,
    stack: &mut Vec<(u32, NodeId)>,
) {
    stack.clear();
    for &r in roots.iter().rev() {
        stack.push((r, parent_core));
    }
    // Start each monotonic DFS cursor at the first entry >= `roots[0]` via
    // O(log N) binary search so capturing `D` disjoint definition subtrees on a
    // single large page costs O(D log(R + H) + R + H) instead of O(D(R + H)).
    let start_node = roots.first().copied().unwrap_or(0);
    let mut def_cursor = if start_node == 0 {
        0
    } else {
        fn_overrides
            .defs_by_node
            .partition_point(|&(idx, ..)| idx < start_node)
    };
    let mut ref_cursor = if start_node == 0 {
        0
    } else {
        fn_overrides
            .refs_by_node
            .partition_point(|&(idx, _)| idx < start_node)
    };
    let mut heading_cursor = if start_node == 0 {
        0
    } else {
        fn_overrides
            .headings_by_node
            .partition_point(|&(idx, _)| idx < start_node)
    };
    while let Some((pidx, parent_id)) = stack.pop() {
        let pnode = &page_arena.nodes[pidx as usize];
        // Normal body rendering never emits anything for a top-level
        // `footnote_definition` (orphan footnotes take the full-render path),
        // so skip immediately without allocating an `ExtNode` or walking its
        // subtree. When nested inside a container (`parent_id != parent_core`,
        // e.g. a `tasklist` `Item`), keep a childless `footnote_definition`
        // node (`total_references = 0`, pooled via `alloc_extension_with`) so
        // `basic_html`'s prerender/newline conventions match `parse_with` +
        // `render_with` byte-for-byte without walking its children.
        if !rendering_footnote_def {
            let is_fn_def = matches!(&pnode.kind, PageNodeKind::FootnoteDef(_))
                || matches!(
                    &pnode.kind,
                    PageNodeKind::Extension(ext_idx)
                        if page_arena.ext_nodes[*ext_idx as usize].kind == "footnote_definition"
                );
            if is_fn_def {
                if parent_id == parent_core {
                    continue;
                }
                let span = Span::new(pnode.span.start as usize, pnode.span.end as usize);
                let core_id = arena.alloc_extension_with(
                    Name::from_static("footnote_definition"),
                    span,
                    |attrs| {
                        attrs.push((Name::from_static("total_references"), AttrValue::Int(0)));
                    },
                );
                arena.push_child(parent_id, core_id);
                if let Some(owner) = page_arena.ext_owner_of(pidx) {
                    arena.set_extension(core_id, owner as usize);
                }
                continue;
            }
        }
        let span = Span::new(pnode.span.start as usize, pnode.span.end as usize);
        let mut unresolved_fn_label: Option<&str> = None;

        let core_id = match &pnode.kind {
            PageNodeKind::FootnoteDef(lbl) => arena.alloc_extension_with(
                Name::from_static("footnote_definition"),
                span,
                |attrs| {
                    attrs.push((
                        Name::from_static("label"),
                        AttrValue::Str(lbl.as_str(page_src).to_owned()),
                    ));
                    if let Some(&(_, name, total_refs, ix, nested)) =
                        find_monotonic(fn_overrides.defs_by_node, &mut def_cursor, pidx, |d| d.0)
                    {
                        attrs.push((Name::from_static("name"), AttrValue::Str(name.to_owned())));
                        attrs.push((
                            Name::from_static("total_references"),
                            AttrValue::Int(total_refs),
                        ));
                        if let Some(ix) = ix {
                            attrs.push((Name::from_static("ix"), AttrValue::Int(i64::from(ix))));
                        }
                        if nested {
                            attrs.push((Name::from_static("nested"), AttrValue::Bool(true)));
                        }
                    } else {
                        attrs.push((Name::from_static("total_references"), AttrValue::Int(0)));
                    }
                },
            ),
            PageNodeKind::FootnoteRef(lbl) => {
                let lbl_str = lbl.as_str(page_src);
                arena.alloc_extension_with(Name::from_static("footnote_reference"), span, |attrs| {
                    attrs.push((
                        Name::from_static("label"),
                        AttrValue::Str(lbl_str.to_owned()),
                    ));
                    if let Some(&(_, resolved)) =
                        find_monotonic(fn_overrides.refs_by_node, &mut ref_cursor, pidx, |r| r.0)
                    {
                        match resolved {
                            Some((name, ix, ref_num)) => {
                                attrs.push((
                                    Name::from_static("name"),
                                    AttrValue::Str(name.to_owned()),
                                ));
                                attrs
                                    .push((Name::from_static("ix"), AttrValue::Int(i64::from(ix))));
                                attrs.push((
                                    Name::from_static("ref_num"),
                                    AttrValue::Int(i64::from(ref_num)),
                                ));
                            }
                            None => {
                                unresolved_fn_label = Some(lbl_str);
                            }
                        }
                    }
                })
            }
            PageNodeKind::Strikethrough => {
                arena.alloc_extension_with(Name::from_static("strikethrough"), span, |_| {})
            }
            PageNodeKind::TableRow(head) => {
                arena.alloc_extension_with(Name::from_static("table_row"), span, |attrs| {
                    if *head {
                        attrs.push((Name::from_static("head"), AttrValue::Str("true".to_owned())));
                    }
                })
            }
            PageNodeKind::TableCell(head, align) => {
                arena.alloc_extension_with(Name::from_static("table_cell"), span, |attrs| {
                    if *head {
                        attrs.push((Name::from_static("head"), AttrValue::Str("true".to_owned())));
                    }
                    let align_s = match *align {
                        1 => Some("left"),
                        2 => Some("center"),
                        3 => Some("right"),
                        _ => None,
                    };
                    if let Some(a) = align_s {
                        attrs.push((Name::from_static("align"), AttrValue::Str(a.to_owned())));
                    }
                })
            }
            PageNodeKind::Extension(ext_idx) => {
                let orig = &page_arena.ext_nodes[*ext_idx as usize];
                arena.alloc_extension_with(orig.kind.clone(), span, |attrs| {
                    attrs.extend(orig.attrs.iter().cloned());
                    if orig.kind == "footnote_definition" {
                        if let Some(&(_, name, total_refs, ix, nested)) =
                            find_monotonic(fn_overrides.defs_by_node, &mut def_cursor, pidx, |d| {
                                d.0
                            })
                        {
                            attrs.retain(|(k, _)| {
                                !matches!(k.as_str(), "name" | "total_references" | "ix" | "nested")
                            });
                            attrs
                                .push((Name::from_static("name"), AttrValue::Str(name.to_owned())));
                            attrs.push((
                                Name::from_static("total_references"),
                                AttrValue::Int(total_refs),
                            ));
                            if let Some(ix) = ix {
                                attrs
                                    .push((Name::from_static("ix"), AttrValue::Int(i64::from(ix))));
                            }
                            if nested {
                                attrs.push((Name::from_static("nested"), AttrValue::Bool(true)));
                            }
                        }
                    } else if orig.kind == "footnote_reference" {
                        if let Some(&(_, resolved)) =
                            find_monotonic(fn_overrides.refs_by_node, &mut ref_cursor, pidx, |r| {
                                r.0
                            })
                        {
                            attrs.retain(|(k, _)| !matches!(k.as_str(), "name" | "ix" | "ref_num"));
                            match resolved {
                                Some((name, ix, ref_num)) => {
                                    attrs.push((
                                        Name::from_static("name"),
                                        AttrValue::Str(name.to_owned()),
                                    ));
                                    attrs.push((
                                        Name::from_static("ix"),
                                        AttrValue::Int(i64::from(ix)),
                                    ));
                                    attrs.push((
                                        Name::from_static("ref_num"),
                                        AttrValue::Int(i64::from(ref_num)),
                                    ));
                                }
                                None => {
                                    unresolved_fn_label = orig
                                        .attrs
                                        .iter()
                                        .find(|(k, _)| k == "label")
                                        .and_then(|(_, v)| match v {
                                            AttrValue::Str(s) => Some(s.as_str()),
                                            _ => None,
                                        })
                                        .or(Some(""));
                                }
                            }
                        }
                    }
                })
            }
            _ => {
                let core_node = page_node_to_core(page_arena, &pnode.kind, page_src);
                arena.alloc(core_node, span)
            }
        };
        arena.push_child(parent_id, core_id);

        if let Some(owner) = page_arena.ext_owner_of(pidx) {
            arena.set_extension(core_id, owner as usize);
        }
        if let Some(attrs) = page_arena.attrs_of(pidx) {
            for (k, v) in attrs {
                arena.set_attr(core_id, k.clone(), v.clone());
            }
        }

        if let PageNodeKind::Heading(hdata) = &pnode.kind {
            if let Some(h_ext) = heading_ext_idx {
                if let Some(&(_, slug)) = find_monotonic(
                    fn_overrides.headings_by_node,
                    &mut heading_cursor,
                    pidx,
                    |h| h.0,
                ) {
                    let full_id = if heading_id_prefix.is_empty() {
                        slug.to_owned()
                    } else {
                        format!("{heading_id_prefix}{slug}")
                    };
                    arena.set_extension(core_id, h_ext);
                    arena.set_attr(
                        core_id,
                        Name::from_static(zmark_ext::heading_identifiers::HeadingIdentifiers::ID),
                        AttrValue::Str(full_id),
                    );
                    arena.set_attr(
                        core_id,
                        Name::from_static(
                            zmark_ext::heading_identifiers::HeadingIdentifiers::LEVEL,
                        ),
                        AttrValue::Int(i64::from(hdata.level)),
                    );
                }
            }
        }

        if let Some(label) = unresolved_fn_label {
            let txt = arena.alloc(Node::Text(Cow::Owned(format!("[^{label}]"))), span);
            arena.push_child(core_id, txt);
            continue;
        }

        let kids = page_arena.children(pidx as usize);
        for &child in kids.iter().rev() {
            stack.push((child, core_id));
        }
    }
}

#[inline]
fn drain_to_boxed_slice<T>(v: &mut Vec<T>) -> Box<[T]> {
    if v.is_empty() {
        Box::default()
    } else {
        v.drain(..).collect()
    }
}

/// Finds `label` inside `page_src[rel_start..rel_end]` right after `[^` so
/// footnote labels borrow directly from `page.src` with ZERO allocation!
fn footnote_label_page_text(label: &str, rel_start: u32, rel_end: u32, page_src: &str) -> PageText {
    let mut pos = rel_start as usize;
    let end = rel_end as usize;
    let bytes = page_src.as_bytes();
    while pos < end && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    if pos + 2 <= end && bytes[pos] == b'[' && bytes[pos + 1] == b'^' {
        let lbl_start = pos + 2;
        let lbl_end = lbl_start + label.len();
        if lbl_end <= end
            && page_src.is_char_boundary(lbl_start)
            && page_src.is_char_boundary(lbl_end)
            && &page_src[lbl_start..lbl_end] == label
        {
            return PageText::Slice {
                start: lbl_start as u32,
                end: lbl_end as u32,
            };
        }
    }
    PageText::Owned(label.into())
}

fn push_core_node(
    scratch: &mut PageBuildScratch,
    core: &Arena<'_>,
    core_id: NodeId,
    src_base: usize,
    page_src: &str,
) -> usize {
    let raw_span = core.span(core_id);
    let rel_start = raw_span.start.saturating_sub(src_base).min(page_src.len()) as u32;
    let rel_end = raw_span
        .end
        .saturating_sub(src_base)
        .min(page_src.len())
        .max(rel_start as usize) as u32;
    let kind = core_node_to_page(core.kind(core_id), rel_start, rel_end, page_src, scratch);
    let idx = scratch.tmp_nodes.len();
    if let Some(owner) = core.extension_of(core_id) {
        scratch.tmp_ext_owners.push((idx as u32, owner as u16));
    }
    let attrs_slice = core.attrs(core_id);
    if !attrs_slice.is_empty() {
        scratch
            .tmp_attr_lists
            .push((idx as u32, attrs_slice.to_vec().into_boxed_slice()));
    }
    scratch.tmp_nodes.push(PageNode {
        kind,
        span: RelSpan::new(rel_start, rel_end),
        first_child: 0,
        child_len: 0,
    });
    idx
}

fn core_node_to_page(
    node: &Node<'_>,
    rel_start: u32,
    rel_end: u32,
    page_src: &str,
    scratch: &mut PageBuildScratch,
) -> PageNodeKind {
    match node {
        Node::Document => PageNodeKind::Document,
        Node::BlockQuote => PageNodeKind::BlockQuote,
        Node::List(d) => PageNodeKind::List(d.clone()),
        Node::Item(d) => PageNodeKind::Item(d.clone()),
        Node::Heading(d) => PageNodeKind::Heading(d.clone()),
        Node::ThematicBreak => PageNodeKind::ThematicBreak,
        Node::Paragraph => PageNodeKind::Paragraph,
        Node::CodeBlock(cb) => {
            let idx = scratch.tmp_code_blocks.len() as u32;
            scratch.tmp_code_blocks.push(PageCodeBlock {
                fenced: cb.fenced,
                fence_char: cb.fence_char,
                info: cb
                    .info
                    .as_ref()
                    .map(|s| PageText::from_cow(s.clone(), page_src)),
                literal: PageText::from_cow(cb.literal.clone(), page_src),
            });
            PageNodeKind::CodeBlock(idx)
        }
        Node::HtmlBlock(hb) => {
            let idx = scratch.tmp_html_blocks.len() as u32;
            scratch.tmp_html_blocks.push(PageHtmlBlock {
                kind: hb.kind,
                literal: PageText::from_cow(hb.literal.clone(), page_src),
            });
            PageNodeKind::HtmlBlock(idx)
        }
        Node::Text(t) => PageNodeKind::Text(PageText::from_cow(t.clone(), page_src)),
        Node::CodeSpan(t) => PageNodeKind::CodeSpan(PageText::from_cow(t.clone(), page_src)),
        Node::InlineHtml(t) => PageNodeKind::InlineHtml(PageText::from_cow(t.clone(), page_src)),
        Node::SoftBreak => PageNodeKind::SoftBreak,
        Node::HardBreak => PageNodeKind::HardBreak,
        Node::Emphasis => PageNodeKind::Emphasis,
        Node::Strong => PageNodeKind::Strong,
        Node::Link(l) => {
            let idx = scratch.tmp_links.len() as u32;
            scratch.tmp_links.push(PageLink {
                url: PageText::from_cow(l.url.clone(), page_src),
                title: l
                    .title
                    .as_ref()
                    .map(|s| PageText::from_cow(s.clone(), page_src)),
                image: l.image,
                reference: l.reference.as_ref().map(|r| PageLinkRef {
                    label: PageText::from_cow(r.label.clone(), page_src),
                    kind: r.kind,
                }),
            });
            PageNodeKind::Link(idx)
        }
        Node::Extension(ext) => {
            if ext.attrs.is_empty() && ext.kind == "strikethrough" {
                return PageNodeKind::Strikethrough;
            }
            if ext.kind == "table_row" {
                if ext.attrs.is_empty() {
                    return PageNodeKind::TableRow(false);
                }
                if ext.attrs.len() == 1 && ext.attrs[0].0 == "head" {
                    if let AttrValue::Str(ref s) = ext.attrs[0].1 {
                        if s == "true" {
                            return PageNodeKind::TableRow(true);
                        }
                    }
                }
            }
            if ext.kind == "table_cell" && ext.attrs.len() <= 2 {
                let mut head = false;
                let mut align = 0u8;
                let mut ok = true;
                for (k, v) in &ext.attrs {
                    match (k.as_str(), v) {
                        ("head", AttrValue::Str(s)) if s == "true" => head = true,
                        ("align", AttrValue::Str(s)) => match s.as_str() {
                            "left" => align = 1,
                            "center" => align = 2,
                            "right" => align = 3,
                            _ => ok = false,
                        },
                        _ => ok = false,
                    }
                }
                if ok {
                    return PageNodeKind::TableCell(head, align);
                }
            }
            if ext.attrs.len() == 1 && ext.attrs[0].0 == "label" {
                if let AttrValue::Str(ref lbl) = ext.attrs[0].1 {
                    if ext.kind == "footnote_definition" {
                        return PageNodeKind::FootnoteDef(footnote_label_page_text(
                            lbl, rel_start, rel_end, page_src,
                        ));
                    }
                    if ext.kind == "footnote_reference" {
                        return PageNodeKind::FootnoteRef(footnote_label_page_text(
                            lbl, rel_start, rel_end, page_src,
                        ));
                    }
                }
            }
            let idx = scratch.tmp_ext_nodes.len() as u32;
            scratch.tmp_ext_nodes.push((**ext).clone());
            PageNodeKind::Extension(idx)
        }
    }
}

fn page_node_to_core<'a>(
    page_arena: &'a PageArena,
    kind: &'a PageNodeKind,
    page_src: &'a str,
) -> Node<'a> {
    match kind {
        PageNodeKind::Document => Node::Document,
        PageNodeKind::BlockQuote => Node::BlockQuote,
        PageNodeKind::List(d) => Node::List(d.clone()),
        PageNodeKind::Item(d) => Node::Item(d.clone()),
        PageNodeKind::Heading(d) => Node::Heading(d.clone()),
        PageNodeKind::ThematicBreak => Node::ThematicBreak,
        PageNodeKind::Paragraph => Node::Paragraph,
        PageNodeKind::CodeBlock(idx) => {
            let cb = &page_arena.code_blocks[*idx as usize];
            Node::CodeBlock(Box::new(CodeBlockData {
                fenced: cb.fenced,
                fence_char: cb.fence_char,
                info: cb.info.as_ref().map(|t| Cow::Borrowed(t.as_str(page_src))),
                literal: Cow::Borrowed(cb.literal.as_str(page_src)),
            }))
        }
        PageNodeKind::HtmlBlock(idx) => {
            let hb = &page_arena.html_blocks[*idx as usize];
            Node::HtmlBlock(Box::new(HtmlBlockData {
                kind: hb.kind,
                literal: Cow::Borrowed(hb.literal.as_str(page_src)),
            }))
        }
        PageNodeKind::Text(t) => Node::Text(Cow::Borrowed(t.as_str(page_src))),
        PageNodeKind::CodeSpan(t) => Node::CodeSpan(Cow::Borrowed(t.as_str(page_src))),
        PageNodeKind::InlineHtml(t) => Node::InlineHtml(Cow::Borrowed(t.as_str(page_src))),
        PageNodeKind::SoftBreak => Node::SoftBreak,
        PageNodeKind::HardBreak => Node::HardBreak,
        PageNodeKind::Emphasis => Node::Emphasis,
        PageNodeKind::Strong => Node::Strong,
        PageNodeKind::Link(idx) => {
            let l = &page_arena.links[*idx as usize];
            Node::Link(Box::new(LinkData {
                url: Cow::Borrowed(l.url.as_str(page_src)),
                title: l.title.as_ref().map(|t| Cow::Borrowed(t.as_str(page_src))),
                image: l.image,
                reference: l.reference.as_ref().map(|r| LinkRef {
                    label: Cow::Borrowed(r.label.as_str(page_src)),
                    kind: r.kind,
                }),
            }))
        }
        PageNodeKind::FootnoteDef(_)
        | PageNodeKind::FootnoteRef(_)
        | PageNodeKind::Strikethrough
        | PageNodeKind::TableRow(_)
        | PageNodeKind::TableCell(_, _)
        | PageNodeKind::Extension(_) => {
            unreachable!("handled directly in materialize_children")
        }
    }
}

/// A problem owned strictly by one [`BlockPage`] with a page-relative span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageProblem {
    pub(crate) message: Box<str>,
    pub(crate) span: RelSpan,
}

/// One link reference definition owned by a [`BlockPage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalDef {
    pub(crate) local_ordinal: u32,
    pub(crate) normalized_label: Arc<str>,
    pub(crate) destination: Arc<str>,
    pub(crate) title: Option<Arc<str>>,
}

/// One heading occurrence owned by a [`BlockPage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalHeading {
    pub(crate) local_ordinal: u32,
    pub(crate) node_idx: u32,
    /// Unprefixed base slug (shared `Arc<str>` across `HeadingIndex`!).
    pub(crate) base_slug: Arc<str>,
    /// Extracted heading text byte length (for `SLUG_WORK_CAP` accounting).
    pub(crate) text_bytes: u32,
    /// Whether this heading sits inside a footnote definition on this page.
    pub(crate) inside_footnote_def: bool,
    /// Whether this heading contains any `footnote_reference` descendant.
    pub(crate) has_fn_ref: bool,
}

/// One top-level (non-nested-in-another-def) footnote definition on a [`BlockPage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalFootnoteDef {
    pub(crate) local_ordinal: u32,
    pub(crate) node_idx: u32,
    /// Byte span of this `footnote_definition` inside `page.src` so edits
    /// outside this definition on the same page skip footer eviction!
    pub(crate) content_span: RelSpan,
    pub(crate) raw_label: Arc<str>,
    pub(crate) folded_label: Arc<str>,
    pub(crate) preserved_label: Arc<str>,
    /// Node indices of nested `footnote_definition`s inside this definition.
    pub(crate) nested_node_indices: Vec<u32>,
}

/// One footnote reference occurrence on a [`BlockPage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalFootnoteRef {
    pub(crate) local_ordinal: u32,
    pub(crate) node_idx: u32,
    pub(crate) raw_label: Arc<str>,
    pub(crate) folded_label: Arc<str>,
    /// Span of the parent node holding this reference (for broken-ref problems).
    pub(crate) parent_span: RelSpan,
}

/// Per-page index summary extracted once on page construction (compact
/// exact-size slices eliminating Vec doubling reallocs and slack; `defs` and
/// `candidate_ref_labels` use `Arc<[T]>` for zero-alloc sharing when unchanged).
#[derive(Clone, Debug)]
pub(crate) struct PageSummary {
    pub(crate) defs: Arc<[LocalDef]>,
    /// Deduplicated normalized candidate reference labels observed by `RefObserver`.
    pub(crate) candidate_ref_labels: Arc<[Arc<str>]>,
    pub(crate) headings: Box<[LocalHeading]>,
    pub(crate) fn_defs: Box<[LocalFootnoteDef]>,
    pub(crate) fn_refs: Box<[LocalFootnoteRef]>,
}

impl Default for PageSummary {
    fn default() -> Self {
        Self {
            defs: Arc::from([]),
            candidate_ref_labels: Arc::from([]),
            headings: Box::default(),
            fn_defs: Box::default(),
            fn_refs: Box::default(),
        }
    }
}

impl PageSummary {
    pub(crate) fn heap_bytes(&self) -> usize {
        let arc_h = 2 * std::mem::size_of::<usize>();
        let mut total = self.defs.len() * std::mem::size_of::<LocalDef>()
            + self.candidate_ref_labels.len() * std::mem::size_of::<Arc<str>>()
            + self.headings.len() * std::mem::size_of::<LocalHeading>()
            + self.fn_defs.len() * std::mem::size_of::<LocalFootnoteDef>()
            + self.fn_refs.len() * std::mem::size_of::<LocalFootnoteRef>();
        for d in self.defs.iter() {
            total += arc_h
                + d.normalized_label.len()
                + arc_h
                + d.destination.len()
                + d.title.as_ref().map_or(0, |t| arc_h + t.len());
        }
        for r in self.candidate_ref_labels.iter() {
            total += arc_h + r.len();
        }
        for h in self.headings.iter() {
            total += arc_h + h.base_slug.len();
        }
        for f in self.fn_defs.iter() {
            total += arc_h
                + f.raw_label.len()
                + f.nested_node_indices.capacity() * std::mem::size_of::<u32>();
            if !Arc::ptr_eq(&f.folded_label, &f.raw_label) {
                total += arc_h + f.folded_label.len();
            }
            if !Arc::ptr_eq(&f.preserved_label, &f.raw_label)
                && !Arc::ptr_eq(&f.preserved_label, &f.folded_label)
            {
                total += arc_h + f.preserved_label.len();
            }
        }
        for f in self.fn_refs.iter() {
            total += arc_h + f.raw_label.len();
            if !Arc::ptr_eq(&f.folded_label, &f.raw_label) {
                total += arc_h + f.folded_label.len();
            }
        }
        total
    }
}

/// B-tree flag bits summarizing subtree features.
pub(crate) const FLAG_HAS_DEFS: u16 = 1 << 0;
pub(crate) const FLAG_HAS_REFS: u16 = 1 << 1;
pub(crate) const FLAG_HAS_HEADINGS: u16 = 1 << 2;
pub(crate) const FLAG_HAS_FN: u16 = 1 << 3;
pub(crate) const FLAG_DIRTY_HTML: u16 = 1 << 4;
pub(crate) const FLAG_HAS_PROBLEMS: u16 = 1 << 5;
pub(crate) const FLAG_REF_CAPPED: u16 = 1 << 6;

/// One persistent whole-line partition leaf of an `IncrementalDoc`.
#[derive(Clone, Debug)]
pub(crate) struct BlockPage {
    pub(crate) id: PageId,
    /// Whole-line contiguous source slice; non-empty (`src.len() >= 1`).
    pub(crate) src: Arc<str>,
    pub(crate) utf16_len: u32,
    pub(crate) top_blocks: u32,
    pub(crate) first_block_line_offset: Option<u32>,
    pub(crate) ends_with_blank_line: bool,
    pub(crate) last_block_unclosed: bool,
    pub(crate) last_block_span_end: u32,
    pub(crate) last_block_tail_continues: bool,
    pub(crate) last_block_is_paragraph: bool,
    pub(crate) starts_with_prologue: bool,
    pub(crate) has_open_definition_tail: bool,
    pub(crate) arena: PageArena,
    pub(crate) problems: Vec<PageProblem>,
    pub(crate) ref_expansion_bytes: u32,
    pub(crate) ref_capped: bool,
    pub(crate) summary: PageSummary,
    /// Strictly LAZY on cold open (`None` until rendered); body HTML only.
    pub(crate) cached_body_html: Option<Arc<str>>,
    /// UTF-16 code-unit length of `cached_body_html` (`0` when `None`).
    pub(crate) cached_body_html_utf16: u64,
}

impl BlockPage {
    /// Summary flag bits for the parent B-tree internal node.
    #[inline]
    pub(crate) fn flags(&self) -> u16 {
        let mut f = 0u16;
        if !self.summary.defs.is_empty() {
            f |= FLAG_HAS_DEFS;
        }
        if !self.summary.candidate_ref_labels.is_empty() {
            f |= FLAG_HAS_REFS;
        }
        if !self.summary.headings.is_empty() {
            f |= FLAG_HAS_HEADINGS;
        }
        if !self.summary.fn_defs.is_empty() || !self.summary.fn_refs.is_empty() {
            f |= FLAG_HAS_FN;
        }
        if self.cached_body_html.is_none() {
            f |= FLAG_DIRTY_HTML;
        }
        if !self.problems.is_empty() {
            f |= FLAG_HAS_PROBLEMS;
        }
        if self.ref_capped {
            f |= FLAG_REF_CAPPED;
        }
        f
    }

    /// Whether the boundary immediately AFTER this page is a proven hard
    /// neutral CommonMark/GFM boundary.
    #[inline]
    pub(crate) fn is_neutral_after(&self, reaches_back: bool) -> bool {
        self.ends_with_blank_line
            && !self.last_block_unclosed
            && (self.top_blocks == 0 || (self.last_block_span_end as usize) < self.src.len())
            && !self.last_block_tail_continues
            && !self.has_open_definition_tail
            && !(reaches_back && self.last_block_is_paragraph)
    }

    /// Zero-allocation fast-path HTML renderer directly from [`PageArena`] for
    /// standard CommonMark + GFM (`tables`, `strikethrough`, `tasklist`) +
    /// `heading_identifiers` + `footnotes` pages.
    /// Returns `true` if rendered into `out_buf`, or `false` if this page
    /// contains nodes requiring full core `basic_html::render_reusing`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_render_body_html_direct(
        &self,
        heading_ext_idx: Option<usize>,
        heading_id_prefix: &str,
        footnote_ext_idx: Option<usize>,
        fn_id_prefix: &str,
        has_strikethrough: bool,
        has_tables: bool,
        tasklist_ext_idx: Option<usize>,
        headings: &super::indexes::HeadingIndex,
        footnotes: &super::indexes::FootnoteIndex,
        steps: &mut Vec<DirectRenderStep>,
        out_buf: &mut String,
    ) -> bool {
        use std::fmt::Write as _;

        #[inline]
        fn cr(out: &mut String) {
            if !out.is_empty() && out.as_bytes().last() != Some(&b'\n') {
                out.push('\n');
            }
        }

        #[inline]
        fn is_table_head(ext: &ExtNode) -> bool {
            ext.attrs
                .iter()
                .any(|(k, v)| k == "head" && matches!(v, AttrValue::Str(s) if s == "true"))
        }

        if !self.arena.html_blocks.is_empty() {
            return false;
        }
        // Only allow `ext_owners` belonging to footnotes, tasklist (on `Item`),
        // or tables/strikethrough (on `Extension`).
        for &(nidx, owner) in &self.arena.ext_owners {
            let owner = owner as usize;
            let allowed = Some(owner) == footnote_ext_idx
                || (Some(owner) == tasklist_ext_idx
                    && matches!(self.arena.nodes[nidx as usize].kind, PageNodeKind::Item(_)))
                || ((has_tables || has_strikethrough)
                    && matches!(
                        self.arena.nodes[nidx as usize].kind,
                        PageNodeKind::Extension(_)
                            | PageNodeKind::Strikethrough
                            | PageNodeKind::TableRow(_)
                            | PageNodeKind::TableCell(_, _)
                    ));
            if !allowed {
                return false;
            }
        }
        // Only allow `attr_lists` on `tasklist`-claimed `Item` nodes.
        for &(nidx, _) in &self.arena.attr_lists {
            if tasklist_ext_idx.is_none()
                || self.arena.ext_owner_of(nidx).map(usize::from) != tasklist_ext_idx
                || !matches!(self.arena.nodes[nidx as usize].kind, PageNodeKind::Item(_))
            {
                return false;
            }
        }
        let root_children = self.arena.children(0);
        let mut top_cursor = 0usize;
        for (idx, node) in self.arena.nodes.iter().enumerate() {
            match &node.kind {
                PageNodeKind::Document if idx == 0 => {}
                PageNodeKind::BlockQuote
                | PageNodeKind::List(_)
                | PageNodeKind::Item(_)
                | PageNodeKind::Paragraph
                | PageNodeKind::Heading(_)
                | PageNodeKind::ThematicBreak
                | PageNodeKind::CodeBlock(_)
                | PageNodeKind::Text(_)
                | PageNodeKind::CodeSpan(_)
                | PageNodeKind::SoftBreak
                | PageNodeKind::HardBreak
                | PageNodeKind::Emphasis
                | PageNodeKind::Strong
                | PageNodeKind::FootnoteRef(_) => {}
                // Only skip `FootnoteDef` at top-level (`root_children` is
                // strictly ascending in DFS pre-order, so monotonic `top_cursor`
                // checks membership in O(1) amortized!); nested `FootnoteDef`
                // inside containers falls back to `materialize_for_render` for
                // byte-exact prerender newlines.
                PageNodeKind::FootnoteDef(_) => {
                    while top_cursor < root_children.len()
                        && (root_children[top_cursor] as usize) < idx
                    {
                        top_cursor += 1;
                    }
                    if top_cursor >= root_children.len()
                        || (root_children[top_cursor] as usize) != idx
                    {
                        return false;
                    }
                }
                PageNodeKind::Link(l_idx) if !self.arena.links[*l_idx as usize].image => {}
                PageNodeKind::Strikethrough if has_strikethrough => {}
                PageNodeKind::TableRow(_) if has_tables => {
                    let kids = self.arena.children(idx);
                    if !kids
                        .iter()
                        .all(|&c| match &self.arena.nodes[c as usize].kind {
                            PageNodeKind::TableCell(_, _) => true,
                            PageNodeKind::Extension(ci) => {
                                self.arena.ext_nodes[*ci as usize].kind == "table_cell"
                            }
                            _ => false,
                        })
                    {
                        return false;
                    }
                }
                PageNodeKind::TableCell(_, _) if has_tables => {}
                PageNodeKind::Extension(ext_idx) => {
                    let ext = &self.arena.ext_nodes[*ext_idx as usize];
                    match ext.kind.as_str() {
                        "strikethrough" if has_strikethrough && ext.attrs.is_empty() => {}
                        "table" if has_tables => {
                            let kids = self.arena.children(idx);
                            if !kids
                                .iter()
                                .all(|&r| match &self.arena.nodes[r as usize].kind {
                                    PageNodeKind::TableRow(_) => true,
                                    PageNodeKind::Extension(ri) => {
                                        self.arena.ext_nodes[*ri as usize].kind == "table_row"
                                    }
                                    _ => false,
                                })
                            {
                                return false;
                            }
                        }
                        "table_row" if has_tables => {
                            let kids = self.arena.children(idx);
                            if !kids
                                .iter()
                                .all(|&c| match &self.arena.nodes[c as usize].kind {
                                    PageNodeKind::TableCell(_, _) => true,
                                    PageNodeKind::Extension(ci) => {
                                        self.arena.ext_nodes[*ci as usize].kind == "table_cell"
                                    }
                                    _ => false,
                                })
                            {
                                return false;
                            }
                        }
                        "table_cell" if has_tables => {}
                        _ => return false,
                    }
                }
                _ => return false,
            }
        }

        out_buf.clear();
        if self.top_blocks == 0 || self.arena.nodes.is_empty() {
            return true;
        }

        let src = &self.src;
        let page_fn_assigns = if footnote_ext_idx.is_some() && !self.summary.fn_refs.is_empty() {
            footnotes.ref_assignments_by_page.get(&self.id)
        } else {
            None
        };
        // Monotonic DFS pre-order cursors: both `extract_page_ast_summary` and
        // this traversal visit non-`FootnoteDef` nodes in identical DFS
        // pre-order, so each heading/ref lookup is amortized O(1).
        let mut heading_cursor = 0usize;
        let mut fn_ref_cursor = 0usize;

        steps.clear();
        for &child in root_children.iter().rev() {
            steps.push(DirectRenderStep::Block(child, false));
        }

        while let Some(step) = steps.pop() {
            match step {
                DirectRenderStep::Cr => cr(out_buf),
                DirectRenderStep::Close(tag) => out_buf.push_str(tag),
                DirectRenderStep::CloseHeading(level) => {
                    out_buf.push_str("</h");
                    out_buf.push(char::from(b'0' + level));
                    out_buf.push_str(">\n");
                }
                DirectRenderStep::Item(idx, tight) => {
                    cr(out_buf);
                    if tasklist_ext_idx.is_some()
                        && self.arena.ext_owner_of(idx).map(usize::from) == tasklist_ext_idx
                    {
                        let checked = self.arena.attrs_of(idx).is_some_and(|attrs| {
                            attrs.iter().any(|(k, v)| {
                                k == zmark_ext::tasklist::Tasklist::CHECKED
                                    && matches!(v, AttrValue::Bool(true))
                            })
                        });
                        if checked {
                            out_buf.push_str(
                                "<li><input type=\"checkbox\" checked=\"\" disabled=\"\" /> ",
                            );
                        } else {
                            out_buf.push_str("<li><input type=\"checkbox\" disabled=\"\" /> ");
                        }
                    } else {
                        out_buf.push_str("<li>");
                    }
                    steps.push(DirectRenderStep::Close("</li>\n"));
                    for &c in self.arena.children(idx as usize).iter().rev() {
                        steps.push(DirectRenderStep::Block(c, tight));
                    }
                }
                DirectRenderStep::TableRow(idx, prev_is_head) => {
                    let head = match &self.arena.nodes[idx as usize].kind {
                        PageNodeKind::TableRow(h) => *h,
                        PageNodeKind::Extension(ext_idx) => {
                            is_table_head(&self.arena.ext_nodes[*ext_idx as usize])
                        }
                        _ => unreachable!(),
                    };
                    if head {
                        out_buf.push_str("<thead>\n<tr>\n");
                        steps.push(DirectRenderStep::Close("\n</tr>\n</thead>"));
                    } else if prev_is_head {
                        out_buf.push_str("\n<tbody>\n<tr>\n");
                        steps.push(DirectRenderStep::Close("\n</tr>"));
                    } else {
                        out_buf.push_str("\n<tr>\n");
                        steps.push(DirectRenderStep::Close("\n</tr>"));
                    }
                    let cells = self.arena.children(idx as usize);
                    for (ci, &cell_idx) in cells.iter().enumerate().rev() {
                        steps.push(DirectRenderStep::TableCell(cell_idx, ci > 0));
                    }
                }
                DirectRenderStep::TableCell(idx, has_prev) => {
                    if has_prev {
                        out_buf.push('\n');
                    }
                    let (head, align_opt): (bool, Option<&str>) =
                        match &self.arena.nodes[idx as usize].kind {
                            PageNodeKind::TableCell(h, a) => (
                                *h,
                                match *a {
                                    1 => Some("left"),
                                    2 => Some("center"),
                                    3 => Some("right"),
                                    _ => None,
                                },
                            ),
                            PageNodeKind::Extension(ext_idx) => {
                                let ext = &self.arena.ext_nodes[*ext_idx as usize];
                                let a = ext.attrs.iter().find_map(|(k, v)| match v {
                                    AttrValue::Str(s) if k == "align" => Some(s.as_str()),
                                    _ => None,
                                });
                                (is_table_head(ext), a)
                            }
                            _ => unreachable!(),
                        };
                    out_buf.push_str(if head { "<th" } else { "<td" });
                    if let Some(align) = align_opt {
                        out_buf.push_str(" align=\"");
                        out_buf.push_str(align);
                        out_buf.push('"');
                    }
                    out_buf.push('>');
                    steps.push(DirectRenderStep::Close(if head {
                        "</th>"
                    } else {
                        "</td>"
                    }));
                    for &c in self.arena.children(idx as usize).iter().rev() {
                        steps.push(DirectRenderStep::Inline(c));
                    }
                }
                DirectRenderStep::Block(idx, tight) => {
                    let node = &self.arena.nodes[idx as usize];
                    match &node.kind {
                        PageNodeKind::FootnoteDef(_) => continue,
                        PageNodeKind::BlockQuote => {
                            cr(out_buf);
                            out_buf.push_str("<blockquote>\n");
                            steps.push(DirectRenderStep::Close("</blockquote>\n"));
                            steps.push(DirectRenderStep::Cr);
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Block(c, false));
                            }
                        }
                        PageNodeKind::List(data) => {
                            cr(out_buf);
                            if !data.ordered {
                                out_buf.push_str("<ul>\n");
                                steps.push(DirectRenderStep::Close("</ul>\n"));
                            } else {
                                out_buf.push_str("<ol");
                                if data.start != 1 {
                                    let _ = write!(out_buf, " start=\"{}\"", data.start);
                                }
                                out_buf.push_str(">\n");
                                steps.push(DirectRenderStep::Close("</ol>\n"));
                            }
                            let item_tight = data.tight;
                            for &item in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Item(item, item_tight));
                            }
                        }
                        PageNodeKind::Item(_) => {
                            steps.push(DirectRenderStep::Item(idx, false));
                        }
                        PageNodeKind::Paragraph => {
                            if !tight {
                                cr(out_buf);
                                out_buf.push_str("<p>");
                                steps.push(DirectRenderStep::Close("</p>\n"));
                            }
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Inline(c));
                            }
                        }
                        PageNodeKind::Heading(hdata) => {
                            cr(out_buf);
                            let level = hdata.level;
                            out_buf.push_str("<h");
                            out_buf.push(char::from(b'0' + level));
                            if heading_ext_idx.is_some() {
                                while heading_cursor < self.summary.headings.len()
                                    && self.summary.headings[heading_cursor].node_idx != idx
                                {
                                    heading_cursor += 1;
                                }
                                if let Some(h) = self.summary.headings.get(heading_cursor) {
                                    heading_cursor += 1;
                                    if let Some(slug) =
                                        headings.assigned_by_key.get(&(self.id, h.local_ordinal))
                                    {
                                        out_buf.push_str(" id=\"");
                                        if !heading_id_prefix.is_empty() {
                                            zmark_core::basic_html::escape_html_into(
                                                out_buf,
                                                heading_id_prefix,
                                            );
                                        }
                                        zmark_core::basic_html::escape_html_into(out_buf, slug);
                                        out_buf.push('"');
                                    }
                                }
                            }
                            out_buf.push('>');
                            steps.push(DirectRenderStep::CloseHeading(level));
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Inline(c));
                            }
                        }
                        PageNodeKind::ThematicBreak => {
                            cr(out_buf);
                            out_buf.push_str("<hr />\n");
                        }
                        PageNodeKind::CodeBlock(cb_idx) => {
                            cr(out_buf);
                            let cb = &self.arena.code_blocks[*cb_idx as usize];
                            out_buf.push_str("<pre><code");
                            if let Some(info) = &cb.info {
                                let info_s = info.as_str(src);
                                if !info_s.is_empty() {
                                    out_buf.push_str(" class=\"");
                                    if !info_s.starts_with("language-") {
                                        out_buf.push_str("language-");
                                    }
                                    let lang_end = info_s
                                        .bytes()
                                        .position(|b| {
                                            matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
                                        })
                                        .unwrap_or(info_s.len());
                                    zmark_core::basic_html::escape_html_into(
                                        out_buf,
                                        &info_s[..lang_end],
                                    );
                                    out_buf.push('"');
                                }
                            }
                            out_buf.push('>');
                            zmark_core::basic_html::escape_html_into(
                                out_buf,
                                cb.literal.as_str(src),
                            );
                            out_buf.push_str("</code></pre>\n");
                        }
                        PageNodeKind::Extension(ext_idx)
                            if self.arena.ext_nodes[*ext_idx as usize].kind == "table" =>
                        {
                            cr(out_buf);
                            out_buf.push_str("<table>\n");
                            let rows = self.arena.children(idx as usize);
                            let last_is_body = rows.last().is_some_and(|&r| {
                                match &self.arena.nodes[r as usize].kind {
                                    PageNodeKind::TableRow(h) => !*h,
                                    PageNodeKind::Extension(ri) => {
                                        !is_table_head(&self.arena.ext_nodes[*ri as usize])
                                    }
                                    _ => false,
                                }
                            });
                            steps.push(DirectRenderStep::Close(if last_is_body {
                                "\n</tbody>\n</table>\n"
                            } else {
                                "\n</table>\n"
                            }));
                            for ri in (0..rows.len()).rev() {
                                let prev_is_head = ri == 0
                                    || match &self.arena.nodes[rows[ri - 1] as usize].kind {
                                        PageNodeKind::TableRow(h) => *h,
                                        PageNodeKind::Extension(pi) => {
                                            is_table_head(&self.arena.ext_nodes[*pi as usize])
                                        }
                                        _ => false,
                                    };
                                steps.push(DirectRenderStep::TableRow(rows[ri], prev_is_head));
                            }
                        }
                        _ => unreachable!(),
                    }
                }
                DirectRenderStep::Inline(idx) => {
                    let node = &self.arena.nodes[idx as usize];
                    match &node.kind {
                        PageNodeKind::Text(t) => {
                            zmark_core::basic_html::escape_html_into(out_buf, t.as_str(src));
                        }
                        PageNodeKind::CodeSpan(t) => {
                            out_buf.push_str("<code>");
                            let raw = t.as_str(src);
                            let needs_norm =
                                raw.as_bytes().iter().any(|&b| b == b'\n' || b == b'\r')
                                    || (raw.len() >= 2
                                        && raw.as_bytes()[0] == b' '
                                        && raw.as_bytes()[raw.len() - 1] == b' '
                                        && raw.as_bytes().iter().any(|&b| b != b' '));
                            if needs_norm {
                                let norm = zmark_core::normalize_code(raw);
                                zmark_core::basic_html::escape_html_into(out_buf, &norm);
                            } else {
                                zmark_core::basic_html::escape_html_into(out_buf, raw);
                            }
                            out_buf.push_str("</code>");
                        }
                        PageNodeKind::SoftBreak => out_buf.push('\n'),
                        PageNodeKind::HardBreak => out_buf.push_str("<br />\n"),
                        PageNodeKind::Emphasis => {
                            out_buf.push_str("<em>");
                            steps.push(DirectRenderStep::Close("</em>"));
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Inline(c));
                            }
                        }
                        PageNodeKind::Strong => {
                            out_buf.push_str("<strong>");
                            steps.push(DirectRenderStep::Close("</strong>"));
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Inline(c));
                            }
                        }
                        PageNodeKind::Strikethrough => {
                            out_buf.push_str("<del>");
                            steps.push(DirectRenderStep::Close("</del>"));
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Inline(c));
                            }
                        }
                        PageNodeKind::Extension(ext_idx)
                            if self.arena.ext_nodes[*ext_idx as usize].kind == "strikethrough" =>
                        {
                            out_buf.push_str("<del>");
                            steps.push(DirectRenderStep::Close("</del>"));
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Inline(c));
                            }
                        }
                        PageNodeKind::Link(l_idx) => {
                            let l = &self.arena.links[*l_idx as usize];
                            out_buf.push_str("<a href=\"");
                            let url = l.url.as_str(src);
                            if !url.is_empty() && !zmark_core::basic_html::is_dangerous_url(url) {
                                zmark_core::basic_html::escape_href_into(out_buf, url);
                            }
                            if let Some(title) = &l.title {
                                out_buf.push_str("\" title=\"");
                                zmark_core::basic_html::escape_html_into(
                                    out_buf,
                                    title.as_str(src),
                                );
                            }
                            out_buf.push_str("\">");
                            steps.push(DirectRenderStep::Close("</a>"));
                            for &c in self.arena.children(idx as usize).iter().rev() {
                                steps.push(DirectRenderStep::Inline(c));
                            }
                        }
                        PageNodeKind::FootnoteRef(lbl) => {
                            while fn_ref_cursor < self.summary.fn_refs.len()
                                && self.summary.fn_refs[fn_ref_cursor].node_idx != idx
                            {
                                fn_ref_cursor += 1;
                            }
                            let resolved = self.summary.fn_refs.get(fn_ref_cursor).and_then(|r| {
                                fn_ref_cursor += 1;
                                page_fn_assigns
                                    .and_then(|v| v.get(r.local_ordinal as usize))
                                    .and_then(Option::as_ref)
                            });
                            if let Some(res) = resolved {
                                out_buf.push_str("<sup class=\"footnote-ref\"><a href=\"#");
                                if !fn_id_prefix.is_empty() {
                                    zmark_core::basic_html::escape_href_into(out_buf, fn_id_prefix);
                                }
                                out_buf.push_str("fn-");
                                zmark_core::basic_html::escape_href_into(out_buf, &res.name);
                                out_buf.push_str("\" id=\"");
                                if !fn_id_prefix.is_empty() {
                                    zmark_core::basic_html::escape_href_into(out_buf, fn_id_prefix);
                                }
                                out_buf.push_str("fnref-");
                                zmark_core::basic_html::escape_href_into(out_buf, &res.name);
                                if res.ref_num > 1 {
                                    let _ = write!(out_buf, "-{}", res.ref_num);
                                }
                                let _ =
                                    write!(out_buf, "\" data-footnote-ref>{}</a></sup>", res.ix);
                            } else {
                                out_buf.push_str("[^");
                                zmark_core::basic_html::escape_html_into(out_buf, lbl.as_str(src));
                                out_buf.push(']');
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
        true
    }

    /// Renders this page's body HTML using `basic_html::render_reusing` and
    /// reusing `scratch` arena + `out_buf` (zero arena/output-buffer churn!).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_body_html(
        &self,
        options: &Options,
        heading_ext_idx: Option<usize>,
        heading_id_prefix: &str,
        fn_overrides: &FootnoteRenderOverrides<'_>,
        scratch: &mut FragmentScratch,
        mat_stack: &mut Vec<(u32, NodeId)>,
        out_buf: &mut String,
    ) -> Arc<str> {
        if self.top_blocks == 0 {
            return Arc::from("");
        }
        let arena = scratch.take_arena();
        let mini_doc = self.arena.materialize_for_render(
            &self.src,
            arena,
            heading_ext_idx,
            heading_id_prefix,
            fn_overrides,
            None,
            mat_stack,
        );
        out_buf.clear();
        render_document_reusing(&mini_doc, options, scratch, out_buf);
        scratch.keep_arena(mini_doc.arena);
        Arc::from(out_buf.as_str())
    }

    /// Approximate live bytes owned by this page.
    pub(crate) fn live_bytes(&self) -> usize {
        let arc_header = 2 * std::mem::size_of::<usize>();
        let mut total = arc_header + std::mem::size_of::<BlockPage>();
        total += arc_header + self.src.len();
        total += self.arena.heap_bytes();
        total += self.summary.heap_bytes();
        total += self.problems.capacity() * std::mem::size_of::<PageProblem>();
        for p in &self.problems {
            total += p.message.len();
        }
        if let Some(html) = &self.cached_body_html {
            total += arc_header + html.len();
        }
        total
    }
}

/// Whether `kind` may continue across a blank line.
pub(crate) fn block_tail_continues(kind: &Node<'_>) -> bool {
    match kind {
        Node::List(_) => true,
        Node::CodeBlock(data) => !data.fenced,
        Node::Extension(ext) => ext.kind != "front_matter" && ext.kind != "table",
        _ => false,
    }
}

/// Computes `first_block_line_offset`.
pub(crate) fn compute_first_block_line_offset(
    page_src: &str,
    first_block_start: Option<usize>,
) -> Option<u32> {
    let start = first_block_start?;
    if start > page_src.len() {
        return None;
    }
    let prefix = &page_src.as_bytes()[..start];
    if prefix.iter().all(|&b| b == b' ' || b == b'\t') {
        u32::try_from(start).ok()
    } else {
        None
    }
}

/// Fast path for normalizing a footnote label into `(raw, preserved, folded)`
/// `Arc<str>`s: when `raw_label` is non-empty lowercase ASCII with no
/// whitespace (99.9% of labels like `"t1377"`), allocates ONE `Arc<str>`
/// shared across all three fields!
pub(crate) fn intern_fn_label(raw_label: &str) -> (Arc<str>, Arc<str>, Arc<str>) {
    // Only ASCII graphic bytes (`0x21..=0x7E`, excluding `A..=Z`) are guaranteed
    // invariant under `normalize_label_preserve` and `normalize_label_fold`;
    // `u8::is_ascii_whitespace` omits `0x0B` (vertical tab), which `footnotes` trims.
    let is_simple_ascii_lower = !raw_label.is_empty()
        && raw_label
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b.is_ascii_uppercase());
    if is_simple_ascii_lower {
        let a: Arc<str> = Arc::from(raw_label);
        return (Arc::clone(&a), Arc::clone(&a), a);
    }
    let raw: Arc<str> = Arc::from(raw_label);
    let pres_s = zmark_ext::footnotes::normalize_label_preserve(raw_label);
    let preserved: Arc<str> = if pres_s == raw_label {
        Arc::clone(&raw)
    } else {
        Arc::from(pres_s)
    };
    let fold_s = zmark_ext::footnotes::normalize_label_fold(raw_label);
    let folded: Arc<str> = if fold_s.as_str() == preserved.as_ref() {
        Arc::clone(&preserved)
    } else {
        Arc::from(fold_s)
    };
    (raw, preserved, folded)
}

/// Extracts `LocalHeading`, `LocalFootnoteDef`, and `LocalFootnoteRef`
/// metadata from a [`PageArena`] in strict document order, reusing
/// `build_scratch` and optionally reusing identical `Arc<str>`s from
/// `prev_summary` (0 string allocs for unchanged headings/footnotes on edits!).
pub(crate) fn extract_page_ast_summary(
    page_arena: &PageArena,
    page_src: &str,
    extract_headings: bool,
    extract_footnotes: bool,
    summary: &mut PageSummary,
    prev_summary: Option<&PageSummary>,
    build_scratch: &mut PageBuildScratch,
) {
    if page_arena.nodes.is_empty() || (!extract_headings && !extract_footnotes) {
        return;
    }

    let stack = &mut build_scratch.ast_stack;
    stack.clear();
    build_scratch.tmp_headings.clear();
    build_scratch.tmp_fn_defs.clear();
    build_scratch.tmp_fn_refs.clear();
    for &child in page_arena.children(0).iter().rev() {
        stack.push((child, 0, None));
    }

    while let Some((idx, parent_idx, outer_fn)) = stack.pop() {
        let node = &page_arena.nodes[idx as usize];
        let mut inside_fn = outer_fn;

        match &node.kind {
            PageNodeKind::Heading(_) if extract_headings => {
                build_scratch.heading_text_buf.clear();
                let has_fn_ref = collect_page_heading_text(
                    page_arena,
                    page_src,
                    page_arena.children(idx as usize),
                    None,
                    &mut build_scratch.text_stack,
                    &mut build_scratch.heading_text_buf,
                );
                let trimmed = build_scratch.heading_text_buf.trim();
                zmark_ext::slugger::slug_into(trimmed, false, &mut build_scratch.label_buf);
                let base = build_scratch.label_buf.as_str();
                let local_ordinal = build_scratch.tmp_headings.len() as u32;
                let base_slug = prev_summary
                    .and_then(|ps| ps.headings.get(local_ordinal as usize))
                    .filter(|oh| oh.base_slug.as_ref() == base)
                    .map_or_else(|| Arc::from(base), |oh| Arc::clone(&oh.base_slug));
                build_scratch.tmp_headings.push(LocalHeading {
                    local_ordinal,
                    node_idx: idx,
                    base_slug,
                    text_bytes: trimmed.len().min(u32::MAX as usize) as u32,
                    inside_footnote_def: outer_fn.is_some(),
                    has_fn_ref,
                });
            }
            PageNodeKind::FootnoteDef(lbl) if extract_footnotes => match outer_fn {
                None => {
                    let raw_label = lbl.as_str(page_src);
                    let def_idx = build_scratch.tmp_fn_defs.len();
                    let (raw_arc, preserved_arc, folded_arc) = prev_summary
                        .and_then(|ps| ps.fn_defs.get(def_idx))
                        .filter(|of| of.raw_label.as_ref() == raw_label)
                        .map_or_else(
                            || intern_fn_label(raw_label),
                            |of| {
                                (
                                    Arc::clone(&of.raw_label),
                                    Arc::clone(&of.preserved_label),
                                    Arc::clone(&of.folded_label),
                                )
                            },
                        );
                    build_scratch.tmp_fn_defs.push(LocalFootnoteDef {
                        local_ordinal: def_idx as u32,
                        node_idx: idx,
                        content_span: node.span,
                        raw_label: raw_arc,
                        folded_label: folded_arc,
                        preserved_label: preserved_arc,
                        nested_node_indices: Vec::new(),
                    });
                    inside_fn = Some(def_idx);
                }
                Some(def_idx) => {
                    build_scratch.tmp_fn_defs[def_idx]
                        .nested_node_indices
                        .push(idx);
                }
            },
            PageNodeKind::FootnoteRef(lbl) if extract_footnotes => {
                let raw_label = lbl.as_str(page_src);
                let local_ordinal = build_scratch.tmp_fn_refs.len() as u32;
                let (raw_arc, folded_arc) = prev_summary
                    .and_then(|ps| ps.fn_refs.get(local_ordinal as usize))
                    .filter(|of| of.raw_label.as_ref() == raw_label)
                    .map_or_else(
                        || {
                            let (r, _, f) = intern_fn_label(raw_label);
                            (r, f)
                        },
                        |of| (Arc::clone(&of.raw_label), Arc::clone(&of.folded_label)),
                    );
                let parent_span = page_arena.nodes[parent_idx as usize].span;
                build_scratch.tmp_fn_refs.push(LocalFootnoteRef {
                    local_ordinal,
                    node_idx: idx,
                    raw_label: raw_arc,
                    folded_label: folded_arc,
                    parent_span,
                });
            }
            PageNodeKind::Extension(ext_idx) if extract_footnotes => {
                let ext = &page_arena.ext_nodes[*ext_idx as usize];
                if ext.kind == "footnote_definition" {
                    match outer_fn {
                        None => {
                            let raw_label = ext
                                .attrs
                                .iter()
                                .find(|(k, _)| k == "label")
                                .and_then(|(_, v)| match v {
                                    AttrValue::Str(s) => Some(s.as_str()),
                                    _ => None,
                                })
                                .unwrap_or("");
                            let (raw_arc, preserved_arc, folded_arc) = intern_fn_label(raw_label);
                            let def_idx = build_scratch.tmp_fn_defs.len();
                            build_scratch.tmp_fn_defs.push(LocalFootnoteDef {
                                local_ordinal: def_idx as u32,
                                node_idx: idx,
                                content_span: node.span,
                                raw_label: raw_arc,
                                folded_label: folded_arc,
                                preserved_label: preserved_arc,
                                nested_node_indices: Vec::new(),
                            });
                            inside_fn = Some(def_idx);
                        }
                        Some(def_idx) => {
                            build_scratch.tmp_fn_defs[def_idx]
                                .nested_node_indices
                                .push(idx);
                        }
                    }
                } else if ext.kind == "footnote_reference" {
                    let raw_label = ext
                        .attrs
                        .iter()
                        .find(|(k, _)| k == "label")
                        .and_then(|(_, v)| match v {
                            AttrValue::Str(s) => Some(s.as_str()),
                            _ => None,
                        })
                        .unwrap_or("");
                    let (raw_arc, _, folded_arc) = intern_fn_label(raw_label);
                    let parent_span = page_arena.nodes[parent_idx as usize].span;
                    let local_ordinal = build_scratch.tmp_fn_refs.len() as u32;
                    build_scratch.tmp_fn_refs.push(LocalFootnoteRef {
                        local_ordinal,
                        node_idx: idx,
                        raw_label: raw_arc,
                        folded_label: folded_arc,
                        parent_span,
                    });
                }
            }
            _ => {}
        }

        for &child in page_arena.children(idx as usize).iter().rev() {
            stack.push((child, idx, inside_fn));
        }
    }

    summary.headings = drain_to_boxed_slice(&mut build_scratch.tmp_headings);
    summary.fn_defs = drain_to_boxed_slice(&mut build_scratch.tmp_fn_defs);
    summary.fn_refs = drain_to_boxed_slice(&mut build_scratch.tmp_fn_refs);
}

/// Computes the exact unprefixed base slug and trimmed text bytes for a heading
/// containing `footnote_reference` nodes.
pub(crate) fn compute_heading_slug_with_fn_refs(
    arena: &PageArena,
    page_src: &str,
    heading_node_idx: u32,
    unresolved_fn_ref_labels: &HashMap<u32, &str>,
) -> (Arc<str>, u32) {
    let mut text_stack = Vec::new();
    let mut buf = String::new();
    let _ = collect_page_heading_text(
        arena,
        page_src,
        arena.children(heading_node_idx as usize),
        Some(unresolved_fn_ref_labels),
        &mut text_stack,
        &mut buf,
    );
    let trimmed = buf.trim();
    let slug = zmark_ext::slugger::slug(trimmed, false);
    (Arc::from(slug), trimmed.len().min(u32::MAX as usize) as u32)
}

/// Extracts heading inline text from a [`PageArena`] matching
/// `zmark_ext::heading_identifiers::extract_heading_text` exactly.
pub(crate) fn collect_page_heading_text(
    arena: &PageArena,
    page_src: &str,
    children: &[u32],
    unresolved_fn_ref_labels: Option<&HashMap<u32, &str>>,
    stack: &mut Vec<u32>,
    out: &mut String,
) -> bool {
    let mut saw_fn_ref = false;
    stack.clear();
    stack.extend(children.iter().rev().copied());
    while let Some(child) = stack.pop() {
        let node = &arena.nodes[child as usize];
        let push_kids = match &node.kind {
            PageNodeKind::Text(t) => {
                out.push_str(t.as_str(page_src));
                false
            }
            PageNodeKind::CodeSpan(t) => {
                out.push_str(&zmark_core::normalize_code(t.as_str(page_src)));
                false
            }
            PageNodeKind::Emphasis
            | PageNodeKind::Strong
            | PageNodeKind::Strikethrough
            | PageNodeKind::TableRow(_)
            | PageNodeKind::TableCell(_, _) => true,
            PageNodeKind::Link(l_idx) if !arena.links[*l_idx as usize].image => true,
            PageNodeKind::FootnoteRef(_) => {
                saw_fn_ref = true;
                if let Some(map) = unresolved_fn_ref_labels {
                    if let Some(&label) = map.get(&child) {
                        out.push_str("[^");
                        out.push_str(label);
                        out.push(']');
                    }
                }
                false
            }
            PageNodeKind::Extension(ext_idx) => {
                let ext = &arena.ext_nodes[*ext_idx as usize];
                if ext.kind == "footnote_reference" {
                    saw_fn_ref = true;
                    if let Some(map) = unresolved_fn_ref_labels {
                        if let Some(&label) = map.get(&child) {
                            out.push_str("[^");
                            out.push_str(label);
                            out.push(']');
                        }
                    }
                    false
                } else {
                    let kids = arena.children(child as usize);
                    if !kids.is_empty() {
                        true
                    } else {
                        let want = match ext.kind.as_str() {
                            "wiki_link" => "children",
                            "math_inline" | "math_display" => "value",
                            _ => "",
                        };
                        if !want.is_empty() {
                            for (name, val) in &ext.attrs {
                                if name.as_str() == want {
                                    if let AttrValue::Str(s) = val {
                                        out.push_str(s);
                                    }
                                    break;
                                }
                            }
                        }
                        false
                    }
                }
            }
            _ => false,
        };
        if push_kids {
            stack.extend(arena.children(child as usize).iter().rev().copied());
        }
    }
    saw_fn_ref
}

/// Fast UTF-16 code-unit length of `s`: returns `s.len()` immediately on ASCII.
#[inline]
pub(crate) fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.encode_utf16().count()
    }
}

/// Fast UTF-16 code-unit length of `s` as `u64`: returns `s.len() as u64`
/// immediately on ASCII.
#[inline]
pub(crate) fn utf16_len_u64(s: &str) -> u64 {
    if s.is_ascii() {
        s.len() as u64
    } else {
        s.encode_utf16().count() as u64
    }
}

/// Converts a UTF-16 code-unit offset inside `s` to a UTF-8 byte offset.
pub(crate) fn utf16_to_byte(s: &str, target_utf16: usize) -> Option<usize> {
    if s.is_ascii() {
        return (target_utf16 <= s.len()).then_some(target_utf16);
    }
    let mut u16_pos = 0usize;
    for (byte_pos, ch) in s.char_indices() {
        if u16_pos == target_utf16 {
            return Some(byte_pos);
        }
        let step = ch.len_utf16();
        if u16_pos + step > target_utf16 {
            return None;
        }
        u16_pos += step;
    }
    (u16_pos == target_utf16).then_some(s.len())
}

/// Explicit CommonMark blank-line check (`\n`, `\r\n`, or lone `\r`).
#[inline]
pub(crate) fn ends_with_blank_line(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut end = if bytes.ends_with(b"\r\n") {
        bytes.len() - 2
    } else if matches!(bytes.last(), Some(b'\n' | b'\r')) {
        bytes.len() - 1
    } else {
        return false;
    };
    while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    end == 0 || matches!(bytes[end - 1], b'\n' | b'\r')
}

/// Byte length of the first line of `src` including its CommonMark line ending,
/// scanning AT MOST `max_bytes` bytes without ever inspecting any byte at index
/// `>= max_bytes` (strict pre-scan admission bound).
/// Returns `None` if the first line exceeds `max_bytes` bytes.
#[inline]
pub(crate) fn first_line_len_bounded(src: &str, max_bytes: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let limit = bytes.len().min(max_bytes);
    let mut i = 0;
    while i < limit {
        match bytes[i] {
            b'\n' => return Some(i + 1),
            b'\r' => {
                if i + 1 < limit {
                    if bytes[i + 1] == b'\n' {
                        return Some(i + 2);
                    }
                    return Some(i + 1);
                }
                // `i + 1 == limit`: only accept lone CR if we reached actual EOF;
                // never peek `bytes[i + 1]` past `max_bytes`!
                return (limit == bytes.len()).then_some(i + 1);
            }
            _ => i += 1,
        }
    }
    (bytes.len() <= max_bytes).then_some(bytes.len())
}

/// Byte offset of the start of the line containing `at` in `src`.
#[inline]
pub(crate) fn line_start_of(src: &str, at: usize) -> usize {
    let bytes = src.as_bytes();
    let mut i = at.min(bytes.len());
    while i > 0 {
        match bytes[i - 1] {
            b'\n' => return i,
            b'\r' => return i,
            _ => i -= 1,
        }
    }
    0
}
