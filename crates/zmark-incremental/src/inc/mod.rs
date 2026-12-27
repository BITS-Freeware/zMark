//! Persistent B-tree [`IncrementalDoc`] engine (decision 0105):
//! - Cache-line-aligned SoA B-tree (`B ∈ {8, 16, 32}`, default `16`)
//! - Unified `BlockPage`-owned whole-line source partition + lifetime-free `PageArena`/`PageText`
//! - Neutral-boundary & pre-lookahead convergence with dual probe cap (`<= 4` probes, `<= 16 KiB`)
//!   and linear streaming Phase-1 fallback
//! - Parent-pointer `OrderTree`, two-phase `LinkDefIndex`, pre-allocation global `ReferenceBudget`
//! - Verified built-in `HeadingIdentifiers` (ownership-transfer 2-key closure) & `Footnotes`
//!   (`FooterCache` + cross-index invalidation)
//! - Split eager-revisioned `HtmlSplice` vs lazy viewport invalidation, `O(1)` snapshots,
//!   monotonic post-restore revisions, and atomic rollback on every `EditError`.

mod btree;
mod indexes;
mod order_tree;
mod page;

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use zmark_core::extension::{Incremental, OptionValue, Options, TreeCtx};
use zmark_core::node::Node;
use zmark_core::parser::{
    FragmentScratch, MAX_INPUT_BYTES, REFERENCE_EXPANSION_FLOOR, RefLabelBuf, check_input,
    normalize_label_into_buf, parse_fragment_blocks, parse_fragment_blocks_until_sync,
    parse_fragment_inlines, parse_fragment_inlines_range, parse_with, sort_problems,
    split_off_front_matter,
};
use zmark_core::problems::Problem;
use zmark_core::span::Span;
use zmark_ext::{
    BuiltinIncrementalKind, identify_builtin_incremental, is_canonical_stateless_builtin,
};

use btree::BTreeRoot;
use indexes::{GlobalIndexes, IndexWorkBudget, K_INDEX_CAP};
use page::{
    BlockPage, FootnoteRenderOverrides, LocalDef, PageArena, PageBuildScratch, PageId, PageProblem,
    PageSummary, RelSpan, block_tail_continues, compute_first_block_line_offset,
    ends_with_blank_line, extract_page_ast_summary, first_line_len_bounded, line_start_of,
    utf16_len, utf16_len_u64, utf16_to_byte,
};

#[cfg(any(test, feature = "_panic-test-hook"))]
std::thread_local! {
    static TEST_MID_EDIT_PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Arms or disarms a one-shot deterministic panic injected inside
/// [`IncrementalDoc`] edit execution after the B-tree root and global
/// indexes have been mutated and before commit.
///
/// Compiled only under `cfg(test)` or the opt-in `_panic-test-hook` feature.
#[cfg(any(test, feature = "_panic-test-hook"))]
#[doc(hidden)]
pub fn _set_test_panic_hook(armed: bool) {
    TEST_MID_EDIT_PANIC.with(|cell| cell.set(armed));
}

#[cfg(any(test, feature = "_panic-test-hook"))]
#[inline]
fn maybe_trigger_test_mid_edit_panic() {
    let fire = TEST_MID_EDIT_PANIC.with(|cell| cell.replace(false));
    if fire {
        panic!("injected mid-edit B-tree panic");
    }
}

/// Target minimum top-level blocks per normal [`BlockPage`].
const TARGET_MIN_BLOCKS: usize = 16;
/// Target maximum top-level blocks per normal [`BlockPage`].
const TARGET_MAX_BLOCKS: usize = 32;
/// Target maximum source bytes per normal multi-block [`BlockPage`].
const TARGET_MAX_BYTES: usize = 4096;

/// Maximum speculative forward probes before linear streaming Phase-1 fallback.
const MAX_FORWARD_PROBES: usize = 4;
/// Maximum cumulative probed source bytes (including copied bytes + lookahead)
/// before linear streaming Phase-1 fallback.
const MAX_PROBE_BYTES: usize = 16 * 1024;

/// Fallible error returned by [`IncrementalDoc`] parse, edit, and patch-check
/// operations. Every edit error leaves the [`IncrementalDoc`] completely
/// unchanged (atomic rollback of both persistent B-tree root and global indexes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditError {
    /// The requested byte or UTF-16 range is inverted or past the end of the
    /// document.
    OutOfBounds {
        /// Start offset of the invalid range.
        start: usize,
        /// End offset of the invalid range.
        end: usize,
        /// Current document length in the requested unit (bytes or UTF-16 units).
        len: usize,
    },
    /// A byte offset did not fall on a UTF-8 character boundary.
    InvalidUtf8Boundary {
        /// Offending byte offset.
        offset: usize,
    },
    /// A UTF-16 offset split a surrogate pair (non-BMP Unicode scalar value).
    InvalidUtf16SurrogateBoundary {
        /// Offending UTF-16 code-unit offset.
        offset: usize,
    },
    /// The source exceeds `Options::max_input_bytes` or `MAX_INPUT_BYTES`.
    InputTooLarge {
        /// Resulting document byte length.
        len: usize,
        /// Effective limit in bytes.
        limit: usize,
    },
    /// Checked `u64` HTML byte-length arithmetic overflowed `u64` or `usize`.
    HtmlLengthOverflow,
    /// Caller's `base_revision` does not match the document's current revision
    /// (for example after a concurrent edit or snapshot restoration + branch).
    RevisionMismatch {
        /// Document's current revision.
        expected: u64,
        /// Stale revision supplied by the caller.
        found: u64,
    },
    /// Attempted to restore a snapshot created from a different [`IncrementalDoc`]
    /// lineage (for example with incompatible options or rendering policy).
    ForeignSnapshot,
    /// A splice range in [`EagerEditReport::patches`] or
    /// [`EagerEditReport::footer_patch`] was unsorted or overlapped another
    /// splice range.
    InvalidSpliceRange,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            EditError::OutOfBounds { start, end, len } => {
                write!(
                    f,
                    "edit range {start}..{end} is out of bounds for len {len}"
                )
            }
            EditError::InvalidUtf8Boundary { offset } => {
                write!(f, "byte offset {offset} is not a UTF-8 char boundary")
            }
            EditError::InvalidUtf16SurrogateBoundary { offset } => {
                write!(f, "UTF-16 offset {offset} splits a surrogate pair")
            }
            EditError::InputTooLarge { len, limit } => {
                write!(f, "input is {len} bytes, over the limit of {limit} bytes")
            }
            EditError::HtmlLengthOverflow => write!(f, "rendered HTML length overflowed"),
            EditError::RevisionMismatch { expected, found } => {
                write!(f, "revision mismatch: expected {expected}, found {found}")
            }
            EditError::ForeignSnapshot => {
                write!(f, "snapshot does not belong to this document lineage")
            }
            EditError::InvalidSpliceRange => {
                write!(f, "splice ranges are unsorted or overlapping")
            }
        }
    }
}

impl std::error::Error for EditError {}

/// One exact HTML replacement slice produced by [`IncrementalDoc::apply_edit_eager`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HtmlSplice {
    /// Exact UTF-8 byte range in `base_revision`'s full rendered HTML.
    pub old_html_range: Range<usize>,
    /// Exact UTF-16 code-unit range in `base_revision`'s full rendered HTML.
    pub old_html_utf16_range: Range<usize>,
    /// Replacement HTML for `old_html_range`.
    pub new_html: Arc<str>,
    /// Top-level block index range in `base_revision`.
    pub old_block_range: Range<usize>,
    /// Top-level block index range in `new_revision`.
    pub new_block_range: Range<usize>,
    /// Source byte span in `new_revision`.
    pub source_span: Span,
    /// Source UTF-16 code-unit span `(start, end)` in `new_revision`.
    pub source_utf16_span: (usize, usize),
}

/// Report returned by [`IncrementalDoc::apply_edit_eager`] and
/// [`IncrementalDoc::apply_edit_utf16_eager`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EagerEditReport {
    /// Revision whose full HTML `patches` and `footer_patch` index into.
    pub base_revision: u64,
    /// Revision after this edit.
    pub new_revision: u64,
    /// Sorted, non-overlapping body HTML splices; apply in reverse
    /// `old_html_range` order (after applying `footer_patch` if present).
    pub patches: Vec<HtmlSplice>,
    /// Explicit `<section class="footnotes">` replace/insert/delete patch at
    /// the end of the HTML document, when footnotes changed.
    pub footer_patch: Option<HtmlSplice>,
    /// Changed source spans in new-document byte coordinates.
    pub changed_spans: Vec<Span>,
    /// Whether this edit ran the conservative full-parse / full-render path.
    pub fell_back_to_full: bool,
}

impl EagerEditReport {
    /// Deterministically applies `footer_patch` (if any) and then `patches`
    /// in reverse `old_html_range` order to `html`, transforming
    /// `base_revision`'s HTML into `new_revision`'s exact HTML.
    pub fn apply_to(&self, html: &mut String) {
        if let Some(footer) = &self.footer_patch {
            html.replace_range(footer.old_html_range.clone(), &footer.new_html);
        }
        for splice in self.patches.iter().rev() {
            html.replace_range(splice.old_html_range.clone(), &splice.new_html);
        }
    }

    /// Validates all body and footer splice ranges against `html` before
    /// assembling the resulting HTML in a single forward pass with exact
    /// precomputed capacity.
    ///
    /// # Errors
    /// Returns:
    /// - [`EditError::OutOfBounds`] if any splice range is inverted or extends
    ///   past `html.len()`.
    /// - [`EditError::InvalidUtf8Boundary`] if any splice endpoint is not on a
    ///   UTF-8 character boundary in `html`.
    /// - [`EditError::InvalidSpliceRange`] if `patches` are unsorted or
    ///   overlapping, or if `footer_patch` starts before the end of the last
    ///   body patch.
    /// - [`EditError::HtmlLengthOverflow`] if the assembled output length
    ///   overflows `usize`.
    pub fn try_apply_to(&self, html: &str) -> Result<String, EditError> {
        let len = html.len();
        let mut prev_end = 0usize;
        let mut new_len = 0usize;

        for splice in &self.patches {
            let start = splice.old_html_range.start;
            let end = splice.old_html_range.end;
            if start > end || end > len {
                return Err(EditError::OutOfBounds { start, end, len });
            }
            if !html.is_char_boundary(start) {
                return Err(EditError::InvalidUtf8Boundary { offset: start });
            }
            if !html.is_char_boundary(end) {
                return Err(EditError::InvalidUtf8Boundary { offset: end });
            }
            if start < prev_end {
                return Err(EditError::InvalidSpliceRange);
            }
            new_len = checked_add_usize(new_len, start - prev_end)?;
            new_len = checked_add_usize(new_len, splice.new_html.len())?;
            prev_end = end;
        }

        if let Some(footer) = &self.footer_patch {
            let start = footer.old_html_range.start;
            let end = footer.old_html_range.end;
            if start > end || end > len {
                return Err(EditError::OutOfBounds { start, end, len });
            }
            if !html.is_char_boundary(start) {
                return Err(EditError::InvalidUtf8Boundary { offset: start });
            }
            if !html.is_char_boundary(end) {
                return Err(EditError::InvalidUtf8Boundary { offset: end });
            }
            if start < prev_end {
                return Err(EditError::InvalidSpliceRange);
            }
            new_len = checked_add_usize(new_len, start - prev_end)?;
            new_len = checked_add_usize(new_len, footer.new_html.len())?;
            prev_end = end;
        }

        new_len = checked_add_usize(new_len, len - prev_end)?;

        let mut out = String::with_capacity(new_len);
        let mut cursor = 0usize;
        for splice in &self.patches {
            out.push_str(&html[cursor..splice.old_html_range.start]);
            out.push_str(&splice.new_html);
            cursor = splice.old_html_range.end;
        }
        if let Some(footer) = &self.footer_patch {
            out.push_str(&html[cursor..footer.old_html_range.start]);
            out.push_str(&footer.new_html);
            cursor = footer.old_html_range.end;
        }
        out.push_str(&html[cursor..]);
        debug_assert_eq!(out.len(), new_len);
        Ok(out)
    }
}

/// Report returned by [`IncrementalDoc::apply_edit_lazy`] and
/// [`IncrementalDoc::apply_edit_utf16_lazy`]. Never carries stale HTML byte
/// offsets; callers render visible ranges via [`IncrementalDoc::render_block_range`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LazyInvalidation {
    /// Revision before this edit.
    pub base_revision: u64,
    /// Revision after this edit.
    pub new_revision: u64,
    /// Top-level block range replaced in `base_revision`.
    pub old_block_range: Range<usize>,
    /// Top-level block range replacing it in `new_revision`.
    pub new_block_range: Range<usize>,
    /// Sorted, coalesced block ranges in `new_revision` whose cached HTML is dirty.
    pub dirty_block_ranges: Vec<Range<usize>>,
    /// Whether the footnote footer is dirty and must be re-rendered.
    pub footer_dirty: bool,
    /// Whether this edit ran the conservative full-parse path.
    pub fell_back_to_full: bool,
}

/// Classification of the registered extensions on an [`IncrementalDoc`].
#[derive(Clone, Debug)]
struct IncConfig {
    /// `true` when incremental B-tree + dependency index fast path is proven sound.
    incremental_enabled: bool,
    /// Block-local `post_process` extension indices (`autolink`, `smart_typography`).
    window_passes: Vec<usize>,
    /// Registration index of verified built-in `HeadingIdentifiers`, if active.
    heading_ext_idx: Option<usize>,
    /// `id_prefix` option for `HeadingIdentifiers`.
    heading_id_prefix: String,
    /// Registration index of verified built-in `Footnotes`, if active.
    footnote_ext_idx: Option<usize>,
    /// `id_prefix` option for `Footnotes`.
    footnote_id_prefix: String,
    /// Whether canonical GFM `strikethrough` is active.
    has_strikethrough: bool,
    /// Whether canonical GFM `tables` is active.
    has_tables: bool,
    /// Registration index of canonical GFM `tasklist`, if active.
    tasklist_ext_idx: Option<usize>,
    /// Front-matter delimiters registered by verified `front_matter` extensions.
    delimiters: Vec<String>,
    /// Whether any extension can absorb a preceding closed paragraph (`deflists`).
    reaches_back: bool,
}

impl IncConfig {
    fn analyze(options: &Options) -> Self {
        let mut cfg = Self {
            incremental_enabled: true,
            window_passes: Vec::new(),
            heading_ext_idx: None,
            heading_id_prefix: String::new(),
            footnote_ext_idx: None,
            footnote_id_prefix: String::new(),
            has_strikethrough: false,
            has_tables: false,
            tasklist_ext_idx: None,
            delimiters: Vec::new(),
            reaches_back: false,
        };
        if options.has_custom_render_hooks() {
            cfg.incremental_enabled = false;
            return cfg;
        }
        let mut saw_whole_or_doc = false;
        let mut saw_whole_only = false;
        for (idx, ext) in options.extensions().iter().enumerate() {
            let ext_ref = ext.as_ref();
            if let Some(kind) = identify_builtin_incremental(ext_ref) {
                match kind {
                    BuiltinIncrementalKind::HeadingIdentifiers => {
                        if cfg.heading_ext_idx.is_some() {
                            cfg.incremental_enabled = false;
                            return cfg;
                        }
                        cfg.heading_ext_idx = Some(idx);
                        if let Some(OptionValue::String(p)) = options.extension_option(
                            ext_ref.name(),
                            zmark_ext::heading_identifiers::HeadingIdentifiers::ID_PREFIX,
                        ) {
                            cfg.heading_id_prefix = p;
                        }
                        saw_whole_or_doc = true;
                        saw_whole_only = true;
                    }
                    BuiltinIncrementalKind::Footnotes => {
                        if cfg.footnote_ext_idx.is_some() || saw_whole_only {
                            // WholeTreePass (heading_identifiers) before DocumentPass
                            // (footnotes) falls back to full parse.
                            cfg.incremental_enabled = false;
                            return cfg;
                        }
                        cfg.footnote_ext_idx = Some(idx);
                        if let Some(OptionValue::String(p)) = options
                            .extension_option(ext_ref.name(), zmark_ext::footnotes::ID_PREFIX)
                        {
                            cfg.footnote_id_prefix = p;
                        }
                        saw_whole_or_doc = true;
                    }
                }
                continue;
            }
            if !is_canonical_stateless_builtin(ext_ref) {
                // Unknown, spoofed, or potentially stateful render extension.
                cfg.incremental_enabled = false;
                return cfg;
            }
            match ext_ref.incremental() {
                Incremental::BlockLocal => {}
                Incremental::BlockLocalPass => {
                    if saw_whole_or_doc {
                        cfg.incremental_enabled = false;
                        return cfg;
                    }
                    cfg.window_passes.push(idx);
                }
                _ => {
                    cfg.incremental_enabled = false;
                    return cfg;
                }
            }
            if let Some(d) = ext_ref.front_matter_delimiter() {
                cfg.delimiters.push(d.to_owned());
            }
            match ext_ref.name() {
                "strikethrough" => cfg.has_strikethrough = true,
                "tables" => cfg.has_tables = true,
                "tasklist" => cfg.tasklist_ext_idx = Some(idx),
                _ => {}
            }
            cfg.reaches_back |= ext_ref.takes_preceding_paragraph();
        }
        cfg
    }

    fn could_open_prologue(&self, prefix: &str) -> bool {
        let s = prefix.strip_prefix('\u{feff}').unwrap_or(prefix);
        self.delimiters.iter().any(|d| s.starts_with(d.as_str()))
    }
}

/// Prologue state tracked for whole-document unclaimed-prologue and CRLF-vs-LF
/// closer priority protection.
#[derive(Clone, Copy, Default, Debug)]
struct PrologueState {
    claimed: bool,
    end: usize,
    closer_is_crlf: bool,
    closer_has_lf: bool,
}

impl PrologueState {
    fn detect(source: &str, delimiters: &[String]) -> Self {
        for delim in delimiters {
            if let Some(end) = split_off_front_matter(source, delim) {
                // Determine which of the three priority patterns in
                // `split_off_front_matter` matched: `\n{d}\r\n` (priority 1),
                // `\n{d}\n` (priority 2), or EOF `\n{d}` (priority 3).
                let mut at = 0usize;
                if source.starts_with('\u{feff}') {
                    at = '\u{feff}'.len_utf8();
                }
                at += delim.len();
                at += if source[at..].starts_with('\n') { 1 } else { 2 };
                let body = &source[at..];
                let closer = format!("\n{delim}");
                let crlf_pat = format!("{closer}\r\n");
                let lf_pat = format!("{closer}\n");
                let closer_is_crlf = body.contains(&crlf_pat);
                let closer_has_lf = closer_is_crlf || body.contains(&lf_pat);
                return Self {
                    claimed: true,
                    end,
                    closer_is_crlf,
                    closer_has_lf,
                };
            }
        }
        Self::default()
    }
}

/// Fallback full-document state used when conservative fallback mode is active.
#[derive(Clone)]
struct FallbackState {
    source: Arc<str>,
    utf16_len: usize,
    blocks: usize,
    problems: Arc<[Problem]>,
    cached_html: Option<Arc<str>>,
    cached_html_utf16: u64,
}

/// `O(1)` persistent snapshot of an [`IncrementalDoc`].
///
/// Clones ONLY the persistent B-tree root `Arc` and lightweight metadata —
/// NEVER clones `GlobalIndexes`. Restoring via [`IncrementalDoc::restore`]
/// resyncs `GlobalIndexes` and advances `revision` monotonically so stale
/// pre-restore branch revisions are rejected.
#[derive(Clone)]
pub struct IncrementalSnapshot {
    /// Opaque per-document lineage token (`Arc::ptr_eq` identity, zero global state).
    lineage: Arc<u8>,
    root: BTreeRoot,
    prologue: PrologueState,
    fallback: Option<FallbackState>,
    stale_html_pages: Option<Arc<HashSet<PageId>>>,
    stale_html_from_leaf: usize,
    fresh_after_stale: Option<Arc<HashSet<PageId>>>,
    next_page_id: u64,
    snapshot_revision: u64,
}

impl IncrementalSnapshot {
    /// The revision at which this snapshot was taken.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.snapshot_revision
    }
}

/// Persistent, lifetime-free (`'static`) incremental Markdown document engine.
pub struct IncrementalDoc {
    /// Opaque per-document lineage token binding snapshots to this document's
    /// exact options and rendering configuration without global state.
    lineage: Arc<u8>,
    options: Options,
    config: IncConfig,
    root: BTreeRoot,
    indexes: GlobalIndexes,
    scratch: FragmentScratch,
    page_scratch: PageBuildScratch,
    window_buf: String,
    render_buf: String,
    ref_obs_buf: RefLabelBuf,
    prologue: PrologueState,
    fallback: Option<FallbackState>,
    /// Monotonic revision counter; bumped on every edit AND on `restore`.
    revision: u64,
    /// Whether `self.root` (and `FooterCache`) currently hold a complete
    /// materialized HTML base matching `self.revision`.
    html_materialized: bool,
    /// Pages whose `cached_body_html` in `self.root` is stale due to a lazy
    /// edit (avoids cloning `BlockPage`s on lazy edits; `O(1)` Arc clone on
    /// snapshot when non-empty).
    stale_html_pages: Arc<HashSet<PageId>>,
    /// All leaves with index `>= stale_html_from_leaf` are stale unless their
    /// `PageId` is in `fresh_after_stale` (`usize::MAX` when inactive).
    stale_html_from_leaf: usize,
    /// Pages rendered on demand via `render_block_range` while
    /// `stale_html_from_leaf < usize::MAX`.
    fresh_after_stale: Arc<HashSet<PageId>>,
    /// Whether the document's last materialized HTML came from the orphan-footnote
    /// full-render path (`orphan_html_base` holds the exact HTML base).
    orphan_html_base: Option<Arc<str>>,
    /// UTF-16 code-unit length of `orphan_html_base` (`0` when `None`).
    orphan_html_base_utf16: u64,
    /// Monotonic, never-reused `PageId` counter.
    next_page_id: u64,
    /// Optional test-only cap on HTML byte length to exercise atomic rollback
    /// on `EditError::HtmlLengthOverflow`.
    #[cfg(test)]
    test_html_limit: Option<u64>,
    /// Test-only probe count recorded by the last incremental edit.
    #[cfg(test)]
    last_edit_probes: usize,
    /// Test-only cumulative probed bytes recorded by the last incremental edit.
    #[cfg(test)]
    last_edit_probed_bytes: usize,
    /// Test-only peak suffix bytes copied during streaming fallback.
    #[cfg(test)]
    last_edit_streaming_suffix_bytes: usize,
    /// Test-only total shared `IndexWorkBudget` units charged by the last incremental edit.
    #[cfg(test)]
    last_edit_index_work: usize,
}

/// Complete `O(1)` pre-edit checkpoint retained across base materialization and
/// edit execution so any fallible error or unwind restores exact pre-edit state.
struct RollbackCheckpoint {
    root: BTreeRoot,
    revision: u64,
    prologue: PrologueState,
    orphan_html_base: Option<Arc<str>>,
    orphan_html_base_utf16: u64,
    stale_html_pages: Arc<HashSet<PageId>>,
    stale_html_from_leaf: usize,
    fresh_after_stale: Arc<HashSet<PageId>>,
    html_materialized: bool,
    fn_numbering_deferred: bool,
    fn_numbering_resume_leaf: usize,
    fn_footer_dirty: bool,
    fn_active_idx_dirty: bool,
    order_caps: order_tree::OrderCaps,
    link_def_caps: (usize, usize),
    heading_caps: (usize, usize, usize, usize),
    fn_caps: indexes::FooterCaps,
    saved_footer_cache: Option<indexes::FooterCacheSnapshot>,
}

/// Zero-`unsafe` RAII guard guaranteeing atomic rollback on both `Err` returns
/// and panics/unwinds inside [`IncrementalDoc::apply_edit_byte_impl`].
struct EditRollbackGuard<'a> {
    doc: &'a mut IncrementalDoc,
    orig_cp: Option<RollbackCheckpoint>,
    orig_fallback: Option<(FallbackState, u64, bool)>,
    armed: bool,
}

impl EditRollbackGuard<'_> {
    #[inline]
    fn disarm(mut self) {
        self.armed = false;
    }

    fn rollback_on_err(mut self) {
        self.armed = false;
        if let Some(cp) = self.orig_cp.take() {
            self.doc.rollback_to(cp, false);
        } else if let Some((fb, rev, mat)) = self.orig_fallback.take() {
            self.doc.fallback = Some(fb);
            self.doc.revision = rev;
            self.doc.html_materialized = mat;
        }
    }
}

impl Drop for EditRollbackGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        let unwinding = std::thread::panicking();
        if let Some(cp) = self.orig_cp.take() {
            self.doc.rollback_to(cp, unwinding);
        } else if let Some((fb, rev, mat)) = self.orig_fallback.take() {
            self.doc.fallback = Some(fb);
            self.doc.revision = rev;
            self.doc.html_materialized = mat;
        }
    }
}

/// Unwind guard ensuring interrupted HTML materialization always leaves
/// `html_materialized = false` and `footer_dirty = true` so subsequent calls
/// re-materialize cleanly.
struct MaterializeGuard<'a> {
    doc: &'a mut IncrementalDoc,
    armed: bool,
}

impl MaterializeGuard<'_> {
    #[inline]
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for MaterializeGuard<'_> {
    fn drop(&mut self) {
        if self.armed && std::thread::panicking() {
            self.doc.html_materialized = false;
            self.doc.indexes.footnotes.footer_dirty = true;
        }
    }
}

const _: () = {
    fn assert_static<T: 'static>() {}
    let _ = assert_static::<IncrementalDoc>;
    let _ = assert_static::<IncrementalSnapshot>;
};

impl IncrementalDoc {
    /// Parses `source` into an [`IncrementalDoc`] with strictly **lazy** HTML
    /// (zero eager HTML rendering on cold open).
    ///
    /// # Errors
    /// Returns [`EditError::InputTooLarge`] if `source` exceeds
    /// `options.input_limit()` or `MAX_INPUT_BYTES`.
    pub fn parse(source: &str, options: Options) -> Result<Self, EditError> {
        check_input(source, &options).map_err(|e| EditError::InputTooLarge {
            len: e.len,
            limit: e.limit,
        })?;
        let config = IncConfig::analyze(&options);
        let mut doc = Self {
            lineage: Arc::new(0u8),
            options,
            config,
            root: BTreeRoot::empty(),
            indexes: GlobalIndexes::default(),
            scratch: FragmentScratch::new(),
            page_scratch: PageBuildScratch::default(),
            window_buf: String::new(),
            render_buf: String::new(),
            ref_obs_buf: RefLabelBuf::default(),
            prologue: PrologueState::default(),
            fallback: None,
            revision: 0,
            html_materialized: false,
            stale_html_pages: Arc::new(HashSet::new()),
            stale_html_from_leaf: usize::MAX,
            fresh_after_stale: Arc::new(HashSet::new()),
            orphan_html_base: None,
            orphan_html_base_utf16: 0,
            next_page_id: 1,
            #[cfg(test)]
            test_html_limit: None,
            #[cfg(test)]
            last_edit_probes: 0,
            #[cfg(test)]
            last_edit_probed_bytes: 0,
            #[cfg(test)]
            last_edit_streaming_suffix_bytes: 0,
            #[cfg(test)]
            last_edit_index_work: 0,
        };
        if doc.config.incremental_enabled {
            doc.build_incremental_from_source(source)?;
        } else {
            doc.build_fallback_from_source(source);
        }
        Ok(doc)
    }

    /// Current monotonic revision number.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Verifies that `base_revision` matches the document's current revision.
    ///
    /// # Errors
    /// Returns [`EditError::RevisionMismatch`] when `base_revision != self.revision()`.
    pub fn apply_patch_check(&self, base_revision: u64) -> Result<(), EditError> {
        if base_revision != self.revision {
            return Err(EditError::RevisionMismatch {
                expected: self.revision,
                found: base_revision,
            });
        }
        Ok(())
    }

    /// Total source bytes currently held by this document.
    #[must_use]
    pub fn source_bytes(&self) -> usize {
        match &self.fallback {
            Some(fb) => fb.source.len(),
            None => self.root.total_bytes(),
        }
    }

    /// Total UTF-16 code units of the current source.
    #[must_use]
    pub fn utf16_len(&self) -> usize {
        match &self.fallback {
            Some(fb) => fb.utf16_len,
            None => self.root.total_utf16(),
        }
    }

    /// Total top-level blocks in the current document.
    #[must_use]
    pub fn block_count(&self) -> usize {
        match &self.fallback {
            Some(fb) => fb.blocks,
            None => self.root.total_blocks(),
        }
    }

    /// Number of persistent `BlockPage` leaves in the B-tree (`0` for empty or
    /// fallback documents).
    #[must_use]
    pub fn page_count(&self) -> usize {
        if self.fallback.is_some() {
            0
        } else {
            self.root.page_count()
        }
    }

    /// Materializes the complete source text of the document.
    #[must_use]
    pub fn source(&self) -> String {
        match &self.fallback {
            Some(fb) => fb.source.to_string(),
            None => self.root.collect_source(),
        }
    }

    /// Diagnostic estimate of unique live heap bytes owned by this document
    /// (counting `Arc` inner headers, aligned B-tree node layouts, `BlockPage`s,
    /// cached HTML, footer storage, and global index capacities).
    #[must_use]
    pub fn unique_live_bytes(&self) -> usize {
        self.unique_live_bytes_with_snapshots(&[])
    }

    /// Diagnostic estimate of unique live heap bytes across `self` and
    /// `snapshots` (deduplicating shared `Arc` nodes and pages).
    #[must_use]
    pub fn unique_live_bytes_with_snapshots(&self, snapshots: &[&IncrementalSnapshot]) -> usize {
        let mut seen_nodes = HashSet::new();
        let mut seen_pages = HashSet::new();
        let mut total = self
            .root
            .unique_live_bytes(&mut seen_nodes, &mut seen_pages);
        total += self.indexes.heap_bytes();
        if self.stale_html_pages.capacity() > 0 {
            total += self.stale_html_pages.capacity() * (std::mem::size_of::<PageId>() + 8);
        }
        if self.fresh_after_stale.capacity() > 0 {
            total += self.fresh_after_stale.capacity() * (std::mem::size_of::<PageId>() + 8);
        }
        let mut seen_fb_arcs: HashSet<usize> = HashSet::new();
        let mut add_fb = |fb: &FallbackState| -> usize {
            let mut b = 0usize;
            if seen_fb_arcs.insert(Arc::as_ptr(&fb.source) as *const u8 as usize) {
                b += 2 * std::mem::size_of::<usize>() + fb.source.len();
            }
            if seen_fb_arcs.insert(Arc::as_ptr(&fb.problems) as *const Problem as usize) {
                b += 2 * std::mem::size_of::<usize>()
                    + fb.problems.len() * std::mem::size_of::<Problem>();
                for p in fb.problems.iter() {
                    b += p.message.capacity();
                }
            }
            if let Some(h) = &fb.cached_html {
                if seen_fb_arcs.insert(Arc::as_ptr(h) as *const u8 as usize) {
                    b += 2 * std::mem::size_of::<usize>() + h.len();
                }
            }
            b
        };
        if let Some(fb) = &self.fallback {
            total += add_fb(fb);
        }
        if let Some(oh) = &self.orphan_html_base {
            total += 2 * std::mem::size_of::<usize>() + oh.len();
        }
        for snap in snapshots {
            total += snap
                .root
                .unique_live_bytes(&mut seen_nodes, &mut seen_pages);
            if let Some(fb) = &snap.fallback {
                total += add_fb(fb);
            }
        }
        total
    }

    /// Takes an `O(1)` persistent snapshot (clones root `Arc`, NOT `GlobalIndexes`).
    #[must_use]
    pub fn snapshot(&self) -> IncrementalSnapshot {
        IncrementalSnapshot {
            lineage: Arc::clone(&self.lineage),
            root: self.root.clone(),
            prologue: self.prologue,
            fallback: self.fallback.clone(),
            stale_html_pages: if self.stale_html_pages.is_empty() {
                None
            } else {
                Some(Arc::clone(&self.stale_html_pages))
            },
            stale_html_from_leaf: self.stale_html_from_leaf,
            fresh_after_stale: if self.fresh_after_stale.is_empty() {
                None
            } else {
                Some(Arc::clone(&self.fresh_after_stale))
            },
            next_page_id: self.next_page_id,
            snapshot_revision: self.revision,
        }
    }

    /// Restores `self` to `snap`, resyncing `GlobalIndexes` from `snap.root`
    /// and advancing `self.revision` monotonically so any patch check against
    /// the abandoned pre-restore branch is rejected.
    ///
    /// # Errors
    /// Returns [`EditError::ForeignSnapshot`] without mutating `self` if `snap`
    /// was created from a different [`IncrementalDoc`] lineage.
    pub fn restore(&mut self, snap: &IncrementalSnapshot) -> Result<(), EditError> {
        if !Arc::ptr_eq(&self.lineage, &snap.lineage) {
            return Err(EditError::ForeignSnapshot);
        }
        // Build all new state into locals BEFORE mutating `self` so a panic
        // during `rebuild_from_tree` leaves `self` completely untouched.
        let new_root = snap.root.clone();
        let new_fallback = snap.fallback.clone();
        let new_stale_html_pages = snap
            .stale_html_pages
            .as_ref()
            .map_or_else(|| Arc::new(HashSet::new()), Arc::clone);
        let new_fresh_after_stale = snap
            .fresh_after_stale
            .as_ref()
            .map_or_else(|| Arc::new(HashSet::new()), Arc::clone);
        let (new_indexes, new_html_materialized) = if new_fallback.is_none() {
            let mut indexes = GlobalIndexes::default();
            indexes.rebuild_from_tree(
                &new_root,
                self.config.heading_ext_idx.is_some(),
                self.config.footnote_ext_idx.is_some(),
            );
            (Some(indexes), false)
        } else {
            let mat = new_fallback
                .as_ref()
                .is_some_and(|fb| fb.cached_html.is_some());
            (None, mat)
        };

        self.root = new_root;
        self.prologue = snap.prologue;
        self.fallback = new_fallback;
        self.stale_html_pages = new_stale_html_pages;
        self.stale_html_from_leaf = snap.stale_html_from_leaf;
        self.fresh_after_stale = new_fresh_after_stale;
        // Keep `next_page_id` strictly monotonic so restored/branched edits
        // never reuse a `PageId` from an abandoned branch.
        self.next_page_id = self.next_page_id.max(snap.next_page_id);
        self.revision = self.revision.saturating_add(1);
        self.orphan_html_base = None;
        self.orphan_html_base_utf16 = 0;
        if let Some(indexes) = new_indexes {
            self.indexes = indexes;
        }
        self.html_materialized = new_html_materialized;
        Ok(())
    }

    /// Returns all parse and footnote problems in document order.
    #[must_use]
    pub fn problems(&self) -> Vec<Problem> {
        if let Some(fb) = &self.fallback {
            return fb.problems.to_vec();
        }
        let mut out = Vec::new();
        let mut byte_off = 0usize;
        let has_fn = self.config.footnote_ext_idx.is_some();
        self.root.for_each_leaf(&mut |page| {
            for p in &page.problems {
                out.push(Problem::new(
                    p.message.to_string(),
                    p.span.to_span(byte_off),
                ));
            }
            if has_fn {
                self.indexes
                    .footnotes
                    .push_broken_ref_problems(page, byte_off, &mut out);
            }
            byte_off += page.src.len();
        });
        sort_problems(&mut out);
        out
    }

    /// Renders and returns the full HTML of the document, materializing and
    /// caching any uncached pages so subsequent [`apply_edit_eager`](Self::apply_edit_eager)
    /// calls start from an established materialized HTML base.
    ///
    /// Panics if the rendered HTML length overflows `usize` (or a configured
    /// HTML byte limit); use [`try_html`](Self::try_html) for fallible rendering.
    #[must_use]
    pub fn html(&mut self) -> String {
        self.render_html()
    }

    /// Alias for [`html`](Self::html).
    ///
    /// Panics if the rendered HTML length overflows `usize`; use
    /// [`try_html`](Self::try_html) for fallible rendering.
    #[must_use]
    pub fn render_html(&mut self) -> String {
        self.try_html().expect("rendered HTML length overflowed")
    }

    /// Fallible version of [`html`](Self::html) that propagates
    /// [`EditError::HtmlLengthOverflow`] instead of panicking or truncating.
    ///
    /// # Errors
    /// Returns [`EditError::HtmlLengthOverflow`] if checked `u64`/`usize` HTML
    /// byte-length arithmetic overflows.
    pub fn try_html(&mut self) -> Result<String, EditError> {
        if let Some(fb) = &self.fallback {
            if let Some(h) = &fb.cached_html {
                let _ = self.check_html_total_len(h.len() as u64, 0)?;
                return Ok(h.to_string());
            }
            let parsed = parse_with(&fb.source, &self.options);
            let rendered = zmark_core::basic_html::render_with(&parsed, &self.options);
            let _ = self.check_html_total_len(rendered.len() as u64, 0)?;
            let arc: Arc<str> = Arc::from(rendered.as_str());
            let utf16 = utf16_len_u64(&arc);
            if let Some(fb) = &mut self.fallback {
                fb.cached_html = Some(arc);
                fb.cached_html_utf16 = utf16;
            }
            self.html_materialized = true;
            return Ok(rendered);
        }
        if self.config.footnote_ext_idx.is_some() && self.indexes.footnotes.has_orphans() {
            if let Some(cached) = &self.orphan_html_base {
                let _ = self.check_html_total_len(cached.len() as u64, 0)?;
                return Ok(cached.to_string());
            }
            let full_src = self.root.collect_source();
            let parsed = parse_with(&full_src, &self.options);
            let rendered = zmark_core::basic_html::render_with(&parsed, &self.options);
            let _ = self.check_html_total_len(rendered.len() as u64, 0)?;
            let arc: Arc<str> = Arc::from(rendered.as_str());
            self.orphan_html_base_utf16 = utf16_len_u64(&arc);
            self.orphan_html_base = Some(arc);
            self.html_materialized = true;
            return Ok(rendered);
        }
        self.materialize_all_html()?;
        let footer_bytes = if self.config.footnote_ext_idx.is_some() {
            self.indexes.footnotes.footer_byte_len()
        } else {
            0
        };
        let cap = self.check_html_total_len(self.root.total_html_bytes(), footer_bytes)?;
        let mut out = String::with_capacity(cap);
        self.root.for_each_leaf(&mut |page| {
            if let Some(h) = &page.cached_body_html {
                out.push_str(h);
            }
        });
        if footer_bytes > 0 {
            self.indexes.footnotes.append_cached_footer_into(&mut out)?;
        }
        Ok(out)
    }

    /// Renders ONLY the pages intersecting top-level block range `blocks`
    /// on demand (lazy viewport rendering).
    ///
    /// When the document is in conservative fallback mode or contains
    /// overwritten orphan footnotes (which render inline via the full oracle),
    /// conservatively returns the full rendered HTML.
    ///
    /// Panics if the rendered HTML length overflows `usize`; use
    /// [`try_render_block_range`](Self::try_render_block_range) for fallible rendering.
    #[must_use]
    pub fn render_block_range(&mut self, blocks: Range<usize>) -> String {
        self.try_render_block_range(blocks)
            .expect("rendered HTML length overflowed")
    }

    /// Fallible version of [`render_block_range`](Self::render_block_range)
    /// that propagates [`EditError::HtmlLengthOverflow`] instead of panicking
    /// or dropping errors.
    ///
    /// # Errors
    /// Returns [`EditError::HtmlLengthOverflow`] if checked `u64`/`usize` HTML
    /// byte-length arithmetic overflows.
    pub fn try_render_block_range(&mut self, blocks: Range<usize>) -> Result<String, EditError> {
        if blocks.start >= blocks.end {
            return Ok(String::new());
        }
        if self.fallback.is_some()
            || (self.config.footnote_ext_idx.is_some() && self.indexes.footnotes.has_orphans())
        {
            return self.try_html();
        }
        let total_blocks = self.root.total_blocks();
        if blocks.start >= total_blocks {
            return Ok(String::new());
        }
        let end_clamped = blocks.end.min(total_blocks);
        let page_count = self.root.page_count();
        let mut out = String::new();
        let mut cur_block = 0usize;
        for leaf_idx in 0..page_count {
            let (page_blocks, is_dirty) = {
                let (page, _, _, _, _, _) = self.root.get_leaf_with_offsets(leaf_idx).unwrap();
                (
                    page.top_blocks as usize,
                    self.is_leaf_html_dirty(leaf_idx, page),
                )
            };
            let page_end_block = cur_block + page_blocks;
            if page_end_block > blocks.start && cur_block < end_clamped {
                if is_dirty {
                    if self.config.footnote_ext_idx.is_some() {
                        self.indexes
                            .footnotes
                            .ensure_numbering_through_leaf(&self.root, leaf_idx);
                    }
                    let _ = self.render_and_cache_leaf(leaf_idx)?;
                }
                let page_html =
                    self.root
                        .get_leaf_with_offsets(leaf_idx)
                        .and_then(|(page, _, _, _, _, _)| {
                            page.cached_body_html.as_ref().map(Arc::clone)
                        });
                if let Some(h) = page_html {
                    let next_len = checked_add_u64(out.len() as u64, h.len() as u64)?;
                    let _ = self.check_html_total_len(next_len, 0)?;
                    out.push_str(&h);
                }
            }
            cur_block = page_end_block;
            if cur_block >= end_clamped {
                break;
            }
        }
        Ok(out)
    }

    #[inline]
    fn is_leaf_html_dirty(&self, leaf_idx: usize, page: &BlockPage) -> bool {
        page.cached_body_html.is_none()
            || self.stale_html_pages.contains(&page.id)
            || (leaf_idx >= self.stale_html_from_leaf && !self.fresh_after_stale.contains(&page.id))
    }

    /// Applies a UTF-8 byte-range delta edit eagerly: renders all dirty pages
    /// (and dirty footer) and returns exact revisioned [`HtmlSplice`]s.
    ///
    /// # Errors
    /// Returns [`EditError`] and leaves `self` completely unchanged on invalid
    /// bounds, non-UTF-8 boundary, input limit, or HTML length overflow.
    pub fn apply_edit_eager(
        &mut self,
        byte_range: Range<usize>,
        inserted: &str,
    ) -> Result<EagerEditReport, EditError> {
        self.apply_edit_byte_impl(byte_range, inserted, true, None)
            .map(|r| match r {
                EditOutcome::Eager(e) => e,
                EditOutcome::Lazy(_) => unreachable!(),
            })
    }

    /// Internal hook for `zmark-ffi` to drain host-extension / highlighter error
    /// latches immediately after base HTML materialization and before parsing
    /// the new revision, without bypassing edit validation or atomic rollback.
    #[doc(hidden)]
    pub fn apply_edit_eager_with_base_hook(
        &mut self,
        byte_range: Range<usize>,
        inserted: &str,
        on_base_materialized: &mut dyn FnMut(),
    ) -> Result<EagerEditReport, EditError> {
        self.apply_edit_byte_impl(byte_range, inserted, true, Some(on_base_materialized))
            .map(|r| match r {
                EditOutcome::Eager(e) => e,
                EditOutcome::Lazy(_) => unreachable!(),
            })
    }

    /// Applies a UTF-16 code-unit delta edit eagerly.
    ///
    /// # Errors
    /// Returns [`EditError`] and leaves `self` completely unchanged on invalid
    /// bounds, surrogate-pair split, input limit, or HTML length overflow.
    pub fn apply_edit_utf16_eager(
        &mut self,
        utf16_range: Range<usize>,
        inserted: &str,
    ) -> Result<EagerEditReport, EditError> {
        let byte_range = self.utf16_range_to_bytes(utf16_range)?;
        self.apply_edit_eager(byte_range, inserted)
    }

    /// Internal hook for `zmark-ffi` UTF-16 eager edits; validates UTF-16
    /// bounds and surrogate boundaries before any materialization occurs.
    #[doc(hidden)]
    pub fn apply_edit_utf16_eager_with_base_hook(
        &mut self,
        utf16_range: Range<usize>,
        inserted: &str,
        on_base_materialized: &mut dyn FnMut(),
    ) -> Result<EagerEditReport, EditError> {
        let byte_range = self.utf16_range_to_bytes(utf16_range)?;
        self.apply_edit_eager_with_base_hook(byte_range, inserted, on_base_materialized)
    }

    /// Applies a UTF-8 byte-range delta edit lazily (no HTML rendering;
    /// callers render visible viewports via [`render_block_range`](Self::render_block_range)).
    ///
    /// # Errors
    /// Returns [`EditError`] and leaves `self` completely unchanged on invalid
    /// bounds, non-UTF-8 boundary, or input limit.
    pub fn apply_edit_lazy(
        &mut self,
        byte_range: Range<usize>,
        inserted: &str,
    ) -> Result<LazyInvalidation, EditError> {
        self.apply_edit_byte_impl(byte_range, inserted, false, None)
            .map(|r| match r {
                EditOutcome::Lazy(l) => l,
                EditOutcome::Eager(_) => unreachable!(),
            })
    }

    /// Applies a UTF-16 code-unit delta edit lazily.
    ///
    /// # Errors
    /// Returns [`EditError`] and leaves `self` completely unchanged on invalid
    /// bounds, surrogate-pair split, or input limit.
    pub fn apply_edit_utf16_lazy(
        &mut self,
        utf16_range: Range<usize>,
        inserted: &str,
    ) -> Result<LazyInvalidation, EditError> {
        let byte_range = self.utf16_range_to_bytes(utf16_range)?;
        self.apply_edit_lazy(byte_range, inserted)
    }

    // -----------------------------------------------------------------------
    // Internal validation & coordinate conversion
    // -----------------------------------------------------------------------

    fn validate_byte_edit(
        &self,
        byte_range: &Range<usize>,
        inserted: &str,
    ) -> Result<usize, EditError> {
        let total = self.source_bytes();
        if byte_range.start > byte_range.end || byte_range.end > total {
            return Err(EditError::OutOfBounds {
                start: byte_range.start,
                end: byte_range.end,
                len: total,
            });
        }
        self.check_utf8_boundary(byte_range.start)?;
        if byte_range.end != byte_range.start {
            self.check_utf8_boundary(byte_range.end)?;
        }
        let deleted = byte_range.end - byte_range.start;
        let new_len = total
            .checked_sub(deleted)
            .and_then(|v| v.checked_add(inserted.len()))
            .ok_or(EditError::InputTooLarge {
                len: usize::MAX,
                limit: MAX_INPUT_BYTES,
            })?;
        #[allow(clippy::unnecessary_min_or_max)]
        let limit = self
            .options
            .input_limit()
            .map_or(MAX_INPUT_BYTES, |l| l.min(MAX_INPUT_BYTES));
        if new_len > limit {
            return Err(EditError::InputTooLarge {
                len: new_len,
                limit,
            });
        }
        Ok(new_len)
    }

    fn check_utf8_boundary(&self, byte_off: usize) -> Result<(), EditError> {
        if let Some(fb) = &self.fallback {
            if fb.source.is_char_boundary(byte_off) {
                return Ok(());
            }
            return Err(EditError::InvalidUtf8Boundary { offset: byte_off });
        }
        if byte_off == 0 || byte_off == self.root.total_bytes() {
            return Ok(());
        }
        if let Some((_, page_start, page)) = self.root.find_by_byte(byte_off) {
            let rel = byte_off - page_start;
            if page.src.is_char_boundary(rel) {
                return Ok(());
            }
        }
        Err(EditError::InvalidUtf8Boundary { offset: byte_off })
    }

    fn utf16_range_to_bytes(&self, utf16_range: Range<usize>) -> Result<Range<usize>, EditError> {
        let total_u16 = self.utf16_len();
        if utf16_range.start > utf16_range.end || utf16_range.end > total_u16 {
            return Err(EditError::OutOfBounds {
                start: utf16_range.start,
                end: utf16_range.end,
                len: total_u16,
            });
        }
        let start = self.utf16_offset_to_byte(utf16_range.start)?;
        let end = if utf16_range.end == utf16_range.start {
            start
        } else {
            self.utf16_offset_to_byte(utf16_range.end)?
        };
        Ok(start..end)
    }

    fn utf16_offset_to_byte(&self, utf16_off: usize) -> Result<usize, EditError> {
        if let Some(fb) = &self.fallback {
            return utf16_to_byte(&fb.source, utf16_off)
                .ok_or(EditError::InvalidUtf16SurrogateBoundary { offset: utf16_off });
        }
        if utf16_off == 0 {
            return Ok(0);
        }
        if utf16_off == self.root.total_utf16() {
            return Ok(self.root.total_bytes());
        }
        let Some((_, page_byte_start, page_u16_start, page)) = self.root.find_by_utf16(utf16_off)
        else {
            return Err(EditError::OutOfBounds {
                start: utf16_off,
                end: utf16_off,
                len: self.root.total_utf16(),
            });
        };
        let rel_u16 = utf16_off - page_u16_start;
        let rel_byte = utf16_to_byte(&page.src, rel_u16)
            .ok_or(EditError::InvalidUtf16SurrogateBoundary { offset: utf16_off })?;
        Ok(page_byte_start + rel_byte)
    }

    // -----------------------------------------------------------------------
    // Cold-open / full rebuild builders
    // -----------------------------------------------------------------------

    fn alloc_page_id(next_page_id: &mut u64) -> PageId {
        let id = PageId(*next_page_id);
        *next_page_id += 1;
        id
    }

    fn build_fallback_from_source(&mut self, source: &str) {
        let parsed = parse_with(source, &self.options);
        let blocks = parsed.arena.children(parsed.root).len();
        self.fallback = Some(FallbackState {
            source: Arc::from(source),
            utf16_len: utf16_len(source),
            blocks,
            problems: Arc::from(parsed.problems),
            cached_html: None,
            cached_html_utf16: 0,
        });
        self.root = BTreeRoot::empty();
        self.indexes = GlobalIndexes::default();
        self.stale_html_pages = Arc::new(HashSet::new());
        self.stale_html_from_leaf = usize::MAX;
        self.fresh_after_stale = Arc::new(HashSet::new());
        self.html_materialized = false;
    }

    fn maybe_trim_scratch(&mut self) {
        self.scratch.trim_to_normal();
        self.page_scratch.trim_to_normal();
        if self.window_buf.capacity() > 32 * 1024 {
            self.window_buf = String::new();
        }
        if self.render_buf.capacity() > 32 * 1024 {
            self.render_buf = String::new();
        }
        self.ref_obs_buf.trim_to_normal();
        if self.stale_html_pages.len() * 4 < self.stale_html_pages.capacity()
            && self.stale_html_pages.capacity() > 64
        {
            if let Some(set) = Arc::get_mut(&mut self.stale_html_pages) {
                set.shrink_to_fit();
            }
        }
        if self.fresh_after_stale.len() * 4 < self.fresh_after_stale.capacity()
            && self.fresh_after_stale.capacity() > 64
        {
            if let Some(set) = Arc::get_mut(&mut self.fresh_after_stale) {
                set.shrink_to_fit();
            }
        }
    }

    /// Single-pass cold-open / full-rebuild builder in `Mode::Incremental`:
    /// ONE Phase-1 parse -> partition into 16..32-block pages -> global
    /// `LinkDefIndex` -> ONE Phase-2 inline pass per page slice -> `BTreeRoot`
    /// + `GlobalIndexes`, with strictly LAZY HTML (`cached_body_html = None`).
    fn build_incremental_from_source(&mut self, source: &str) -> Result<(), EditError> {
        self.prologue = PrologueState::detect(source, &self.config.delimiters);
        self.orphan_html_base = None;
        self.orphan_html_base_utf16 = 0;
        self.stale_html_pages = Arc::new(HashSet::new());
        self.stale_html_from_leaf = usize::MAX;
        self.fresh_after_stale = Arc::new(HashSet::new());
        self.html_materialized = false;
        if source.is_empty() {
            self.root = BTreeRoot::empty();
            self.indexes.rebuild_from_tree(
                &self.root,
                self.config.heading_ext_idx.is_some(),
                self.config.footnote_ext_idx.is_some(),
            );
            self.indexes.maybe_shrink(&self.root);
            self.maybe_trim_scratch();
            return Ok(());
        }

        let run_opts = self.options.begin_parse();
        let mut phase1 = parse_fragment_blocks(source, &run_opts, true, &mut self.scratch);

        // Partition top-level blocks into whole-line page ranges.
        let mut top_blocks: Vec<zmark_core::arena::NodeId> =
            phase1.arena.children(phase1.root).to_vec();
        let partitions = partition_top_blocks(
            source,
            &phase1.arena,
            &top_blocks,
            &phase1.defs,
            self.config.reaches_back,
        );

        // Assign PageIds and pre-build LinkDefIndex directly in document order.
        let page_ids: Vec<PageId> = (0..partitions.len())
            .map(|_| Self::alloc_page_id(&mut self.next_page_id))
            .collect();
        let mut per_page_defs: Vec<Arc<[LocalDef]>> = Vec::with_capacity(partitions.len());
        let mut page_def_starts: Vec<usize> = Vec::with_capacity(partitions.len());
        let mut def_cursor = 0usize;
        for part in &partitions {
            page_def_starts.push(def_cursor);
            self.page_scratch.tmp_local_defs.clear();
            while def_cursor < phase1.defs.len()
                && phase1.defs[def_cursor].span.start < part.byte_end
            {
                let d = &phase1.defs[def_cursor];
                normalize_label_into_buf(&d.def.label, &mut self.page_scratch.label_buf);
                let ord = self.page_scratch.tmp_local_defs.len() as u32;
                self.page_scratch.tmp_local_defs.push(LocalDef {
                    local_ordinal: ord,
                    normalized_label: Arc::from(self.page_scratch.label_buf.as_str()),
                    destination: Arc::from(d.def.destination.as_ref()),
                    title: d.def.title.as_deref().map(Arc::from),
                });
                def_cursor += 1;
            }
            per_page_defs.push(if self.page_scratch.tmp_local_defs.is_empty() {
                Arc::from([])
            } else {
                self.page_scratch.tmp_local_defs.drain(..).collect()
            });
        }
        // Populate LinkDefIndex directly in document order (first-wins!).
        self.indexes.link_defs.defs_by_label.clear();
        self.indexes
            .link_defs
            .defs_by_label
            .reserve(phase1.defs.len());
        for (p_idx, defs) in per_page_defs.iter().enumerate() {
            let pid = page_ids[p_idx];
            for d in defs.iter() {
                self.indexes.link_defs.push_def_in_order(
                    Arc::clone(&d.normalized_label),
                    indexes::DefOcc {
                        key: (pid, d.local_ordinal),
                        destination: Arc::clone(&d.destination),
                        title: d.title.clone(),
                    },
                );
            }
        }

        // Run Phase-2 inline parsing per page slice in exact document order
        // sharing the document-wide reference-expansion budget and borrowing
        // definitions straight from `source` (`LocalBackedLinkDefs`)!
        let raw_defs = std::mem::take(&mut phase1.defs);
        let backed_defs = indexes::LocalBackedLinkDefs {
            global: &self.indexes.link_defs,
            src: source,
            first_page_id: page_ids[0],
            page_def_starts: &page_def_starts,
            raw_defs: &raw_defs,
        };
        let mut rem_budget = source.len().max(REFERENCE_EXPANSION_FLOOR);
        let mut per_page_problems: Vec<Vec<PageProblem>> = vec![Vec::new(); partitions.len()];
        let mut per_page_ref_labels: Vec<Arc<[Arc<str>]>> =
            (0..partitions.len()).map(|_| Arc::from([])).collect();
        let mut per_page_ref_exp: Vec<(u32, bool)> = vec![(0, false); partitions.len()];
        let mut obs_buf = std::mem::take(&mut self.ref_obs_buf);

        // Assign any block-level problems by their tagged block index.
        for (blk_idx, prob) in std::mem::take(&mut phase1.block_problems) {
            if let Some(p_idx) = partitions
                .iter()
                .position(|part| blk_idx >= part.block_start && blk_idx < part.block_end)
            {
                let base = partitions[p_idx].byte_start;
                let max_len = partitions[p_idx].byte_end - base;
                per_page_problems[p_idx].push(PageProblem {
                    message: prob.message.into_boxed_str(),
                    span: RelSpan::new(
                        prob.span.start.saturating_sub(base).min(max_len) as u32,
                        prob.span.end.saturating_sub(base).min(max_len) as u32,
                    ),
                });
            }
        }

        for (p_idx, part) in partitions.iter().enumerate() {
            if part.block_start == part.block_end {
                continue;
            }
            obs_buf.clear();
            let (probs, spent, capped) = parse_fragment_inlines_range(
                &mut phase1,
                part.block_start..part.block_end,
                &backed_defs,
                rem_budget,
                Some(&mut obs_buf),
                &run_opts,
                &mut self.scratch,
            );
            rem_budget = rem_budget.saturating_sub(spent);
            per_page_ref_exp[p_idx] = (spent.min(u32::MAX as usize) as u32, capped);
            per_page_ref_labels[p_idx] = dedup_labels(&mut obs_buf, None);
            let base = part.byte_start;
            let max_len = part.byte_end - base;
            for (_, prob) in probs {
                per_page_problems[p_idx].push(PageProblem {
                    message: prob.message.into_boxed_str(),
                    span: RelSpan::new(
                        prob.span.start.saturating_sub(base).min(max_len) as u32,
                        prob.span.end.saturating_sub(base).min(max_len) as u32,
                    ),
                });
            }
        }
        self.ref_obs_buf = obs_buf;
        phase1.finish_text_maps(&mut self.scratch);

        // Run block-local post-processing passes (`autolink`, `smart_typography`) ONCE,
        // skipping any pass whose `text_marks` cannot appear in `source`.
        if !self.config.window_passes.is_empty() {
            let mut pass_problems = Vec::new();
            let mut ran_any_pass = false;
            let exts = run_opts.extensions();
            for &ext_idx in &self.config.window_passes {
                if !window_pass_may_match(exts[ext_idx].text_marks(), source) {
                    continue;
                }
                ran_any_pass = true;
                exts[ext_idx].post_process(&mut TreeCtx::new(
                    &mut phase1.arena,
                    phase1.root,
                    source,
                    &run_opts,
                    &mut pass_problems,
                ));
            }
            if ran_any_pass {
                for prob in pass_problems {
                    if let Some(p_idx) = partitions.iter().position(|part| {
                        prob.span.start >= part.byte_start && prob.span.start < part.byte_end
                    }) {
                        let base = partitions[p_idx].byte_start;
                        let max_len = partitions[p_idx].byte_end - base;
                        per_page_problems[p_idx].push(PageProblem {
                            message: prob.message.into_boxed_str(),
                            span: RelSpan::new(
                                prob.span.start.saturating_sub(base).min(max_len) as u32,
                                prob.span.end.saturating_sub(base).min(max_len) as u32,
                            ),
                        });
                    }
                }
                top_blocks.clear();
                top_blocks.extend_from_slice(phase1.arena.children(phase1.root));
            }
        }

        // Convert each page slice into a compact `BlockPage` (LAZY HTML!).
        let extract_headings = self.config.heading_ext_idx.is_some();
        let extract_footnotes = self.config.footnote_ext_idx.is_some();
        let last_p = partitions.len().saturating_sub(1);
        let mut pages: Vec<Arc<BlockPage>> = Vec::with_capacity(partitions.len());

        for (p_idx, part) in partitions.iter().enumerate() {
            let slice = &source[part.byte_start..part.byte_end];
            let src_arc: Arc<str> = Arc::from(slice);
            let block_slice = &top_blocks[part.block_start..part.block_end];
            let page_arena = PageArena::from_core_blocks(
                &phase1.arena,
                block_slice,
                part.byte_start,
                slice,
                &mut self.page_scratch,
            );
            let first_block_start = block_slice
                .first()
                .map(|&id| phase1.arena.span(id).start.saturating_sub(part.byte_start));
            let first_block_line_offset = compute_first_block_line_offset(slice, first_block_start);
            let (last_block_span_end, last_block_tail_continues, last_block_is_paragraph) =
                match block_slice.last() {
                    Some(&last_id) => {
                        let end = phase1
                            .arena
                            .span(last_id)
                            .end
                            .saturating_sub(part.byte_start)
                            .min(slice.len()) as u32;
                        let kind = phase1.arena.kind(last_id);
                        (
                            end,
                            block_tail_continues(kind),
                            matches!(kind, Node::Paragraph),
                        )
                    }
                    None => (0, false, false),
                };
            let starts_with_prologue = block_slice.first().is_some_and(|&id| {
                matches!(phase1.arena.kind(id), Node::Extension(ext) if ext.kind == "front_matter")
            });
            let ends_blank = ends_with_blank_line(slice);
            let is_last_page = p_idx == last_p;
            let last_block_unclosed = if is_last_page {
                phase1.last_block_unclosed
            } else {
                // Non-final partitions only cut between closed top-level blocks,
                // unless the last block can continue across blank lines or
                // reached the page end without a separating blank line.
                !ends_blank
                    || last_block_tail_continues
                    || (block_slice.is_empty() && !ends_blank)
                    || (!block_slice.is_empty() && (last_block_span_end as usize) >= slice.len())
            };
            let has_open_definition_tail = if is_last_page {
                phase1.has_open_definition_tail
            } else {
                false
            };

            let mut summary = PageSummary {
                defs: std::mem::replace(&mut per_page_defs[p_idx], Arc::from([])),
                candidate_ref_labels: std::mem::replace(
                    &mut per_page_ref_labels[p_idx],
                    Arc::from([]),
                ),
                headings: Box::default(),
                fn_defs: Box::default(),
                fn_refs: Box::default(),
            };
            extract_page_ast_summary(
                &page_arena,
                slice,
                extract_headings,
                extract_footnotes,
                &mut summary,
                None,
                &mut self.page_scratch,
            );
            let (ref_exp, ref_capped) = per_page_ref_exp[p_idx];
            pages.push(Arc::new(BlockPage {
                id: page_ids[p_idx],
                src: src_arc,
                utf16_len: utf16_len(slice) as u32,
                top_blocks: block_slice.len() as u32,
                first_block_line_offset,
                ends_with_blank_line: ends_blank,
                last_block_unclosed,
                last_block_span_end,
                last_block_tail_continues,
                last_block_is_paragraph,
                starts_with_prologue,
                has_open_definition_tail,
                arena: page_arena,
                problems: std::mem::take(&mut per_page_problems[p_idx]),
                ref_expansion_bytes: ref_exp,
                ref_capped,
                summary,
                cached_body_html: None,
                cached_body_html_utf16: 0,
            }));
        }

        // Reclaim monolithic Arena buffers into scratch, then trim oversized
        // cold-open peak allocations back to steady-state budgets.
        self.scratch.keep_arena(phase1.arena);

        self.root = BTreeRoot::from_pages(pages)?;
        // `defs_by_label` was already populated in document order above; skip
        // rebuilding it a second time!
        self.indexes
            .rebuild_from_tree_ex(&self.root, extract_headings, extract_footnotes, true);
        self.maybe_trim_scratch();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // HTML materialization helpers
    // -----------------------------------------------------------------------

    fn check_html_total_len(&self, body_bytes: u64, footer_bytes: u64) -> Result<usize, EditError> {
        let total = body_bytes
            .checked_add(footer_bytes)
            .ok_or(EditError::HtmlLengthOverflow)?;
        #[cfg(test)]
        if let Some(limit) = self.test_html_limit {
            if total > limit {
                return Err(EditError::HtmlLengthOverflow);
            }
        }
        usize::try_from(total).map_err(|_| EditError::HtmlLengthOverflow)
    }

    fn render_and_cache_leaf(&mut self, leaf_idx: usize) -> Result<Arc<str>, EditError> {
        let (page, pid) = {
            let (p, _, _, _, _, _) = self.root.get_leaf_with_offsets(leaf_idx).unwrap();
            (Arc::clone(p), p.id)
        };
        let html = self.render_page_body(&page);
        // Drop local Arc BEFORE `set_leaf_html` so `Arc::make_mut` mutates in
        // place with ZERO `BlockPage` clone whenever no snapshot shares `page`!
        drop(page);
        self.root.set_leaf_html(leaf_idx, Arc::clone(&html))?;
        if !self.stale_html_pages.is_empty() {
            Arc::make_mut(&mut self.stale_html_pages).remove(&pid);
        }
        if leaf_idx >= self.stale_html_from_leaf {
            Arc::make_mut(&mut self.fresh_after_stale).insert(pid);
        }
        Ok(html)
    }

    fn render_page_body(&mut self, page: &BlockPage) -> Arc<str> {
        if page.try_render_body_html_direct(
            self.config.heading_ext_idx,
            &self.config.heading_id_prefix,
            self.config.footnote_ext_idx,
            &self.config.footnote_id_prefix,
            self.config.has_strikethrough,
            self.config.has_tables,
            self.config.tasklist_ext_idx,
            &self.indexes.headings,
            &self.indexes.footnotes,
            &mut self.page_scratch.direct_steps,
            &mut self.render_buf,
        ) {
            return Arc::from(self.render_buf.as_str());
        }
        let heading_by_node = if self.config.heading_ext_idx.is_some() {
            self.indexes.headings.slugs_by_node_for_page(page)
        } else {
            Vec::new()
        };
        let fn_ref_overrides = if self.config.footnote_ext_idx.is_some() {
            self.indexes.footnotes.ref_overrides_for_page(page)
        } else {
            Vec::new()
        };
        let fn_overrides = FootnoteRenderOverrides {
            refs_by_node: &fn_ref_overrides,
            defs_by_node: &[],
            headings_by_node: &heading_by_node,
        };
        page.render_body_html(
            &self.options,
            self.config.heading_ext_idx,
            &self.config.heading_id_prefix,
            &fn_overrides,
            &mut self.scratch,
            &mut self.page_scratch.mat_stack,
            &mut self.render_buf,
        )
    }

    fn ensure_footer_materialized(
        &mut self,
        out_opt: Option<&mut String>,
    ) -> Result<(), EditError> {
        if self.config.footnote_ext_idx.is_none() || self.indexes.footnotes.has_orphans() {
            return Ok(());
        }
        self.indexes.footnotes.ensure_footer_materialized(
            &self.options,
            &self.config.footnote_id_prefix,
            self.config.heading_ext_idx,
            &self.config.heading_id_prefix,
            &self.indexes.headings,
            &self.indexes.order,
            &self.root,
            &mut self.scratch,
            &mut self.page_scratch,
            out_opt,
        )
    }

    /// Materializes every uncached/stale page's body HTML and footer HTML,
    /// setting `self.html_materialized = true`.
    fn materialize_all_html(&mut self) -> Result<(), EditError> {
        if let Some(fb) = &self.fallback {
            if fb.cached_html.is_none() {
                let parsed = parse_with(&fb.source, &self.options);
                let rendered = zmark_core::basic_html::render_with(&parsed, &self.options);
                let _ = self.check_html_total_len(rendered.len() as u64, 0)?;
                let arc: Arc<str> = Arc::from(rendered);
                let utf16 = utf16_len_u64(&arc);
                let fb_mut = self.fallback.as_mut().unwrap();
                fb_mut.cached_html = Some(arc);
                fb_mut.cached_html_utf16 = utf16;
            }
            self.html_materialized = true;
            return Ok(());
        }
        if self.config.footnote_ext_idx.is_some() && self.indexes.footnotes.has_orphans() {
            if self.orphan_html_base.is_none() {
                let full_src = self.root.collect_source();
                let parsed = parse_with(&full_src, &self.options);
                let rendered = zmark_core::basic_html::render_with(&parsed, &self.options);
                let _ = self.check_html_total_len(rendered.len() as u64, 0)?;
                let arc: Arc<str> = Arc::from(rendered);
                self.orphan_html_base_utf16 = utf16_len_u64(&arc);
                self.orphan_html_base = Some(arc);
            }
            self.html_materialized = true;
            return Ok(());
        }
        let guard = MaterializeGuard {
            doc: self,
            armed: true,
        };
        if guard.doc.config.footnote_ext_idx.is_some() {
            guard
                .doc
                .indexes
                .footnotes
                .ensure_numbering_complete(&guard.doc.root);
        }
        if guard.doc.root.has_dirty_html()
            || !guard.doc.stale_html_pages.is_empty()
            || guard.doc.stale_html_from_leaf < guard.doc.root.page_count()
        {
            let n = guard.doc.root.page_count();
            for i in 0..n {
                let is_dirty = guard
                    .doc
                    .root
                    .get_leaf_with_offsets(i)
                    .is_some_and(|(p, _, _, _, _, _)| guard.doc.is_leaf_html_dirty(i, p));
                if is_dirty {
                    guard.doc.render_and_cache_leaf(i)?;
                }
            }
            if !guard.doc.stale_html_pages.is_empty() {
                if let Some(set) = Arc::get_mut(&mut guard.doc.stale_html_pages) {
                    set.clear();
                } else {
                    guard.doc.stale_html_pages = Arc::new(HashSet::new());
                }
            }
            guard.doc.stale_html_from_leaf = usize::MAX;
            if !guard.doc.fresh_after_stale.is_empty() {
                if let Some(set) = Arc::get_mut(&mut guard.doc.fresh_after_stale) {
                    set.clear();
                } else {
                    guard.doc.fresh_after_stale = Arc::new(HashSet::new());
                }
            }
        }
        guard.doc.ensure_footer_materialized(None)?;
        let footer_bytes = if guard.doc.config.footnote_ext_idx.is_some() {
            guard.doc.indexes.footnotes.footer_byte_len()
        } else {
            0
        };
        let _ = guard
            .doc
            .check_html_total_len(guard.doc.root.total_html_bytes(), footer_bytes)?;
        guard.doc.html_materialized = true;
        guard.disarm();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Core edit pipeline (eager & lazy)
    // -----------------------------------------------------------------------

    fn capture_checkpoint(&self, save_footer_cache: bool) -> RollbackCheckpoint {
        let (fn_numbering_deferred, fn_numbering_resume_leaf, fn_footer_dirty, fn_active_idx_dirty) =
            self.indexes.footnotes.deferred_state();
        let order_caps = self.indexes.order.caps();
        let link_def_caps = self.indexes.link_defs.caps();
        let heading_caps = self.indexes.headings.caps();
        let fn_caps = self.indexes.footnotes.footer_caps();
        let saved_footer_cache = if save_footer_cache {
            self.indexes.footnotes.snapshot_footer_cache()
        } else {
            None
        };
        RollbackCheckpoint {
            root: self.root.clone(),
            revision: self.revision,
            prologue: self.prologue,
            orphan_html_base: self.orphan_html_base.clone(),
            orphan_html_base_utf16: self.orphan_html_base_utf16,
            stale_html_pages: Arc::clone(&self.stale_html_pages),
            stale_html_from_leaf: self.stale_html_from_leaf,
            fresh_after_stale: Arc::clone(&self.fresh_after_stale),
            html_materialized: self.html_materialized,
            fn_numbering_deferred,
            fn_numbering_resume_leaf,
            fn_footer_dirty,
            fn_active_idx_dirty,
            order_caps,
            link_def_caps,
            heading_caps,
            fn_caps,
            saved_footer_cache,
        }
    }

    fn apply_edit_byte_impl(
        &mut self,
        byte_range: Range<usize>,
        inserted: &str,
        eager: bool,
        mut on_base_materialized: Option<&mut dyn FnMut()>,
    ) -> Result<EditOutcome, EditError> {
        // 1. Validate EVERYTHING before mutating any state (atomic rollback guarantee!).
        let new_total_bytes = self.validate_byte_edit(&byte_range, inserted)?;
        let base_revision = self.revision;

        // 2. Capture ONE O(1) rollback checkpoint BEFORE any fallible
        //    materialization and arm the RAII guard until final commit so an
        //    error OR panic/unwind at ANY stage restores exact pre-edit state!
        let did_materialize_base = eager && !self.html_materialized;
        let orig_fallback = self
            .fallback
            .as_ref()
            .map(|fb| (fb.clone(), self.revision, self.html_materialized));
        let orig_cp = self
            .fallback
            .is_none()
            .then(|| self.capture_checkpoint(did_materialize_base));
        let guard = EditRollbackGuard {
            doc: self,
            orig_cp,
            orig_fallback,
            armed: true,
        };

        // 3. Establish materialized HTML base before editing if eager mode was
        //    requested after a cold open, lazy edit, or snapshot restore.
        if did_materialize_base {
            if let Err(err) = guard.doc.materialize_all_html() {
                guard.rollback_on_err();
                return Err(err);
            }
            if let Some(hook) = on_base_materialized.as_mut() {
                hook();
            }
        }

        // 4. No-op edit fast path.
        if byte_range.is_empty() && inserted.is_empty() {
            let new_revision = guard.doc.revision;
            let fell_back_to_full = guard.doc.fallback.is_some();
            guard.disarm();
            return if eager {
                Ok(EditOutcome::Eager(EagerEditReport {
                    base_revision,
                    new_revision,
                    patches: Vec::new(),
                    footer_patch: None,
                    changed_spans: Vec::new(),
                    fell_back_to_full,
                }))
            } else {
                Ok(EditOutcome::Lazy(LazyInvalidation {
                    base_revision,
                    new_revision,
                    old_block_range: 0..0,
                    new_block_range: 0..0,
                    dirty_block_ranges: Vec::new(),
                    footer_dirty: false,
                    fell_back_to_full,
                }))
            };
        }

        // 5. Conservative fallback mode (`FullParse`, unknown hooks, highlighter, etc.).
        if guard.doc.fallback.is_some() {
            let res = guard
                .doc
                .apply_edit_fallback(byte_range, inserted, eager, base_revision);
            match res {
                Ok(outcome) => {
                    guard.disarm();
                    return Ok(outcome);
                }
                Err(err) => {
                    guard.rollback_on_err();
                    return Err(err);
                }
            }
        }

        // 6. Keep `guard.orig_cp` as the atomic rollback target via disjoint
        //    struct field borrows; only clone a separate `post_mat_root` when
        //    step 3 actually materialized HTML so the steady-state hot path
        //    pays ZERO extra `BTreeRoot` clones!
        let post_mat_root = did_materialize_base.then(|| guard.doc.root.clone());
        let old_root: &BTreeRoot = post_mat_root
            .as_ref()
            .unwrap_or_else(|| &guard.orig_cp.as_ref().unwrap().root);
        let old_had_orphans = guard.doc.config.footnote_ext_idx.is_some()
            && guard.doc.indexes.footnotes.has_orphans();
        let old_total_blocks = old_root.total_blocks();
        let old_body_html_len = match checked_u64_to_usize(old_root.total_html_bytes()) {
            Ok(v) => v,
            Err(err) => {
                drop(post_mat_root);
                guard.rollback_on_err();
                return Err(err);
            }
        };
        let old_body_html_utf16_len = match checked_u64_to_usize(old_root.total_html_utf16()) {
            Ok(v) => v,
            Err(err) => {
                drop(post_mat_root);
                guard.rollback_on_err();
                return Err(err);
            }
        };
        let old_footer_len = if guard.doc.config.footnote_ext_idx.is_some() && !old_had_orphans {
            match checked_u64_to_usize(guard.doc.indexes.footnotes.footer_byte_len()) {
                Ok(v) => v,
                Err(err) => {
                    drop(post_mat_root);
                    guard.rollback_on_err();
                    return Err(err);
                }
            }
        } else {
            0
        };
        let old_footer_utf16_len =
            if guard.doc.config.footnote_ext_idx.is_some() && !old_had_orphans {
                match checked_u64_to_usize(guard.doc.indexes.footnotes.footer_utf16_len()) {
                    Ok(v) => v,
                    Err(err) => {
                        drop(post_mat_root);
                        guard.rollback_on_err();
                        return Err(err);
                    }
                }
            } else {
                0
            };
        let old_total_html_len = if old_had_orphans {
            guard.doc.orphan_html_base.as_ref().map_or(0, |h| h.len())
        } else {
            match checked_add_usize(old_body_html_len, old_footer_len) {
                Ok(v) => v,
                Err(err) => {
                    drop(post_mat_root);
                    guard.rollback_on_err();
                    return Err(err);
                }
            }
        };
        let old_total_html_utf16_len = if old_had_orphans {
            match checked_u64_to_usize(guard.doc.orphan_html_base_utf16) {
                Ok(v) => v,
                Err(err) => {
                    drop(post_mat_root);
                    guard.rollback_on_err();
                    return Err(err);
                }
            }
        } else {
            match checked_add_usize(old_body_html_utf16_len, old_footer_utf16_len) {
                Ok(v) => v,
                Err(err) => {
                    drop(post_mat_root);
                    guard.rollback_on_err();
                    return Err(err);
                }
            }
        };

        // 7. Check if edit must take full incremental rebuild:
        //    - empty doc -> non-empty or non-empty -> empty
        //    - Boundary guards: whole-document unclaimed prologue, prologue touch,
        //      CRLF-vs-LF closer priority across both edit seams, or byte-0 BOM!
        let force_full = guard
            .doc
            .must_full_rebuild(&byte_range, inserted, new_total_bytes);
        if force_full {
            let mut new_src = guard.doc.root.collect_source();
            new_src.replace_range(byte_range.clone(), inserted);
            drop(post_mat_root);
            let res = guard.doc.finish_full_incremental_rebuild(
                &new_src,
                eager,
                base_revision,
                old_total_blocks,
                old_total_html_len,
                old_total_html_utf16_len,
            );
            return match res {
                Ok(outcome) => {
                    guard.disarm();
                    Ok(outcome)
                }
                Err(err) => {
                    guard.rollback_on_err();
                    Err(err)
                }
            };
        }

        // 8. Incremental window selection, convergence, and 2-phase update!
        match guard.doc.apply_edit_incremental_inner(
            &byte_range,
            inserted,
            new_total_bytes,
            eager,
            base_revision,
            old_root,
            old_had_orphans,
            old_body_html_len,
            old_body_html_utf16_len,
            old_total_html_len,
            old_total_html_utf16_len,
        ) {
            Ok(outcome) => {
                drop(post_mat_root);
                guard.disarm();
                Ok(outcome)
            }
            Err(InnerAction::NeedFullReplay) => {
                // Unconditionally drop any `Arc<BlockPage>` refs held in scratch
                // before rebuilding so deleted pages are never pinned!
                guard.doc.page_scratch.clear_owned_pages();
                let mut new_src = old_root.collect_source();
                new_src.replace_range(byte_range.clone(), inserted);
                drop(post_mat_root);
                let res = guard.doc.finish_full_incremental_rebuild(
                    &new_src,
                    eager,
                    base_revision,
                    old_total_blocks,
                    old_total_html_len,
                    old_total_html_utf16_len,
                );
                match res {
                    Ok(outcome) => {
                        guard.disarm();
                        Ok(outcome)
                    }
                    Err(err) => {
                        guard.rollback_on_err();
                        Err(err)
                    }
                }
            }
            Err(InnerAction::Error(err)) => {
                guard.doc.page_scratch.clear_owned_pages();
                drop(post_mat_root);
                guard.rollback_on_err();
                Err(err)
            }
        }
    }

    fn rollback_to(&mut self, cp: RollbackCheckpoint, unwinding: bool) {
        self.page_scratch.clear_owned_pages();
        self.root = cp.root;
        self.revision = cp.revision;
        self.prologue = cp.prologue;
        self.orphan_html_base = cp.orphan_html_base;
        self.orphan_html_base_utf16 = cp.orphan_html_base_utf16;
        self.stale_html_pages = cp.stale_html_pages;
        self.stale_html_from_leaf = cp.stale_html_from_leaf;
        self.fresh_after_stale = cp.fresh_after_stale;
        let has_headings = self.config.heading_ext_idx.is_some();
        let has_footnotes = self.config.footnote_ext_idx.is_some();
        self.indexes = GlobalIndexes::default();
        self.indexes
            .rebuild_from_tree(&self.root, has_headings, has_footnotes);
        if !unwinding {
            self.indexes.order.restore_caps(cp.order_caps);
            self.indexes.link_defs.restore_caps(cp.link_def_caps);
            self.indexes.headings.restore_caps(cp.heading_caps);
        }
        if has_footnotes {
            if cp.fn_numbering_deferred {
                if unwinding {
                    // During unwind, keep the freshly rebuilt complete footnote
                    // index with `footer_dirty = true` and `html_materialized = false`
                    // so the document stays 100% consistent without extra work.
                    self.indexes.footnotes.footer_dirty = true;
                    self.html_materialized = false;
                } else {
                    self.indexes.footnotes.restore_deferred_state(
                        &self.root,
                        true,
                        cp.fn_numbering_resume_leaf,
                        cp.saved_footer_cache,
                    );
                    self.html_materialized = false;
                }
            } else if let Some(cache) = cp.saved_footer_cache {
                // Restore exact pre-edit footer cache snapshot (preserving
                // warm clean caches, dirty surviving entries, `active_idx_dirty`,
                // and exact vector/map capacities on non-unwinding rollbacks).
                self.indexes
                    .footnotes
                    .restore_footer_cache(cache, !unwinding);
                self.html_materialized = cp.html_materialized;
            } else if !cp.fn_footer_dirty && !self.indexes.footnotes.has_orphans() {
                if unwinding {
                    // Never invoke rendering / extension hooks during unwind:
                    // mark footer dirty and unmaterialized so the next call
                    // re-materializes cleanly with zero risk of double-panic.
                    self.indexes.footnotes.footer_dirty = true;
                    self.html_materialized = false;
                } else {
                    // Steady-state clean cache reconstruction (canonical post-loop
                    // pruning ensures exact 1:1 match with `active_footer_defs`!)
                    // plus exact bidirectional capacity restoration across all
                    // FootnoteIndex containers.
                    let _ = self.ensure_footer_materialized(None);
                    self.indexes.footnotes.restore_caps(cp.fn_caps);
                    self.html_materialized = cp.html_materialized;
                }
            } else {
                if !unwinding {
                    self.indexes.footnotes.restore_caps(cp.fn_caps);
                }
                if cp.fn_active_idx_dirty {
                    self.indexes.footnotes.active_idx_dirty = true;
                }
                self.html_materialized = cp.html_materialized
                    && self.indexes.footnotes.has_orphans()
                    && self.orphan_html_base.is_some();
            }
        } else {
            self.html_materialized = cp.html_materialized;
        }
    }

    fn apply_edit_fallback(
        &mut self,
        byte_range: Range<usize>,
        inserted: &str,
        eager: bool,
        base_revision: u64,
    ) -> Result<EditOutcome, EditError> {
        let old_fb = self.fallback.clone().unwrap();
        let old_html_len = old_fb.cached_html.as_ref().map_or(0, |h| h.len());
        let old_html_utf16_len = if old_fb.cached_html.is_some() {
            checked_u64_to_usize(old_fb.cached_html_utf16)?
        } else {
            0
        };
        let old_blocks = old_fb.blocks;

        let mut new_src = old_fb.source.to_string();
        new_src.replace_range(byte_range, inserted);
        let (new_blocks, problems, cached_html, cached_html_utf16, new_html_arc) = {
            let parsed = parse_with(&new_src, &self.options);
            let new_blocks = parsed.arena.children(parsed.root).len();
            let (cached_html, cached_html_utf16, new_html_arc) = if eager {
                let rendered = zmark_core::basic_html::render_with(&parsed, &self.options);
                let _ = self.check_html_total_len(rendered.len() as u64, 0)?;
                let arc: Arc<str> = Arc::from(rendered);
                let u16_len = utf16_len_u64(&arc);
                (Some(Arc::clone(&arc)), u16_len, Some(arc))
            } else {
                (None, 0, None)
            };
            (
                new_blocks,
                parsed.problems,
                cached_html,
                cached_html_utf16,
                new_html_arc,
            )
        };
        let new_utf16 = utf16_len(&new_src);
        let new_bytes = new_src.len();
        let new_revision = self.revision.saturating_add(1);

        let new_fb = FallbackState {
            source: Arc::from(new_src),
            utf16_len: new_utf16,
            blocks: new_blocks,
            problems: Arc::from(problems),
            cached_html,
            cached_html_utf16,
        };
        let outcome = if eager {
            let new_html = new_html_arc.unwrap();
            let patches = vec![HtmlSplice {
                old_html_range: 0..old_html_len,
                old_html_utf16_range: 0..old_html_utf16_len,
                new_html,
                old_block_range: 0..old_blocks,
                new_block_range: 0..new_blocks,
                source_span: Span::new(0, new_bytes),
                source_utf16_span: (0, new_utf16),
            }];
            EditOutcome::Eager(EagerEditReport {
                base_revision,
                new_revision,
                patches,
                footer_patch: None,
                changed_spans: vec![Span::new(0, new_bytes)],
                fell_back_to_full: true,
            })
        } else {
            EditOutcome::Lazy(LazyInvalidation {
                base_revision,
                new_revision,
                old_block_range: 0..old_blocks,
                new_block_range: 0..new_blocks,
                dirty_block_ranges: if new_blocks > 0 {
                    std::iter::once(0..new_blocks).collect()
                } else {
                    Vec::new()
                },
                footer_dirty: false,
                fell_back_to_full: true,
            })
        };

        #[cfg(any(test, feature = "_panic-test-hook"))]
        maybe_trigger_test_mid_edit_panic();

        self.fallback = Some(new_fb);
        self.revision = new_revision;
        self.html_materialized = eager;
        Ok(outcome)
    }

    /// Boundary guards: checks empty-doc transitions, byte-0 BOM guards,
    /// unclaimed-prologue late-closer protection (even when `start_page > 0`!),
    /// prologue edits, and CRLF-vs-LF closer priority (`parser/mod.rs:553–590`).
    fn must_full_rebuild(
        &self,
        byte_range: &Range<usize>,
        inserted: &str,
        new_total_bytes: usize,
    ) -> bool {
        if self.root.page_count() == 0 || new_total_bytes == 0 {
            return true;
        }
        // Byte-0 BOM add/remove guard.
        let old_first_page = &self.root.get_leaf_with_offsets(0).unwrap().0.src;
        let old_has_bom = old_first_page.starts_with('\u{feff}');
        if byte_range.start == 0 {
            if old_has_bom || inserted.starts_with('\u{feff}') {
                return true;
            }
            if byte_range.end > 0 {
                // Deleting prefix bytes might expose a BOM at `byte_range.end`.
                if let Some((_, pstart, p)) = self.root.find_by_byte(byte_range.end) {
                    if p.src[byte_range.end - pstart..].starts_with('\u{feff}') {
                        return true;
                    }
                }
            }
        } else if old_has_bom && byte_range.start < '\u{feff}'.len_utf8() {
            return true;
        }

        // Front-matter prologue protection (even on start_page > 0!).
        if !self.config.delimiters.is_empty() {
            if !self.prologue.claimed {
                // If byte 0 currently could open a prologue, ANY edit ANYWHERE
                // in the document (including start_page > 0) might supply its
                // closer!
                if self.config.could_open_prologue(old_first_page) {
                    return true;
                }
                // Or if the edit starts near byte 0 and could now open a prologue.
                if byte_range.start <= 64 {
                    return true;
                }
            } else {
                // Prologue was claimed.
                if byte_range.start <= self.prologue.end {
                    return true;
                }
                // Priority 3 (EOF closer without trailing newline): any edit can
                // introduce a higher-priority closer or trailing newline.
                if !self.prologue.closer_has_lf {
                    return true;
                }
                // Priority 2 (LF closer): a later `\n{delim}\r\n` anywhere in
                // the body beats an earlier `\n{delim}\n` — including one
                // assembled across a deletion (`---x\r\n` -> `---\r\n`) or
                // partial-delimiter insertion. Check both edit seams in
                // O(max_delim_len + inserted.len()).
                if !self.prologue.closer_is_crlf {
                    let max_delim = self
                        .config
                        .delimiters
                        .iter()
                        .map(String::len)
                        .max()
                        .unwrap_or(0);
                    let ctx = max_delim + 2;
                    let old_len = self.root.total_bytes();
                    let pre_start = byte_range.start.saturating_sub(ctx);
                    let post_end = byte_range.end.saturating_add(ctx).min(old_len);
                    let mut seam = Vec::with_capacity(
                        (byte_range.start - pre_start)
                            + inserted.len()
                            + (post_end - byte_range.end),
                    );
                    self.root
                        .copy_bytes_range(pre_start, byte_range.start, &mut seam);
                    seam.extend_from_slice(inserted.as_bytes());
                    self.root
                        .copy_bytes_range(byte_range.end, post_end, &mut seam);
                    for d in &self.config.delimiters {
                        let mut pat = Vec::with_capacity(d.len() + 3);
                        pat.push(b'\n');
                        pat.extend_from_slice(d.as_bytes());
                        pat.extend_from_slice(b"\r\n");
                        if seam.windows(pat.len()).any(|w| w == pat.as_slice()) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn finish_full_incremental_rebuild(
        &mut self,
        new_src: &str,
        eager: bool,
        base_revision: u64,
        old_total_blocks: usize,
        old_total_html_len: usize,
        old_total_html_utf16_len: usize,
    ) -> Result<EditOutcome, EditError> {
        self.build_incremental_from_source(new_src)?;
        #[cfg(any(test, feature = "_panic-test-hook"))]
        maybe_trigger_test_mid_edit_panic();
        self.indexes.maybe_shrink(&self.root);
        let new_blocks = self.root.total_blocks();
        let new_bytes = self.root.total_bytes();
        let new_utf16 = self.root.total_utf16();

        if eager {
            self.materialize_all_html()?;
            let new_full_html: Arc<str> =
                if self.config.footnote_ext_idx.is_some() && self.indexes.footnotes.has_orphans() {
                    self.orphan_html_base
                        .clone()
                        .unwrap_or_else(|| Arc::from(""))
                } else {
                    let footer_bytes = if self.config.footnote_ext_idx.is_some() {
                        self.indexes.footnotes.footer_byte_len()
                    } else {
                        0
                    };
                    let total_len =
                        self.check_html_total_len(self.root.total_html_bytes(), footer_bytes)?;
                    let mut out = String::with_capacity(total_len);
                    self.root.for_each_leaf(&mut |p| {
                        if let Some(h) = &p.cached_body_html {
                            out.push_str(h);
                        }
                    });
                    if footer_bytes > 0 {
                        self.indexes.footnotes.append_cached_footer_into(&mut out)?;
                    }
                    Arc::from(out)
                };
            self.revision = self.revision.saturating_add(1);
            let patches = vec![HtmlSplice {
                old_html_range: 0..old_total_html_len,
                old_html_utf16_range: 0..old_total_html_utf16_len,
                new_html: new_full_html,
                old_block_range: 0..old_total_blocks,
                new_block_range: 0..new_blocks,
                source_span: Span::new(0, new_bytes),
                source_utf16_span: (0, new_utf16),
            }];
            Ok(EditOutcome::Eager(EagerEditReport {
                base_revision,
                new_revision: self.revision,
                patches,
                footer_patch: None,
                changed_spans: vec![Span::new(0, new_bytes)],
                fell_back_to_full: true,
            }))
        } else {
            self.revision = self.revision.saturating_add(1);
            self.html_materialized = false;
            Ok(EditOutcome::Lazy(LazyInvalidation {
                base_revision,
                new_revision: self.revision,
                old_block_range: 0..old_total_blocks,
                new_block_range: 0..new_blocks,
                dirty_block_ranges: if new_blocks > 0 {
                    std::iter::once(0..new_blocks).collect()
                } else {
                    Vec::new()
                },
                footer_dirty: self.config.footnote_ext_idx.is_some(),
                fell_back_to_full: true,
            }))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_edit_incremental_inner(
        &mut self,
        byte_range: &Range<usize>,
        inserted: &str,
        new_total_bytes: usize,
        eager: bool,
        base_revision: u64,
        old_root: &BTreeRoot,
        old_had_orphans: bool,
        old_body_html_len: usize,
        old_body_html_utf16_len: usize,
        old_total_html_len: usize,
        old_total_html_utf16_len: usize,
    ) -> Result<EditOutcome, InnerAction> {
        let page_count = old_root.page_count();
        let reaches_back = self.config.reaches_back;
        #[cfg(test)]
        {
            self.last_edit_probes = 0;
            self.last_edit_probed_bytes = 0;
            self.last_edit_streaming_suffix_bytes = 0;
            self.last_edit_index_work = 0;
        }
        let mut index_budget = IndexWorkBudget::new(K_INDEX_CAP);

        // 1. Locate initial affected leaf range `[start_leaf..=end_leaf]`.
        let (mut start_leaf, _, _) = old_root.find_by_byte(byte_range.start).unwrap();
        let (mut end_leaf, end_leaf_byte_start, _) = old_root.find_by_byte(byte_range.end).unwrap();
        // If edit starts at the very beginning of `start_leaf`, include `start_leaf - 1`
        // if `start_leaf - 1` does not end on a proven neutral boundary (or if
        // the edit deletes/inserts across the boundary).
        if byte_range.start == end_leaf_byte_start && end_leaf > start_leaf {
            end_leaf -= 1;
        }
        if start_leaf > 0 {
            let (_, start_leaf_byte_start, _) = old_root.find_by_byte(byte_range.start).unwrap();
            if byte_range.start == start_leaf_byte_start {
                // Inserting or deleting right at page boundary may affect prev page's
                // last line unless prev page ends with a proven neutral blank line AND
                // inserted doesn't break it — conservatively walk back if not neutral!
                let (prev_page, _, _, _, _, _) =
                    old_root.get_leaf_with_offsets(start_leaf - 1).unwrap();
                if !prev_page.is_neutral_after(reaches_back) {
                    start_leaf -= 1;
                }
            }
        }

        // 2. Backward walk until a proven neutral boundary or leaf 0.
        while start_leaf > 0 {
            let (prev_page, _, _, _, _, _) =
                old_root.get_leaf_with_offsets(start_leaf - 1).unwrap();
            if prev_page.is_neutral_after(reaches_back) {
                break;
            }
            start_leaf -= 1;
        }

        // If backward walk absorbed leaf 0 and front-matter is active, take full
        // rebuild (so prologue claiming at byte 0 runs cleanly).
        if start_leaf == 0 && !self.config.delimiters.is_empty() {
            return Err(InnerAction::NeedFullReplay);
        }

        // 3. Pre-copy probe-cap admission: check `initial_window_new_len`
        //    against `MAX_PROBE_BYTES` BEFORE reserving/copying speculative
        //    probing buffers.
        let (_, window_byte_start, _, _, _, _) =
            old_root.get_leaf_with_offsets(start_leaf).unwrap();
        let (end_page_ref, end_page_start, _, _, _, _) =
            old_root.get_leaf_with_offsets(end_leaf).unwrap();
        let initial_window_old_end = end_page_start + end_page_ref.src.len();
        let initial_window_new_len = (initial_window_old_end - window_byte_start)
            - (byte_range.end - byte_range.start)
            + inserted.len();
        let mut need_streaming_fallback =
            end_leaf + 1 < page_count && initial_window_new_len > MAX_PROBE_BYTES;

        let mut window_buf = std::mem::take(&mut self.window_buf);
        window_buf.clear();
        // When streaming fallback is already admitted, reserve ONLY the
        // exact edited window bytes (no speculative probe headroom).
        let reserve_len = if need_streaming_fallback {
            initial_window_new_len
        } else {
            initial_window_new_len + 256
        };
        if window_buf.capacity() < reserve_len {
            window_buf.reserve(reserve_len - window_buf.len());
        }
        let mut cur_off = window_byte_start;
        old_root.for_each_leaf_range(start_leaf, end_leaf + 1, &mut |idx, p| {
            let p_start = cur_off;
            let p_end = cur_off + p.src.len();
            if p_end <= byte_range.start || p_start >= byte_range.end {
                if byte_range.start == byte_range.end && byte_range.start == p_start {
                    window_buf.push_str(inserted);
                    window_buf.push_str(&p.src);
                } else if byte_range.start == byte_range.end
                    && byte_range.start == p_end
                    && idx == end_leaf
                {
                    window_buf.push_str(&p.src);
                    window_buf.push_str(inserted);
                } else {
                    window_buf.push_str(&p.src);
                }
            } else {
                // Overlaps edit range.
                if p_start < byte_range.start {
                    window_buf.push_str(&p.src[..byte_range.start - p_start]);
                }
                if p_start <= byte_range.start && byte_range.start <= p_end {
                    window_buf.push_str(inserted);
                }
                if byte_range.end < p_end {
                    window_buf.push_str(&p.src[byte_range.end - p_start..]);
                }
            }
            cur_off = p_end;
        });
        debug_assert_eq!(window_buf.len(), initial_window_new_len);

        // 4. Forward convergence with pre-lookahead proof AND strict pre-scan /
        //    pre-copy dual probe cap (`<= 4` probes AND `<= 16 KiB` cumulative
        //    copied + lookahead bytes).
        let run_opts = self.options.begin_parse();
        let claim_prologue = start_leaf == 0;
        let mut probes = 0usize;
        let mut cum_probed_bytes = 0usize;
        let mut converged_end_leaf = end_leaf;

        // First absorb any non-probeable pages right after `end_leaf`, checking
        // remaining cumulative probe budget BEFORE copying.
        while !need_streaming_fallback && end_leaf + 1 < page_count {
            let (next_page, _, _, _, _, _) = old_root.get_leaf_with_offsets(end_leaf + 1).unwrap();
            if ends_with_blank_line(&window_buf) && next_page.first_block_line_offset.is_some() {
                break;
            }
            if cum_probed_bytes + window_buf.len() + next_page.src.len() > MAX_PROBE_BYTES {
                need_streaming_fallback = true;
                break;
            }
            window_buf.push_str(&next_page.src);
            end_leaf += 1;
        }

        // Fast path: attempt Probe 1 outside the mutation loop so Rust NLL
        // allows keeping `p1` borrowing `final_window_src` directly on success!
        let mut probe1_kept: Option<(usize, usize, usize)> = None;
        if !need_streaming_fallback && end_leaf + 1 < page_count {
            let (next_page, _, _, _, _, _) = old_root.get_leaf_with_offsets(end_leaf + 1).unwrap();
            let indent_off = next_page.first_block_line_offset.unwrap() as usize;
            let rem_for_la = MAX_PROBE_BYTES
                .saturating_sub(cum_probed_bytes)
                .saturating_sub(window_buf.len());
            if let Some(lookahead_len) = first_line_len_bounded(&next_page.src, rem_for_la) {
                let probe_bytes = window_buf.len() + lookahead_len;
                probes = 1;
                cum_probed_bytes = probe_bytes;
                let pre_lookahead_len = window_buf.len();
                window_buf.push_str(&next_page.src[..lookahead_len]);
                probe1_kept = Some((pre_lookahead_len, indent_off, end_leaf));
            } else {
                // Charge actual bytes scanned during failed bounded lookahead scan.
                cum_probed_bytes =
                    cum_probed_bytes.saturating_add(rem_for_la.min(next_page.src.len()));
                need_streaming_fallback = true;
            }
        }

        let mut final_window_src = window_buf;
        let final_end_leaf: usize;
        let mut phase1_final;

        // Try keeping Probe 1 directly!
        if let Some((pre_lookahead_len, indent_off, cand_end_leaf)) = probe1_kept {
            let mut p1 = parse_fragment_blocks(
                &final_window_src,
                &run_opts,
                claim_prologue,
                &mut self.scratch,
            );
            if closes_at_line_boundary(
                &p1,
                &final_window_src,
                pre_lookahead_len,
                indent_off,
                reaches_back,
            ) {
                p1.pop_lookahead_block(pre_lookahead_len);
                final_end_leaf = cand_end_leaf;
                phase1_final = p1;
            } else {
                p1.recycle_into(&mut self.scratch);
                final_window_src.truncate(pre_lookahead_len);
                // Probe 1 did not converge: absorb `next_page` and continue
                // multi-probe loop (`probes = 1..MAX_FORWARD_PROBES`).
                let (next_page, _, _, _, _, _) =
                    old_root.get_leaf_with_offsets(end_leaf + 1).unwrap();
                if cum_probed_bytes + final_window_src.len() + next_page.src.len() > MAX_PROBE_BYTES
                {
                    need_streaming_fallback = true;
                } else {
                    final_window_src.push_str(&next_page.src);
                    end_leaf += 1;
                }

                while !need_streaming_fallback {
                    if end_leaf + 1 >= page_count {
                        converged_end_leaf = end_leaf;
                        break;
                    }
                    let (next_page, _, _, _, _, _) =
                        old_root.get_leaf_with_offsets(end_leaf + 1).unwrap();
                    let can_probe = ends_with_blank_line(&final_window_src)
                        && next_page.first_block_line_offset.is_some();
                    if !can_probe {
                        if cum_probed_bytes + final_window_src.len() + next_page.src.len()
                            > MAX_PROBE_BYTES
                        {
                            need_streaming_fallback = true;
                            break;
                        }
                        final_window_src.push_str(&next_page.src);
                        end_leaf += 1;
                        continue;
                    }
                    if probes >= MAX_FORWARD_PROBES {
                        need_streaming_fallback = true;
                        break;
                    }
                    let rem_for_la = MAX_PROBE_BYTES
                        .saturating_sub(cum_probed_bytes)
                        .saturating_sub(final_window_src.len());
                    let Some(la_len) = first_line_len_bounded(&next_page.src, rem_for_la) else {
                        // Charge actual bytes scanned during failed bounded lookahead scan.
                        cum_probed_bytes =
                            cum_probed_bytes.saturating_add(rem_for_la.min(next_page.src.len()));
                        need_streaming_fallback = true;
                        break;
                    };
                    let ind = next_page.first_block_line_offset.unwrap() as usize;
                    let pb = final_window_src.len() + la_len;
                    probes += 1;
                    cum_probed_bytes += pb;
                    let pre_len = final_window_src.len();
                    final_window_src.push_str(&next_page.src[..la_len]);
                    let parsed = parse_fragment_blocks(
                        &final_window_src,
                        &run_opts,
                        claim_prologue,
                        &mut self.scratch,
                    );
                    let closes = closes_at_line_boundary(
                        &parsed,
                        &final_window_src,
                        pre_len,
                        ind,
                        reaches_back,
                    );
                    parsed.recycle_into(&mut self.scratch);
                    final_window_src.truncate(pre_len);
                    if closes {
                        converged_end_leaf = end_leaf;
                        break;
                    }
                    if cum_probed_bytes + final_window_src.len() + next_page.src.len()
                        > MAX_PROBE_BYTES
                    {
                        need_streaming_fallback = true;
                        break;
                    }
                    final_window_src.push_str(&next_page.src);
                    end_leaf += 1;
                }

                // 5. Run Phase-1 for multi-probe converged window OR progressive streaming fallback.
                if need_streaming_fallback {
                    let init_b = streaming_initial_sync_boundary(
                        old_root,
                        end_leaf,
                        page_count,
                        final_window_src.len(),
                        reaches_back,
                    );
                    if let Some(boundary) = init_b {
                        let single = [boundary];
                        let (p1, synced) = parse_fragment_blocks_until_sync(
                            final_window_src.as_str(),
                            &single,
                            reaches_back,
                            &run_opts,
                            claim_prologue,
                            &mut self.scratch,
                        );
                        if let Some(next_leaf) = synced {
                            final_end_leaf = next_leaf - 1;
                            phase1_final = p1;
                        } else {
                            p1.recycle_into(&mut self.scratch);
                            let (p1, f_end, suffix_bytes) = run_streaming_fallback_chunks(
                                old_root,
                                &mut final_window_src,
                                end_leaf,
                                page_count,
                                reaches_back,
                                &run_opts,
                                claim_prologue,
                                &mut self.scratch,
                            );
                            #[cfg(test)]
                            {
                                self.last_edit_streaming_suffix_bytes = suffix_bytes;
                            }
                            let _ = suffix_bytes;
                            final_end_leaf = f_end;
                            phase1_final = p1;
                        }
                    } else {
                        let (p1, f_end, suffix_bytes) = run_streaming_fallback_chunks(
                            old_root,
                            &mut final_window_src,
                            end_leaf,
                            page_count,
                            reaches_back,
                            &run_opts,
                            claim_prologue,
                            &mut self.scratch,
                        );
                        #[cfg(test)]
                        {
                            self.last_edit_streaming_suffix_bytes = suffix_bytes;
                        }
                        let _ = suffix_bytes;
                        final_end_leaf = f_end;
                        phase1_final = p1;
                    }
                } else {
                    final_end_leaf = converged_end_leaf;
                    phase1_final = parse_fragment_blocks(
                        &final_window_src,
                        &run_opts,
                        claim_prologue,
                        &mut self.scratch,
                    );
                    if final_end_leaf + 1 < page_count {
                        phase1_final.last_block_unclosed = false;
                        phase1_final.has_open_definition_tail = false;
                    }
                }
            }
        } else if need_streaming_fallback {
            let init_b = streaming_initial_sync_boundary(
                old_root,
                end_leaf,
                page_count,
                final_window_src.len(),
                reaches_back,
            );
            if let Some(boundary) = init_b {
                let single = [boundary];
                let (p1, synced) = parse_fragment_blocks_until_sync(
                    final_window_src.as_str(),
                    &single,
                    reaches_back,
                    &run_opts,
                    claim_prologue,
                    &mut self.scratch,
                );
                if let Some(next_leaf) = synced {
                    final_end_leaf = next_leaf - 1;
                    phase1_final = p1;
                } else {
                    p1.recycle_into(&mut self.scratch);
                    let (p1, f_end, suffix_bytes) = run_streaming_fallback_chunks(
                        old_root,
                        &mut final_window_src,
                        end_leaf,
                        page_count,
                        reaches_back,
                        &run_opts,
                        claim_prologue,
                        &mut self.scratch,
                    );
                    #[cfg(test)]
                    {
                        self.last_edit_streaming_suffix_bytes = suffix_bytes;
                    }
                    let _ = suffix_bytes;
                    final_end_leaf = f_end;
                    phase1_final = p1;
                }
            } else {
                let (p1, f_end, suffix_bytes) = run_streaming_fallback_chunks(
                    old_root,
                    &mut final_window_src,
                    end_leaf,
                    page_count,
                    reaches_back,
                    &run_opts,
                    claim_prologue,
                    &mut self.scratch,
                );
                #[cfg(test)]
                {
                    self.last_edit_streaming_suffix_bytes = suffix_bytes;
                }
                let _ = suffix_bytes;
                final_end_leaf = f_end;
                phase1_final = p1;
            }
        } else {
            // Reached EOF without needing lookahead.
            final_end_leaf = end_leaf;
            phase1_final = parse_fragment_blocks(
                &final_window_src,
                &run_opts,
                claim_prologue,
                &mut self.scratch,
            );
        }
        #[cfg(test)]
        {
            self.last_edit_probes = probes;
            self.last_edit_probed_bytes = cum_probed_bytes;
        }
        #[cfg(not(test))]
        {
            let _ = (probes, cum_probed_bytes);
        }

        // If `final_window_src` became completely empty (user deleted all bytes of
        // the window!), we must have removed `start_leaf..=final_end_leaf`.
        let effective_src = phase1_final.source;

        // Collect the old replaced pages `start_leaf..=final_end_leaf` reusing scratch.
        let mut replaced_pages = std::mem::take(&mut self.page_scratch.tmp_replaced);
        replaced_pages.clear();
        old_root.collect_leaves_range(start_leaf, final_end_leaf + 1, &mut replaced_pages);

        // Compute old window HTML & block ranges before mutating `self.root`
        // using checked `u64 -> usize` arithmetic.
        let (_, _, _, old_win_block_start, old_win_html_start_u64, old_win_html_utf16_start_u64) =
            old_root.get_leaf_with_offsets(start_leaf).unwrap();
        let (
            last_rep,
            _,
            _,
            last_rep_block_start,
            last_rep_html_start_u64,
            last_rep_html_utf16_start_u64,
        ) = old_root.get_leaf_with_offsets(final_end_leaf).unwrap();
        let old_win_block_end = last_rep_block_start + last_rep.top_blocks as usize;
        let old_win_html_start =
            checked_u64_to_usize(old_win_html_start_u64).map_err(InnerAction::Error)?;
        let old_win_html_end = checked_u64_to_usize(
            checked_add_u64(
                last_rep_html_start_u64,
                last_rep
                    .cached_body_html
                    .as_ref()
                    .map_or(0, |h| h.len() as u64),
            )
            .map_err(InnerAction::Error)?,
        )
        .map_err(InnerAction::Error)?;
        let old_win_html_utf16_start =
            checked_u64_to_usize(old_win_html_utf16_start_u64).map_err(InnerAction::Error)?;
        let old_win_html_utf16_end = checked_u64_to_usize(
            checked_add_u64(
                last_rep_html_utf16_start_u64,
                last_rep.cached_body_html_utf16,
            )
            .map_err(InnerAction::Error)?,
        )
        .map_err(InnerAction::Error)?;

        // 6. Partition the reparsed window into target-sized page specs (reusing scratch!).
        let mut top_blocks = std::mem::take(&mut self.page_scratch.tmp_top_blocks);
        top_blocks.clear();
        top_blocks.extend_from_slice(phase1_final.arena.children(phase1_final.root));

        let mut partitions_raw = std::mem::take(&mut self.page_scratch.tmp_partitions);
        partitions_raw.clear();
        if !effective_src.is_empty() {
            partition_top_blocks_into(
                effective_src,
                &phase1_final.arena,
                &top_blocks,
                &phase1_final.defs,
                reaches_back,
                &mut partitions_raw,
            );
        }
        let partitions: &[(usize, usize, usize, usize)] = &partitions_raw;

        // Charge window page-count and definition-count mutations against
        // the ONE shared `index_budget` BEFORE mutating `OrderTree`!
        let old_def_count: usize = replaced_pages.iter().map(|p| p.summary.defs.len()).sum();
        if !index_budget.charge(
            replaced_pages.len() + partitions.len() + old_def_count + phase1_final.defs.len(),
        ) {
            replaced_pages.clear();
            self.page_scratch.tmp_replaced = replaced_pages;
            self.page_scratch.tmp_top_blocks = top_blocks;
            self.page_scratch.tmp_partitions = partitions_raw;
            phase1_final.recycle_into(&mut self.scratch);
            self.window_buf = final_window_src;
            return Err(InnerAction::NeedFullReplay);
        }

        let mut new_page_ids = std::mem::take(&mut self.page_scratch.tmp_page_ids);
        new_page_ids.clear();
        for _ in 0..partitions.len() {
            new_page_ids.push(Self::alloc_page_id(&mut self.next_page_id));
        }

        // Update OrderTree with the new window pages BEFORE updating LinkDefIndex
        // so `OrderTree::cmp_occ` orders new occurrences accurately!
        if replaced_pages.len() == partitions.len() {
            for (old_p, (&new_id, &(byte_start, byte_end, _, _))) in replaced_pages
                .iter()
                .zip(new_page_ids.iter().zip(partitions.iter()))
            {
                self.indexes
                    .order
                    .replace_single(old_p.id, new_id, (byte_end - byte_start) as u32);
            }
        } else {
            for old_p in &replaced_pages {
                self.indexes.order.remove_page(old_p.id);
            }
            for (i, (&new_id, &(byte_start, byte_end, _, _))) in
                new_page_ids.iter().zip(partitions.iter()).enumerate()
            {
                self.indexes.order.insert_at(
                    start_leaf + i,
                    new_id,
                    (byte_end - byte_start) as u32,
                );
            }
        }

        // Extract per-page LocalDefs for the new window pages (reusing existing
        // `Arc<[LocalDef]>` from `replaced_pages` when unchanged -> 0 allocs!).
        let mut per_page_defs_single: [Arc<[LocalDef]>; 1] = [Arc::from([])];
        let mut per_page_defs_multi: Vec<Arc<[LocalDef]>> = Vec::new();
        let per_page_defs: &mut [Arc<[LocalDef]>] = if partitions.len() <= 1 {
            &mut per_page_defs_single[..partitions.len()]
        } else {
            per_page_defs_multi.resize_with(partitions.len(), || Arc::from([]));
            &mut per_page_defs_multi
        };
        let mut page_def_starts = std::mem::take(&mut self.page_scratch.tmp_def_starts);
        page_def_starts.clear();
        let mut def_cursor = 0usize;
        for (p_idx, &(_byte_start, byte_end, _, _)) in partitions.iter().enumerate() {
            page_def_starts.push(def_cursor);
            let prev_defs_arc = (replaced_pages.len() == partitions.len())
                .then(|| &replaced_pages[p_idx].summary.defs);
            let prev_defs = prev_defs_arc.map(|a| a.as_ref());
            self.page_scratch.tmp_local_defs.clear();
            while def_cursor < phase1_final.defs.len()
                && phase1_final.defs[def_cursor].span.start < byte_end
            {
                let d = &phase1_final.defs[def_cursor];
                normalize_label_into_buf(&d.def.label, &mut self.page_scratch.label_buf);
                let ord = self.page_scratch.tmp_local_defs.len() as u32;
                let prev = prev_defs.and_then(|v| v.get(ord as usize));
                let normalized_label = prev
                    .filter(|od| {
                        od.normalized_label.as_ref() == self.page_scratch.label_buf.as_str()
                    })
                    .map_or_else(
                        || Arc::from(self.page_scratch.label_buf.as_str()),
                        |od| Arc::clone(&od.normalized_label),
                    );
                let destination = prev
                    .filter(|od| od.destination.as_ref() == d.def.destination.as_ref())
                    .map_or_else(
                        || Arc::from(d.def.destination.as_ref()),
                        |od| Arc::clone(&od.destination),
                    );
                let title = d.def.title.as_deref().map(|t| {
                    prev.and_then(|od| od.title.as_ref())
                        .filter(|ot| ot.as_ref() == t)
                        .map_or_else(|| Arc::from(t), Arc::clone)
                });
                self.page_scratch.tmp_local_defs.push(LocalDef {
                    local_ordinal: ord,
                    normalized_label,
                    destination,
                    title,
                });
                def_cursor += 1;
            }
            if let Some(prev_arc) = prev_defs_arc {
                if prev_arc.as_ref() == self.page_scratch.tmp_local_defs.as_slice() {
                    per_page_defs[p_idx] = Arc::clone(prev_arc);
                    continue;
                }
            }
            per_page_defs[p_idx] = if self.page_scratch.tmp_local_defs.is_empty() {
                Arc::from([])
            } else {
                self.page_scratch.tmp_local_defs.drain(..).collect()
            };
        }

        // 7. Update `LinkDefIndex` and find `ref_invalidated_pages` (outside window).
        let (changed_labels, defs_cap_exceeded) = if partitions.len() == 1 {
            let single_slice = [(new_page_ids[0], per_page_defs[0].as_ref())];
            self.indexes.link_defs.update_defs(
                &replaced_pages,
                &single_slice,
                &self.indexes.order,
                None,
                &mut index_budget,
            )
        } else {
            let added_defs_slices: Vec<(PageId, &[LocalDef])> = new_page_ids
                .iter()
                .zip(per_page_defs.iter())
                .map(|(&pid, v)| (pid, v.as_ref()))
                .collect();
            self.indexes.link_defs.update_defs(
                &replaced_pages,
                &added_defs_slices,
                &self.indexes.order,
                None,
                &mut index_budget,
            )
        };
        if defs_cap_exceeded {
            replaced_pages.clear();
            self.page_scratch.tmp_replaced = replaced_pages;
            self.page_scratch.tmp_top_blocks = top_blocks;
            self.page_scratch.tmp_page_ids = new_page_ids;
            self.page_scratch.tmp_def_starts = page_def_starts;
            self.page_scratch.tmp_partitions = partitions_raw;
            phase1_final.recycle_into(&mut self.scratch);
            self.window_buf = final_window_src;
            return Err(InnerAction::NeedFullReplay);
        }

        let ref_invalidated_ids = if changed_labels.is_empty() {
            Vec::new()
        } else {
            let replaced_id_set: HashSet<PageId> = replaced_pages.iter().map(|p| p.id).collect();
            match self.indexes.link_defs.pages_referencing(
                &changed_labels,
                &replaced_id_set,
                &self.indexes.order,
                &mut index_budget,
            ) {
                Some(ids) => ids,
                None => {
                    replaced_pages.clear();
                    self.page_scratch.tmp_replaced = replaced_pages;
                    self.page_scratch.tmp_top_blocks = top_blocks;
                    self.page_scratch.tmp_page_ids = new_page_ids;
                    self.page_scratch.tmp_def_starts = page_def_starts;
                    self.page_scratch.tmp_partitions = partitions_raw;
                    phase1_final.recycle_into(&mut self.scratch);
                    self.window_buf = final_window_src;
                    return Err(InnerAction::NeedFullReplay);
                }
            }
        };

        // 8. Pre-allocation global `ReferenceBudget` check BEFORE Phase-2 allocation!
        let doc_budget = new_total_bytes.max(REFERENCE_EXPANSION_FLOOR);
        if old_root.any_ref_capped() {
            replaced_pages.clear();
            self.page_scratch.tmp_replaced = replaced_pages;
            self.page_scratch.tmp_top_blocks = top_blocks;
            self.page_scratch.tmp_page_ids = new_page_ids;
            self.page_scratch.tmp_def_starts = page_def_starts;
            self.page_scratch.tmp_partitions = partitions_raw;
            phase1_final.recycle_into(&mut self.scratch);
            self.window_buf = final_window_src;
            return Err(InnerAction::NeedFullReplay);
        }
        let replaced_exp: u64 = replaced_pages
            .iter()
            .map(|p| u64::from(p.ref_expansion_bytes))
            .sum();
        let mut ref_invalidated_old_pages: Vec<(usize, Arc<BlockPage>)> =
            Vec::with_capacity(ref_invalidated_ids.len());
        let mut ref_inv_exp: u64 = 0;
        for &pid in &ref_invalidated_ids {
            if let Some(new_lidx) = self.indexes.order.leaf_index_of(pid) {
                let old_lidx = map_new_leaf_to_old(
                    new_lidx,
                    start_leaf,
                    replaced_pages.len(),
                    partitions.len(),
                );
                if let Some((old_p, _, _, _, _, _)) = old_root.get_leaf_with_offsets(old_lidx) {
                    ref_inv_exp += u64::from(old_p.ref_expansion_bytes);
                    ref_invalidated_old_pages.push((new_lidx, Arc::clone(old_p)));
                }
            }
        }
        let other_expansion = old_root
            .total_ref_expansion()
            .saturating_sub(replaced_exp)
            .saturating_sub(ref_inv_exp);
        if other_expansion > doc_budget as u64 {
            replaced_pages.clear();
            self.page_scratch.tmp_replaced = replaced_pages;
            self.page_scratch.tmp_top_blocks = top_blocks;
            self.page_scratch.tmp_page_ids = new_page_ids;
            self.page_scratch.tmp_def_starts = page_def_starts;
            self.page_scratch.tmp_partitions = partitions_raw;
            phase1_final.recycle_into(&mut self.scratch);
            self.window_buf = final_window_src;
            return Err(InnerAction::NeedFullReplay);
        }
        let mut rem_budget = doc_budget - other_expansion as usize;

        // 9. Run Phase-2 inlines on the new window pages against global `LinkDefIndex`,
        //    borrowing same-window definitions straight from `effective_src` (`LocalBackedLinkDefs`)!
        let raw_window_defs = std::mem::take(&mut phase1_final.defs);
        let backed_defs = indexes::LocalBackedLinkDefs {
            global: &self.indexes.link_defs,
            src: effective_src,
            first_page_id: new_page_ids.first().copied().unwrap_or(PageId(0)),
            page_def_starts: &page_def_starts,
            raw_defs: &raw_window_defs,
        };
        let mut per_page_probs_single: [Vec<PageProblem>; 1] = [Vec::new()];
        let mut per_page_probs_multi: Vec<Vec<PageProblem>> = Vec::new();
        let per_page_problems: &mut [Vec<PageProblem>] = if partitions.len() <= 1 {
            &mut per_page_probs_single[..partitions.len()]
        } else {
            per_page_probs_multi.resize_with(partitions.len(), Vec::new);
            &mut per_page_probs_multi
        };
        let mut per_page_refs_single: [Arc<[Arc<str>]>; 1] = [Arc::from([])];
        let mut per_page_refs_multi: Vec<Arc<[Arc<str>]>> = Vec::new();
        let per_page_ref_labels: &mut [Arc<[Arc<str>]>] = if partitions.len() <= 1 {
            &mut per_page_refs_single[..partitions.len()]
        } else {
            per_page_refs_multi.resize_with(partitions.len(), || Arc::from([]));
            &mut per_page_refs_multi
        };
        let mut per_page_exp_single: [(u32, bool); 1] = [(0, false)];
        let mut per_page_exp_multi: Vec<(u32, bool)> = Vec::new();
        let per_page_ref_exp: &mut [(u32, bool)] = if partitions.len() <= 1 {
            &mut per_page_exp_single[..partitions.len()]
        } else {
            per_page_exp_multi.resize(partitions.len(), (0, false));
            &mut per_page_exp_multi
        };
        let mut obs_buf = std::mem::take(&mut self.ref_obs_buf);

        for (blk_idx, prob) in std::mem::take(&mut phase1_final.block_problems) {
            if let Some(p_idx) = partitions
                .iter()
                .position(|&(_, _, bs, be)| blk_idx >= bs && blk_idx < be)
            {
                let base = partitions[p_idx].0;
                let max_len = partitions[p_idx].1 - base;
                per_page_problems[p_idx].push(PageProblem {
                    message: prob.message.into_boxed_str(),
                    span: RelSpan::new(
                        prob.span.start.saturating_sub(base).min(max_len) as u32,
                        prob.span.end.saturating_sub(base).min(max_len) as u32,
                    ),
                });
            }
        }

        for (p_idx, &(byte_start, byte_end, block_start, block_end)) in
            partitions.iter().enumerate()
        {
            if block_start == block_end {
                continue;
            }
            obs_buf.clear();
            let (probs, spent, capped) = parse_fragment_inlines_range(
                &mut phase1_final,
                block_start..block_end,
                &backed_defs,
                rem_budget,
                Some(&mut obs_buf),
                &run_opts,
                &mut self.scratch,
            );
            if capped {
                self.ref_obs_buf = obs_buf;
                replaced_pages.clear();
                self.page_scratch.tmp_replaced = replaced_pages;
                self.page_scratch.tmp_top_blocks = top_blocks;
                self.page_scratch.tmp_page_ids = new_page_ids;
                self.page_scratch.tmp_def_starts = page_def_starts;
                self.page_scratch.tmp_partitions = partitions_raw;
                self.scratch.keep_defs(raw_window_defs);
                phase1_final.recycle_into(&mut self.scratch);
                self.window_buf = final_window_src;
                return Err(InnerAction::NeedFullReplay);
            }
            rem_budget = rem_budget.saturating_sub(spent);
            per_page_ref_exp[p_idx] = (spent.min(u32::MAX as usize) as u32, false);
            let prev_refs = (replaced_pages.len() == partitions.len())
                .then(|| &replaced_pages[p_idx].summary.candidate_ref_labels);
            per_page_ref_labels[p_idx] = dedup_labels(&mut obs_buf, prev_refs);
            let base = byte_start;
            let max_len = byte_end - base;
            for (_, prob) in probs {
                per_page_problems[p_idx].push(PageProblem {
                    message: prob.message.into_boxed_str(),
                    span: RelSpan::new(
                        prob.span.start.saturating_sub(base).min(max_len) as u32,
                        prob.span.end.saturating_sub(base).min(max_len) as u32,
                    ),
                });
            }
        }
        phase1_final.finish_text_maps(&mut self.scratch);

        // Run block-local post-processing passes (`autolink`, `smart_typography`) on window,
        // skipping any pass whose `text_marks` cannot appear in `effective_src`.
        if !self.config.window_passes.is_empty() && !partitions.is_empty() {
            let mut pass_problems = Vec::new();
            let mut ran_any_pass = false;
            let exts = run_opts.extensions();
            for &ext_idx in &self.config.window_passes {
                if !window_pass_may_match(exts[ext_idx].text_marks(), effective_src) {
                    continue;
                }
                ran_any_pass = true;
                exts[ext_idx].post_process(&mut TreeCtx::new(
                    &mut phase1_final.arena,
                    phase1_final.root,
                    effective_src,
                    &run_opts,
                    &mut pass_problems,
                ));
            }
            if ran_any_pass {
                for prob in pass_problems {
                    if let Some(p_idx) = partitions
                        .iter()
                        .position(|&(bs, be, _, _)| prob.span.start >= bs && prob.span.start < be)
                    {
                        let base = partitions[p_idx].0;
                        let max_len = partitions[p_idx].1 - base;
                        per_page_problems[p_idx].push(PageProblem {
                            message: prob.message.into_boxed_str(),
                            span: RelSpan::new(
                                prob.span.start.saturating_sub(base).min(max_len) as u32,
                                prob.span.end.saturating_sub(base).min(max_len) as u32,
                            ),
                        });
                    }
                }
                top_blocks.clear();
                top_blocks.extend_from_slice(phase1_final.arena.children(phase1_final.root));
            }
        }

        // Convert window slices into new `BlockPage`s (reusing scratch Vec!).
        let extract_headings = self.config.heading_ext_idx.is_some();
        let extract_footnotes = self.config.footnote_ext_idx.is_some();
        let last_p = partitions.len().saturating_sub(1);
        let mut new_window_pages = std::mem::take(&mut self.page_scratch.tmp_new_window);
        new_window_pages.clear();
        for (p_idx, &(byte_start, byte_end, block_start, block_end)) in
            partitions.iter().enumerate()
        {
            let slice = &effective_src[byte_start..byte_end];
            let block_slice = &top_blocks[block_start..block_end];
            let page_arena = PageArena::from_core_blocks(
                &phase1_final.arena,
                block_slice,
                byte_start,
                slice,
                &mut self.page_scratch,
            );
            let first_block_start = block_slice
                .first()
                .map(|&id| phase1_final.arena.span(id).start.saturating_sub(byte_start));
            let first_block_line_offset = compute_first_block_line_offset(slice, first_block_start);
            let (last_block_span_end, last_block_tail_continues, last_block_is_paragraph) =
                match block_slice.last() {
                    Some(&last_id) => {
                        let end = phase1_final
                            .arena
                            .span(last_id)
                            .end
                            .saturating_sub(byte_start)
                            .min(slice.len()) as u32;
                        let kind = phase1_final.arena.kind(last_id);
                        (
                            end,
                            block_tail_continues(kind),
                            matches!(kind, Node::Paragraph),
                        )
                    }
                    None => (0, false, false),
                };
            let starts_with_prologue = block_slice.first().is_some_and(|&id| {
                matches!(phase1_final.arena.kind(id), Node::Extension(ext) if ext.kind == "front_matter")
            });
            let ends_blank = ends_with_blank_line(slice);
            let is_last = p_idx == last_p;
            let last_block_unclosed = if is_last {
                phase1_final.last_block_unclosed
            } else {
                !ends_blank
                    || last_block_tail_continues
                    || (!block_slice.is_empty() && (last_block_span_end as usize) >= slice.len())
            };
            let has_open_definition_tail = if is_last {
                phase1_final.has_open_definition_tail
            } else {
                false
            };

            let mut summary = PageSummary {
                defs: std::mem::replace(&mut per_page_defs[p_idx], Arc::from([])),
                candidate_ref_labels: std::mem::replace(
                    &mut per_page_ref_labels[p_idx],
                    Arc::from([]),
                ),
                headings: Box::default(),
                fn_defs: Box::default(),
                fn_refs: Box::default(),
            };
            let prev_summary =
                (replaced_pages.len() == partitions.len()).then(|| &replaced_pages[p_idx].summary);
            extract_page_ast_summary(
                &page_arena,
                slice,
                extract_headings,
                extract_footnotes,
                &mut summary,
                prev_summary,
                &mut self.page_scratch,
            );
            let (ref_exp, ref_capped) = per_page_ref_exp[p_idx];
            new_window_pages.push(Arc::new(BlockPage {
                id: new_page_ids[p_idx],
                src: Arc::from(slice),
                utf16_len: utf16_len(slice) as u32,
                top_blocks: block_slice.len() as u32,
                first_block_line_offset,
                ends_with_blank_line: ends_blank,
                last_block_unclosed,
                last_block_span_end,
                last_block_tail_continues,
                last_block_is_paragraph,
                starts_with_prologue,
                has_open_definition_tail,
                arena: page_arena,
                problems: std::mem::take(&mut per_page_problems[p_idx]),
                ref_expansion_bytes: ref_exp,
                ref_capped,
                summary,
                cached_body_html: None,
                cached_body_html_utf16: 0,
            }));
        }
        self.scratch.keep_defs(raw_window_defs);
        self.scratch.keep_arena(phase1_final.arena);
        self.window_buf = final_window_src;
        self.page_scratch.tmp_top_blocks = top_blocks;
        self.page_scratch.tmp_page_ids = new_page_ids;
        self.page_scratch.tmp_def_starts = page_def_starts;
        self.page_scratch.tmp_partitions = partitions_raw;

        // 10. Reparse `ref_invalidated_old_pages` against the updated global
        //     `LinkDefIndex` with the remaining shared `rem_budget`!
        let mut ref_invalidated_new_pages: Vec<(usize, Arc<BlockPage>)> =
            Vec::with_capacity(ref_invalidated_old_pages.len());
        for (new_lidx, old_p) in &ref_invalidated_old_pages {
            // Byte-0 UTF-8 BOM and prologue claiming MUST run whenever page 0
            // is reparsed (`*new_lidx == 0`), even without front matter!
            let p1 =
                parse_fragment_blocks(&old_p.src, &run_opts, *new_lidx == 0, &mut self.scratch);
            obs_buf.clear();
            let mut res = parse_fragment_inlines(
                p1,
                &self.indexes.link_defs,
                rem_budget,
                Some(&mut obs_buf),
                &run_opts,
                &mut self.scratch,
            );
            if res.ref_capped {
                self.ref_obs_buf = obs_buf;
                self.scratch.keep_arena(res.arena);
                return Err(InnerAction::NeedFullReplay);
            }
            rem_budget = rem_budget.saturating_sub(res.ref_expansion_bytes);
            if !self.config.window_passes.is_empty() {
                let mut pass_problems = Vec::new();
                let exts = run_opts.extensions();
                for &ext_idx in &self.config.window_passes {
                    if !window_pass_may_match(exts[ext_idx].text_marks(), &old_p.src) {
                        continue;
                    }
                    exts[ext_idx].post_process(&mut TreeCtx::new(
                        &mut res.arena,
                        res.root,
                        &old_p.src,
                        &run_opts,
                        &mut pass_problems,
                    ));
                }
                for prob in pass_problems {
                    res.problems.push((0, prob));
                }
            }
            let kids = res.arena.children(res.root);
            let top_blocks_count = kids.len() as u32;
            let page_arena = PageArena::from_core_blocks(
                &res.arena,
                kids,
                0,
                &old_p.src,
                &mut self.page_scratch,
            );
            let problems = res
                .problems
                .into_iter()
                .map(|(_, p)| PageProblem {
                    message: p.message.into_boxed_str(),
                    span: RelSpan::new(
                        p.span.start.min(old_p.src.len()) as u32,
                        p.span.end.min(old_p.src.len()) as u32,
                    ),
                })
                .collect();
            let mut summary = PageSummary {
                defs: Arc::clone(&old_p.summary.defs),
                candidate_ref_labels: dedup_labels(
                    &mut obs_buf,
                    Some(&old_p.summary.candidate_ref_labels),
                ),
                headings: Box::default(),
                fn_defs: Box::default(),
                fn_refs: Box::default(),
            };
            extract_page_ast_summary(
                &page_arena,
                &old_p.src,
                extract_headings,
                extract_footnotes,
                &mut summary,
                Some(&old_p.summary),
                &mut self.page_scratch,
            );
            // Keep the EXACT same `PageId` on a `ref_invalidated` page so
            // `OrderTree` and `LinkDefIndex` buckets don't even move!
            let updated_page = Arc::new(BlockPage {
                id: old_p.id,
                src: Arc::clone(&old_p.src),
                utf16_len: old_p.utf16_len,
                top_blocks: top_blocks_count,
                first_block_line_offset: old_p.first_block_line_offset,
                ends_with_blank_line: old_p.ends_with_blank_line,
                last_block_unclosed: old_p.last_block_unclosed,
                last_block_span_end: old_p.last_block_span_end,
                last_block_tail_continues: old_p.last_block_tail_continues,
                last_block_is_paragraph: old_p.last_block_is_paragraph,
                starts_with_prologue: old_p.starts_with_prologue,
                has_open_definition_tail: old_p.has_open_definition_tail,
                arena: page_arena,
                problems,
                ref_expansion_bytes: res.ref_expansion_bytes.min(u32::MAX as usize) as u32,
                ref_capped: false,
                summary,
                cached_body_html: None,
                cached_body_html_utf16: 0,
            });
            self.scratch.keep_arena(res.arena);
            ref_invalidated_new_pages.push((*new_lidx, updated_page));
        }
        self.ref_obs_buf = obs_buf;

        // Remove any replaced page IDs from `stale_html_pages` / `fresh_after_stale`.
        if !self.stale_html_pages.is_empty() {
            let stale = Arc::make_mut(&mut self.stale_html_pages);
            for old_p in &replaced_pages {
                stale.remove(&old_p.id);
            }
            for (_, old_p) in &ref_invalidated_old_pages {
                stale.remove(&old_p.id);
            }
        }
        if !self.fresh_after_stale.is_empty() {
            let fresh = Arc::make_mut(&mut self.fresh_after_stale);
            for old_p in &replaced_pages {
                fresh.remove(&old_p.id);
            }
            for (_, old_p) in &ref_invalidated_old_pages {
                fresh.remove(&old_p.id);
            }
        }

        let new_win_len = new_window_pages.len();
        if self.stale_html_from_leaf < usize::MAX && start_leaf < self.stale_html_from_leaf {
            if final_end_leaf >= self.stale_html_from_leaf {
                self.stale_html_from_leaf = start_leaf;
            } else {
                self.stale_html_from_leaf =
                    self.stale_html_from_leaf - replaced_pages.len() + new_win_len;
            }
        }
        let ref_inv_lidxs: Vec<usize> = ref_invalidated_new_pages.iter().map(|&(i, _)| i).collect();

        // 11. Splice new window pages + ref-invalidated pages into `self.root`
        //     (1-for-1 fast path avoids cloning the `new_window_pages` Vec!).
        if start_leaf == final_end_leaf && new_window_pages.len() == 1 {
            self.root
                .replace_leaf(start_leaf, Arc::clone(&new_window_pages[0]))
                .map_err(InnerAction::Error)?;
        } else {
            self.root
                .splice_leaves(start_leaf, final_end_leaf + 1, new_window_pages.clone())
                .map_err(InnerAction::Error)?;
        }
        for (new_lidx, new_p) in &ref_invalidated_new_pages {
            self.root
                .replace_leaf(*new_lidx, Arc::clone(new_p))
                .map_err(InnerAction::Error)?;
        }

        // Adjust any partially-resumed deferred footnote cursor before
        // reconciling footnotes so preceding page splits/merges never shift
        // already-numbered leaves past `numbering_resume_leaf` AND tail
        // deletions at/before the cursor finalize cleanly instead of stranding!
        if extract_footnotes {
            self.indexes.footnotes.adjust_deferred_cursor(
                start_leaf,
                replaced_pages.len(),
                new_win_len,
                self.root.page_count(),
            );
        }

        // 12. Rebuild/diff `refs_by_label` for ALL reparsed pages (window + ref-invalidated).
        //     Borrow `replaced_pages` / `new_window_pages` directly with ZERO Vec clones
        //     in the common case where `ref_invalidated_old_pages` is empty!
        let mut all_removed_backing: Vec<Arc<BlockPage>> = Vec::new();
        let mut all_added_backing: Vec<Arc<BlockPage>> = Vec::new();
        let (removed_slice, added_slice): (&[Arc<BlockPage>], &[Arc<BlockPage>]) =
            if ref_invalidated_old_pages.is_empty() {
                (&replaced_pages, &new_window_pages)
            } else {
                all_removed_backing.reserve(replaced_pages.len() + ref_invalidated_old_pages.len());
                all_removed_backing.extend(replaced_pages.iter().cloned());
                for (_, old_p) in &ref_invalidated_old_pages {
                    all_removed_backing.push(Arc::clone(old_p));
                }
                all_added_backing.reserve(new_window_pages.len() + ref_invalidated_new_pages.len());
                all_added_backing.extend(new_window_pages.iter().cloned());
                for (_, new_p) in &ref_invalidated_new_pages {
                    all_added_backing.push(Arc::clone(new_p));
                }
                (&all_removed_backing, &all_added_backing)
            };

        if self
            .indexes
            .link_defs
            .update_refs(removed_slice, added_slice, &mut index_budget)
        {
            self.indexes.link_defs.rebuild_refs_from_tree(&self.root);
        }

        // 13. Reconcile `FootnoteIndex` FIRST (matching
        //     `footnotes` -> `heading_identifiers` registration order!) so
        //     headings containing `footnote_reference` nodes see exact
        //     resolved/unresolved status.
        let ref_inv_id_set: HashSet<PageId> = if ref_invalidated_old_pages.is_empty() {
            HashSet::new()
        } else {
            ref_invalidated_old_pages
                .iter()
                .map(|(_, p)| p.id)
                .collect()
        };
        let fn_reconcile = if extract_footnotes {
            self.indexes.footnotes.reconcile(
                removed_slice,
                added_slice,
                &ref_inv_id_set,
                &changed_labels,
                eager,
                &self.indexes.order,
                &self.root,
                &mut index_budget,
            )
        } else {
            indexes::FootnoteReconcileResult {
                dirty_body_pages: Vec::new(),
                dirty_block_ranges: Vec::new(),
                footer_changed: false,
                single_evicted_active_idx: None,
                deferred_lazy_defs_changed: None,
            }
        };
        #[cfg(test)]
        {
            self.last_edit_index_work = index_budget.used();
        }
        let fn_dirty_body = fn_reconcile.dirty_body_pages;
        let fn_dirty_block_ranges = fn_reconcile.dirty_block_ranges;
        let deferred_lazy_defs_changed = fn_reconcile.deferred_lazy_defs_changed;
        let mut footer_changed = fn_reconcile.footer_changed;
        let mut single_evicted_active_idx = fn_reconcile.single_evicted_active_idx;

        // 14. Seed `HeadingIndex` reconciliation from ALL
        //     semantically invalidated pages (edit window + `ref_invalidated` +
        //     any page whose footnote ref resolution changed on a heading!).
        let (slug_dirty_body, slug_dirty_fn_ids) = if extract_headings {
            let mut extra_h_pages: Vec<Arc<BlockPage>> = Vec::new();
            if extract_footnotes && !fn_dirty_body.is_empty() {
                let already_added: HashSet<PageId> = added_slice.iter().map(|p| p.id).collect();
                for &(lidx, pid) in &fn_dirty_body {
                    if already_added.contains(&pid) {
                        continue;
                    }
                    if let Some((p, _, _, _, _, _)) = self.root.get_leaf_with_offsets(lidx) {
                        if p.summary.headings.iter().any(|h| h.has_fn_ref) {
                            extra_h_pages.push(Arc::clone(p));
                        }
                    }
                }
            }
            let fn_ref = extract_footnotes.then_some(&self.indexes.footnotes);
            if extra_h_pages.is_empty() {
                self.indexes.headings.reconcile(
                    removed_slice,
                    added_slice,
                    fn_ref,
                    &self.indexes.order,
                    &self.root,
                )
            } else {
                let mut h_removed = Vec::with_capacity(removed_slice.len() + extra_h_pages.len());
                h_removed.extend(removed_slice.iter().cloned());
                h_removed.extend(extra_h_pages.iter().cloned());
                let mut h_added = Vec::with_capacity(added_slice.len() + extra_h_pages.len());
                h_added.extend(added_slice.iter().cloned());
                h_added.extend(extra_h_pages);
                self.indexes.headings.reconcile(
                    &h_removed,
                    &h_added,
                    fn_ref,
                    &self.indexes.order,
                    &self.root,
                )
            }
        } else {
            (Vec::new(), Vec::new())
        };

        // Return scratch Vecs (clearing them FIRST so `Arc::strong_count == 1`
        // on newly-spliced pages and `set_leaf_html` mutates in place!).
        drop(all_added_backing);
        drop(all_removed_backing);
        new_window_pages.clear();
        self.page_scratch.tmp_new_window = new_window_pages;
        drop(ref_invalidated_new_pages);
        drop(ref_invalidated_old_pages);

        // Cross-index footer invalidation: any heading inside a footnote
        // definition whose slug changed invalidates that footnote's `FooterCache`.
        if extract_footnotes && !slug_dirty_fn_ids.is_empty() {
            let (slug_evicted, slug_single) = self
                .indexes
                .footnotes
                .evict_footer_for_pages(&slug_dirty_fn_ids);
            if slug_evicted {
                if footer_changed {
                    if single_evicted_active_idx != slug_single {
                        single_evicted_active_idx = None;
                    }
                } else {
                    footer_changed = true;
                    single_evicted_active_idx = slug_single;
                }
            }
        }

        // 15. Collect extra dirty pages outside the edit window.
        let win_new_start = start_leaf;
        let win_new_end = start_leaf + new_win_len;
        let replaced_len = replaced_pages.len();
        let bulk_shrink =
            replaced_len >= new_win_len + 4 || self.root.page_count() * 4 < old_root.page_count();
        replaced_pages.clear();
        self.page_scratch.tmp_replaced = replaced_pages;

        // Check orphan footnote transition!
        let now_has_orphans = extract_footnotes && self.indexes.footnotes.has_orphans();

        #[cfg(any(test, feature = "_panic-test-hook"))]
        maybe_trigger_test_mid_edit_panic();

        // 16. Split Lazy vs Eager completion!
        if !eager {
            let new_win_block_range =
                block_range_for_leaves(&self.root, win_new_start, win_new_end);
            let dirty_block_ranges = if let Some(defs_changed) = deferred_lazy_defs_changed {
                // O(1) lazy footnote invalidation (`fn_label_lazy_viewport`):
                // start suffix invalidation at the earliest semantically changed
                // leaf across BOTH the physical edit window AND remote
                // reference-invalidated pages so intervening footnote numbers
                // never stay stale!
                let earliest_changed_leaf = ref_inv_lidxs
                    .iter()
                    .copied()
                    .fold(win_new_start, usize::min);
                let stale_from = if defs_changed {
                    0
                } else {
                    earliest_changed_leaf
                };
                self.stale_html_from_leaf = self.stale_html_from_leaf.min(stale_from);
                if !self.fresh_after_stale.is_empty() {
                    if let Some(set) = Arc::get_mut(&mut self.fresh_after_stale) {
                        set.clear();
                    } else {
                        self.fresh_after_stale = Arc::new(HashSet::new());
                    }
                }
                let total_blocks = self.root.total_blocks();
                if stale_from == 0 {
                    if total_blocks > 0 {
                        std::iter::once(0..total_blocks).collect()
                    } else {
                        Vec::new()
                    }
                } else {
                    // Strictly linear prefix merge + single-pass stale marking
                    // and range coalescing (zero sorting).
                    let page_count = self.root.page_count();
                    let prefix_extra = merge_sorted_extra_leaves(
                        &ref_inv_lidxs,
                        &slug_dirty_body,
                        &[],
                        stale_from,
                        page_count,
                    );
                    let prefix_win_start = win_new_start.min(stale_from);
                    let prefix_win_end = win_new_end.min(stale_from);
                    let prefix_win_range =
                        if prefix_win_start == win_new_start && prefix_win_end == win_new_end {
                            new_win_block_range.clone()
                        } else if prefix_win_start >= prefix_win_end {
                            0..0
                        } else {
                            block_range_for_leaves(&self.root, prefix_win_start, prefix_win_end)
                        };
                    let mut ranges = mark_stale_and_collect_dirty_block_ranges(
                        &self.root,
                        prefix_win_start,
                        prefix_win_end,
                        prefix_win_range,
                        &prefix_extra,
                        &mut self.stale_html_pages,
                    );
                    if stale_from < page_count {
                        let from_blk = self.root.get_leaf_with_offsets(stale_from).unwrap().3;
                        if from_blk < total_blocks {
                            if let Some(last) = ranges.last_mut() {
                                if from_blk <= last.end {
                                    last.end = last.end.max(total_blocks);
                                } else {
                                    ranges.push(from_blk..total_blocks);
                                }
                            } else {
                                ranges.push(from_blk..total_blocks);
                            }
                        }
                    }
                    ranges
                }
            } else if !now_has_orphans
                && !old_had_orphans
                && ref_inv_lidxs.is_empty()
                && slug_dirty_body.is_empty()
                && !fn_dirty_block_ranges.is_empty()
            {
                let stale = Arc::make_mut(&mut self.stale_html_pages);
                stale.reserve(fn_dirty_body.len());
                for (_, pid) in fn_dirty_body {
                    stale.insert(pid);
                }
                merge_win_and_fn_ranges(new_win_block_range.clone(), fn_dirty_block_ranges)
            } else {
                let sorted_extra_leaves = merge_sorted_extra_leaves(
                    &ref_inv_lidxs,
                    &slug_dirty_body,
                    &fn_dirty_body,
                    win_new_start,
                    win_new_end,
                );
                mark_stale_and_collect_dirty_block_ranges(
                    &self.root,
                    win_new_start,
                    win_new_end,
                    new_win_block_range.clone(),
                    &sorted_extra_leaves,
                    &mut self.stale_html_pages,
                )
            };

            if old_had_orphans || now_has_orphans {
                self.orphan_html_base = None;
                self.orphan_html_base_utf16 = 0;
                self.stale_html_from_leaf = 0;
                if !self.fresh_after_stale.is_empty() {
                    if let Some(set) = Arc::get_mut(&mut self.fresh_after_stale) {
                        set.clear();
                    } else {
                        self.fresh_after_stale = Arc::new(HashSet::new());
                    }
                }
            }
            if bulk_shrink {
                self.indexes.maybe_shrink(&self.root);
                self.maybe_trim_scratch();
            }
            self.html_materialized = false;
            self.revision = self.revision.saturating_add(1);
            return Ok(EditOutcome::Lazy(LazyInvalidation {
                base_revision,
                new_revision: self.revision,
                old_block_range: old_win_block_start..old_win_block_end,
                new_block_range: new_win_block_range,
                dirty_block_ranges,
                footer_dirty: footer_changed || now_has_orphans,
                fell_back_to_full: false,
            }));
        }

        // Eager orphan transition path.
        if old_had_orphans || now_has_orphans {
            self.orphan_html_base = None;
            self.orphan_html_base_utf16 = 0;
            self.stale_html_from_leaf = 0;
            if !self.fresh_after_stale.is_empty() {
                if let Some(set) = Arc::get_mut(&mut self.fresh_after_stale) {
                    set.clear();
                } else {
                    self.fresh_after_stale = Arc::new(HashSet::new());
                }
            }
            let full_src = self.root.collect_source();
            let parsed = parse_with(&full_src, &self.options);
            let rendered = zmark_core::basic_html::render_with(&parsed, &self.options);
            let _ = self
                .check_html_total_len(rendered.len() as u64, 0)
                .map_err(InnerAction::Error)?;
            let new_html: Arc<str> = Arc::from(rendered);
            if now_has_orphans {
                self.orphan_html_base_utf16 = utf16_len_u64(&new_html);
                self.orphan_html_base = Some(Arc::clone(&new_html));
            } else {
                self.materialize_all_html().map_err(InnerAction::Error)?;
            }
            if bulk_shrink {
                self.indexes.maybe_shrink(&self.root);
                self.maybe_trim_scratch();
            }
            self.html_materialized = true;
            self.revision = self.revision.saturating_add(1);
            let new_blocks = self.root.total_blocks();
            let new_bytes = self.root.total_bytes();
            let new_u16 = self.root.total_utf16();
            return Ok(EditOutcome::Eager(EagerEditReport {
                base_revision,
                new_revision: self.revision,
                patches: vec![HtmlSplice {
                    old_html_range: 0..old_total_html_len,
                    old_html_utf16_range: 0..old_total_html_utf16_len,
                    new_html,
                    old_block_range: 0..old_root.total_blocks(),
                    new_block_range: 0..new_blocks,
                    source_span: Span::new(0, new_bytes),
                    source_utf16_span: (0, new_u16),
                }],
                footer_patch: None,
                changed_spans: vec![Span::new(0, new_bytes)],
                fell_back_to_full: true,
            }));
        }

        // Eager path: linearly merge sorted extra dirty leaves outside the edit window.
        let sorted_extra_leaves = merge_sorted_extra_leaves(
            &ref_inv_lidxs,
            &slug_dirty_body,
            &fn_dirty_body,
            win_new_start,
            win_new_end,
        );

        // Render ONLY the dirty window pages + extra dirty pages!
        let mut win_new_byte_start = window_byte_start;
        let mut win_new_byte_end = window_byte_start;
        let mut win_new_u16_start = 0usize;
        let mut win_new_u16_end = 0usize;
        let mut win_new_block_start = old_win_block_start;
        let mut win_new_block_end = old_win_block_start;

        let win_new_html: Arc<str> = if win_new_start == win_new_end {
            // Entire window was deleted: find insertion point's utf16/block coords.
            if win_new_start < self.root.page_count() {
                let (_, b_start, u_start, blk_start, _, _) =
                    self.root.get_leaf_with_offsets(win_new_start).unwrap();
                win_new_byte_start = b_start;
                win_new_byte_end = b_start;
                win_new_u16_start = u_start;
                win_new_u16_end = u_start;
                win_new_block_start = blk_start;
                win_new_block_end = blk_start;
            } else {
                win_new_byte_start = self.root.total_bytes();
                win_new_byte_end = win_new_byte_start;
                win_new_u16_start = self.root.total_utf16();
                win_new_u16_end = win_new_u16_start;
                win_new_block_start = self.root.total_blocks();
                win_new_block_end = win_new_block_start;
            }
            Arc::from("")
        } else if win_new_end == win_new_start + 1 {
            // Single-page window fast path: zero intermediate String concatenation!
            let html = self
                .render_and_cache_leaf(win_new_start)
                .map_err(InnerAction::Error)?;
            let (p, b_start, u_start, blk_start, _, _) =
                self.root.get_leaf_with_offsets(win_new_start).unwrap();
            win_new_byte_start = b_start;
            win_new_byte_end = b_start + p.src.len();
            win_new_u16_start = u_start;
            win_new_u16_end = u_start + p.utf16_len as usize;
            win_new_block_start = blk_start;
            win_new_block_end = blk_start + p.top_blocks as usize;
            html
        } else {
            // Render & cache each window leaf and check total HTML length
            // BEFORE allocating the concatenated window buffer!
            let mut combined_len_u64 = 0u64;
            for (i, lidx) in (win_new_start..win_new_end).enumerate() {
                let html = self
                    .render_and_cache_leaf(lidx)
                    .map_err(InnerAction::Error)?;
                combined_len_u64 = checked_add_u64(combined_len_u64, html.len() as u64)
                    .map_err(InnerAction::Error)?;
                let (p, b_start, u_start, blk_start, _, _) =
                    self.root.get_leaf_with_offsets(lidx).unwrap();
                if i == 0 {
                    win_new_byte_start = b_start;
                    win_new_u16_start = u_start;
                    win_new_block_start = blk_start;
                }
                win_new_byte_end = b_start + p.src.len();
                win_new_u16_end = u_start + p.utf16_len as usize;
                win_new_block_end = blk_start + p.top_blocks as usize;
            }
            let _ = self
                .check_html_total_len(self.root.total_html_bytes(), 0)
                .map_err(InnerAction::Error)?;
            let combined_cap =
                checked_u64_to_usize(combined_len_u64).map_err(InnerAction::Error)?;
            let mut combined = String::with_capacity(combined_cap);
            for lidx in win_new_start..win_new_end {
                if let Some((p, _, _, _, _, _)) = self.root.get_leaf_with_offsets(lidx) {
                    if let Some(h) = &p.cached_body_html {
                        combined.push_str(h);
                    }
                }
            }
            Arc::from(combined)
        };

        let mut raw_splices: Vec<HtmlSplice> = Vec::with_capacity(1 + sorted_extra_leaves.len());
        let mut changed_spans: Vec<Span> = Vec::with_capacity(1 + sorted_extra_leaves.len());

        raw_splices.push(HtmlSplice {
            old_html_range: old_win_html_start..old_win_html_end,
            old_html_utf16_range: old_win_html_utf16_start..old_win_html_utf16_end,
            new_html: win_new_html,
            old_block_range: old_win_block_start..old_win_block_end,
            new_block_range: win_new_block_start..win_new_block_end,
            source_span: Span::new(win_new_byte_start, win_new_byte_end),
            source_utf16_span: (win_new_u16_start, win_new_u16_end),
        });
        changed_spans.push(Span::new(win_new_byte_start, win_new_byte_end));

        for &new_lidx in &sorted_extra_leaves {
            let old_lidx = map_new_leaf_to_old(new_lidx, start_leaf, replaced_len, new_win_len);
            let (old_p, _, _, old_blk_start, old_html_start_u64, old_html_utf16_start_u64) =
                old_root.get_leaf_with_offsets(old_lidx).unwrap();
            let old_html_start =
                checked_u64_to_usize(old_html_start_u64).map_err(InnerAction::Error)?;
            let old_html_end = checked_u64_to_usize(
                checked_add_u64(
                    old_html_start_u64,
                    old_p
                        .cached_body_html
                        .as_ref()
                        .map_or(0, |h| h.len() as u64),
                )
                .map_err(InnerAction::Error)?,
            )
            .map_err(InnerAction::Error)?;
            let old_html_utf16_start =
                checked_u64_to_usize(old_html_utf16_start_u64).map_err(InnerAction::Error)?;
            let old_html_utf16_end = checked_u64_to_usize(
                checked_add_u64(old_html_utf16_start_u64, old_p.cached_body_html_utf16)
                    .map_err(InnerAction::Error)?,
            )
            .map_err(InnerAction::Error)?;
            let old_blk_end = old_blk_start + old_p.top_blocks as usize;

            let new_html = self
                .render_and_cache_leaf(new_lidx)
                .map_err(InnerAction::Error)?;
            let (new_p, b_start, u_start, blk_start, _, _) =
                self.root.get_leaf_with_offsets(new_lidx).unwrap();
            let b_end = b_start + new_p.src.len();
            let u_end = u_start + new_p.utf16_len as usize;
            let blk_end = blk_start + new_p.top_blocks as usize;

            if old_p.cached_body_html.as_deref() != Some(new_html.as_ref()) {
                raw_splices.push(HtmlSplice {
                    old_html_range: old_html_start..old_html_end,
                    old_html_utf16_range: old_html_utf16_start..old_html_utf16_end,
                    new_html,
                    old_block_range: old_blk_start..old_blk_end,
                    new_block_range: blk_start..blk_end,
                    source_span: Span::new(b_start, b_end),
                    source_utf16_span: (u_start, u_end),
                });
                changed_spans.push(Span::new(b_start, b_end));
            }
        }

        // Materialize footer ONLY when changed — using single-`<li>` fast path
        // for `fn_body` edits to avoid rebuilding the entire footer string!
        let footer_patch = if extract_footnotes && footer_changed {
            let new_tot_blocks = self.root.total_blocks();
            let new_tot_bytes = self.root.total_bytes();
            let new_tot_u16 = self.root.total_utf16();

            let single_splice = match single_evicted_active_idx {
                Some(aidx) => self
                    .indexes
                    .footnotes
                    .try_update_single_footer_entry(
                        aidx,
                        &self.options,
                        &self.config.footnote_id_prefix,
                        self.config.heading_ext_idx,
                        &self.config.heading_id_prefix,
                        &self.indexes.headings,
                        &self.indexes.order,
                        &self.root,
                        &mut self.scratch,
                        &mut self.page_scratch,
                    )
                    .map_err(InnerAction::Error)?,
                None => None,
            };

            if let Some(upd) = single_splice {
                let _ = self
                    .check_html_total_len(
                        self.root.total_html_bytes(),
                        self.indexes.footnotes.footer_byte_len(),
                    )
                    .map_err(InnerAction::Error)?;
                let splice_start = checked_u64_to_usize(
                    checked_add_u64(old_body_html_len as u64, upd.byte_offset)
                        .map_err(InnerAction::Error)?,
                )
                .map_err(InnerAction::Error)?;
                let splice_end = checked_u64_to_usize(
                    checked_add_u64(splice_start as u64, upd.old_byte_len)
                        .map_err(InnerAction::Error)?,
                )
                .map_err(InnerAction::Error)?;
                let splice_u16_start = checked_u64_to_usize(
                    checked_add_u64(old_body_html_utf16_len as u64, upd.utf16_offset)
                        .map_err(InnerAction::Error)?,
                )
                .map_err(InnerAction::Error)?;
                let splice_u16_end = checked_u64_to_usize(
                    checked_add_u64(splice_u16_start as u64, upd.old_utf16_len)
                        .map_err(InnerAction::Error)?,
                )
                .map_err(InnerAction::Error)?;
                Some(HtmlSplice {
                    old_html_range: splice_start..splice_end,
                    old_html_utf16_range: splice_u16_start..splice_u16_end,
                    new_html: upd.new_li,
                    old_block_range: old_root.total_blocks()..old_root.total_blocks(),
                    new_block_range: new_tot_blocks..new_tot_blocks,
                    source_span: Span::new(new_tot_bytes, new_tot_bytes),
                    source_utf16_span: (new_tot_u16, new_tot_u16),
                })
            } else {
                // Materialize cache and validate checked total HTML length
                // BEFORE allocating `new_footer_str`!
                self.ensure_footer_materialized(None)
                    .map_err(InnerAction::Error)?;
                let footer_bytes = self.indexes.footnotes.footer_byte_len();
                let _ = self
                    .check_html_total_len(self.root.total_html_bytes(), footer_bytes)
                    .map_err(InnerAction::Error)?;
                if old_body_html_len == old_total_html_len && footer_bytes == 0 {
                    None
                } else {
                    let footer_cap =
                        checked_u64_to_usize(footer_bytes).map_err(InnerAction::Error)?;
                    let mut new_footer_str = String::with_capacity(footer_cap);
                    self.indexes
                        .footnotes
                        .append_cached_footer_into(&mut new_footer_str)
                        .map_err(InnerAction::Error)?;
                    Some(HtmlSplice {
                        old_html_range: old_body_html_len..old_total_html_len,
                        old_html_utf16_range: old_body_html_utf16_len..old_total_html_utf16_len,
                        new_html: Arc::from(new_footer_str),
                        old_block_range: old_root.total_blocks()..old_root.total_blocks(),
                        new_block_range: new_tot_blocks..new_tot_blocks,
                        source_span: Span::new(new_tot_bytes, new_tot_bytes),
                        source_utf16_span: (new_tot_u16, new_tot_u16),
                    })
                }
            }
        } else {
            let footer_bytes = if extract_footnotes {
                self.indexes.footnotes.footer_byte_len()
            } else {
                0
            };
            let _ = self
                .check_html_total_len(self.root.total_html_bytes(), footer_bytes)
                .map_err(InnerAction::Error)?;
            None
        };

        // Sort & coalesce adjacent body splices deterministically.
        let patches = coalesce_splices(raw_splices);
        changed_spans.sort_by_key(|s| (s.start, s.end));

        if bulk_shrink {
            self.indexes.maybe_shrink(&self.root);
            self.maybe_trim_scratch();
        }
        self.revision = self.revision.saturating_add(1);
        self.html_materialized = true;
        Ok(EditOutcome::Eager(EagerEditReport {
            base_revision,
            new_revision: self.revision,
            patches,
            footer_patch,
            changed_spans,
            fell_back_to_full: false,
        }))
    }
}

enum EditOutcome {
    Eager(EagerEditReport),
    Lazy(LazyInvalidation),
}

enum InnerAction {
    NeedFullReplay,
    Error(EditError),
}

/// Returns the 0-suffix initial sync boundary `(initial_len, end_leaf + 1)`
/// when `old_root[end_leaf]` ended neutrally and `old_root[end_leaf + 1]`
/// starts cleanly on a line boundary.
fn streaming_initial_sync_boundary(
    old_root: &BTreeRoot,
    end_leaf: usize,
    page_count: usize,
    initial_len: usize,
    reaches_back: bool,
) -> Option<(usize, usize)> {
    let cursor_leaf = end_leaf + 1;
    if cursor_leaf >= page_count {
        return None;
    }
    let prev_neutral = old_root
        .get_leaf_with_offsets(end_leaf)
        .is_some_and(|(p, _, _, _, _, _)| p.is_neutral_after(reaches_back));
    if !prev_neutral {
        return None;
    }
    old_root
        .get_leaf_with_offsets(cursor_leaf)
        .and_then(|(next_old, _, _, _, _, _)| {
            next_old
                .first_block_line_offset
                .map(|_| (initial_len, cursor_leaf))
        })
}

/// Progressive chunked streaming Phase-1 fallback used when `final_window_src`
/// did not synchronize at `end_leaf + 1`.
///
/// Appends suffix leaves progressively in geometrically growing chunks
/// (`16 KiB`, then `max(32 KiB, initial_len)`, doubling thereafter) stopping at
/// the first eligible neutral sync boundary, keeping both peak copied suffix
/// bytes and total parse work strictly `O(initial_len + sync_dist)`.
#[allow(clippy::too_many_arguments)]
fn run_streaming_fallback_chunks<'a>(
    old_root: &BTreeRoot,
    final_window_src: &'a mut String,
    end_leaf: usize,
    page_count: usize,
    reaches_back: bool,
    run_opts: &Options,
    claim_prologue: bool,
    scratch: &mut FragmentScratch,
) -> (zmark_core::parser::FragmentBlocks<'a>, usize, usize) {
    let initial_len = final_window_src.len();
    let mut prev_neutral = old_root
        .get_leaf_with_offsets(end_leaf)
        .is_some_and(|(p, _, _, _, _, _)| p.is_neutral_after(reaches_back));
    let mut cursor_leaf = end_leaf + 1;
    let mut sync_boundaries: Vec<(usize, usize)> = Vec::new();
    let mut chunk_budget = MAX_PROBE_BYTES;
    let mut chunk_idx = 0usize;
    let mut max_suffix_bytes = 0usize;
    let mut found_sync: Option<usize> = None;

    while cursor_leaf < page_count {
        let chunk_start_len = final_window_src.len();
        let mut appended_any = false;
        let mut cur_len = final_window_src.len();
        let mut next_cursor = cursor_leaf;

        old_root.for_each_leaf_range_while(cursor_leaf, page_count, &mut |next_idx, next_old| {
            let is_eligible = prev_neutral && next_old.first_block_line_offset.is_some();
            if is_eligible {
                sync_boundaries.push((cur_len, next_idx));
            }
            // Check `next_old.src.len()` BEFORE appending so an oversized
            // leaf sitting right after an already-recorded sync boundary is
            // NEVER copied before parsing tests that sync boundary!
            if appended_any
                && !sync_boundaries.is_empty()
                && cur_len.saturating_sub(chunk_start_len) + next_old.src.len() > chunk_budget
            {
                return false;
            }
            final_window_src.push_str(&next_old.src);
            cur_len = final_window_src.len();
            prev_neutral = next_old.is_neutral_after(reaches_back);
            next_cursor = next_idx + 1;
            appended_any = true;
            true
        });

        // Also offer a sync boundary at the end of this chunk if the very next
        // uncopied leaf is neutral-startable!
        if next_cursor < page_count && prev_neutral {
            if let Some((after_old, _, _, _, _, _)) = old_root.get_leaf_with_offsets(next_cursor) {
                if after_old.first_block_line_offset.is_some() {
                    let b = (cur_len, next_cursor);
                    if sync_boundaries.last().copied() != Some(b) {
                        sync_boundaries.push(b);
                    }
                }
            }
        }

        cursor_leaf = next_cursor;
        max_suffix_bytes = max_suffix_bytes.max(final_window_src.len().saturating_sub(initial_len));

        if cursor_leaf >= page_count {
            break;
        }

        if !sync_boundaries.is_empty() {
            let (p1, synced) = parse_fragment_blocks_until_sync(
                final_window_src.as_str(),
                &sync_boundaries,
                reaches_back,
                run_opts,
                claim_prologue,
                scratch,
            );
            if let Some(next_leaf) = synced {
                let sync_off = p1.source.len();
                p1.recycle_into(scratch);
                final_window_src.truncate(sync_off);
                found_sync = Some(next_leaf);
                break;
            }
            p1.recycle_into(scratch);
            sync_boundaries.clear();
        }

        chunk_idx += 1;
        chunk_budget = if chunk_idx == 1 {
            (chunk_budget.saturating_mul(2)).max(initial_len)
        } else {
            chunk_budget.saturating_mul(2)
        };
    }

    if let Some(next_leaf) = found_sync {
        let mut p1 =
            parse_fragment_blocks(final_window_src.as_str(), run_opts, claim_prologue, scratch);
        p1.last_block_unclosed = false;
        p1.has_open_definition_tail = false;
        (p1, next_leaf - 1, max_suffix_bytes)
    } else {
        let (p1, synced_next_leaf) = parse_fragment_blocks_until_sync(
            final_window_src.as_str(),
            &sync_boundaries,
            reaches_back,
            run_opts,
            claim_prologue,
            scratch,
        );
        let f_end = match synced_next_leaf {
            Some(next_leaf) => next_leaf - 1,
            None => page_count - 1,
        };
        (p1, f_end, max_suffix_bytes)
    }
}

/// Strictly linear 3-way sorted merge of document-order dirty leaf streams
/// outside `win_start..win_end`, eliminating `HashSet`, `sort_unstable`, and
/// `OrderTree::leaf_index_of` climbs.
fn merge_sorted_extra_leaves(
    ref_inv_lidxs: &[usize],
    slug_dirty: &[(usize, PageId)],
    fn_dirty: &[(usize, PageId)],
    win_start: usize,
    win_end: usize,
) -> Vec<usize> {
    if ref_inv_lidxs.is_empty() && slug_dirty.is_empty() && fn_dirty.is_empty() {
        return Vec::new();
    }
    let mut it_a = ref_inv_lidxs
        .iter()
        .copied()
        .filter(|&i| i < win_start || i >= win_end);
    let mut it_b = slug_dirty
        .iter()
        .map(|&(lidx, _)| lidx)
        .filter(|&i| i < win_start || i >= win_end);
    let mut it_c = fn_dirty
        .iter()
        .map(|&(lidx, _)| lidx)
        .filter(|&i| i < win_start || i >= win_end);

    let mut a = it_a.next();
    let mut b = it_b.next();
    let mut c = it_c.next();
    let mut out = Vec::with_capacity(
        ref_inv_lidxs
            .len()
            .max(slug_dirty.len())
            .max(fn_dirty.len()),
    );
    loop {
        let min_val = [a, b, c].into_iter().flatten().min();
        let Some(v) = min_val else {
            break;
        };
        if out.last() != Some(&v) {
            out.push(v);
        }
        if a == Some(v) {
            a = it_a.next();
        }
        if b == Some(v) {
            b = it_b.next();
        }
        if c == Some(v) {
            c = it_c.next();
        }
    }
    out
}

#[inline]
fn checked_u64_to_usize(v: u64) -> Result<usize, EditError> {
    usize::try_from(v).map_err(|_| EditError::HtmlLengthOverflow)
}

#[inline]
fn checked_add_u64(a: u64, b: u64) -> Result<u64, EditError> {
    a.checked_add(b).ok_or(EditError::HtmlLengthOverflow)
}

#[inline]
fn checked_add_usize(a: usize, b: usize) -> Result<usize, EditError> {
    a.checked_add(b).ok_or(EditError::HtmlLengthOverflow)
}

/// Exact pre-lookahead forward convergence predicate (`closes_at_line_boundary`).
/// Enforces the same strict closure invariant (`prev.end < pre_lookahead_len`)
/// as backward selection (`is_neutral_after`) and streaming fallback (N4).
fn closes_at_line_boundary(
    parsed: &zmark_core::parser::FragmentBlocks<'_>,
    probe_src: &str,
    pre_lookahead_len: usize,
    indent_off: usize,
    reaches_back: bool,
) -> bool {
    let children = parsed.arena.children(parsed.root);
    let Some((&last, before)) = children.split_last() else {
        return false;
    };
    let last_span = parsed.arena.span(last);
    if last_span.start != pre_lookahead_len + indent_off {
        return false;
    }
    if line_start_of(probe_src, last_span.start) != pre_lookahead_len {
        return false;
    }
    if !before
        .iter()
        .all(|&id| parsed.arena.span(id).end < pre_lookahead_len)
    {
        return false;
    }
    if let Some(&prev) = before.last() {
        let kind = parsed.arena.kind(prev);
        if block_tail_continues(kind) || (reaches_back && matches!(kind, Node::Paragraph)) {
            return false;
        }
    }
    if parsed.has_open_definition_tail {
        return false;
    }
    // No definition may straddle or live after `pre_lookahead_len`.
    if parsed.defs.iter().any(|d| d.span.end > pre_lookahead_len) {
        return false;
    }
    // No block-level problem (other than one emitted by `last`) may straddle `pre_lookahead_len`.
    let last_idx = before.len();
    for &(blk_idx, ref prob) in &parsed.block_problems {
        if blk_idx != last_idx && prob.span.end > pre_lookahead_len {
            return false;
        }
    }
    true
}

/// Partition descriptor for splitting a Phase-1 parse into `BlockPage`s.
struct PagePartition {
    byte_start: usize,
    byte_end: usize,
    block_start: usize,
    block_end: usize,
}

fn partition_top_blocks_into(
    source: &str,
    arena: &zmark_core::arena::Arena<'_>,
    top_blocks: &[zmark_core::arena::NodeId],
    defs: &[zmark_core::node::SpannedDef<'_>],
    reaches_back: bool,
    out: &mut Vec<(usize, usize, usize, usize)>,
) {
    out.clear();
    if source.is_empty() {
        return;
    }
    if top_blocks.is_empty() {
        out.push((0, source.len(), 0, 0));
        return;
    }

    let mut cur_byte_start = 0usize;
    let mut cur_block_start = 0usize;
    let mut def_idx = 0usize;

    for i in 1..top_blocks.len() {
        let block_count = i - cur_block_start;
        let blk_start = arena.span(top_blocks[i]).start;
        if blk_start > source.len() {
            continue;
        }
        let cut_byte = line_start_of(source, blk_start);
        if cut_byte <= cur_byte_start || cut_byte >= source.len() {
            continue;
        }
        let cur_bytes = cut_byte - cur_byte_start;
        let want_cut = block_count >= TARGET_MAX_BLOCKS
            || (block_count >= TARGET_MIN_BLOCKS && cur_bytes >= 1024)
            || cur_bytes >= TARGET_MAX_BYTES;
        if !want_cut {
            continue;
        }
        if !source.as_bytes()[cut_byte..blk_start]
            .iter()
            .all(|&b| b == b' ' || b == b'\t')
        {
            continue;
        }
        let prev_id = top_blocks[i - 1];
        if arena.span(prev_id).end > cut_byte {
            continue;
        }
        while def_idx < defs.len() && defs[def_idx].span.end <= cut_byte {
            def_idx += 1;
        }
        if def_idx < defs.len() && defs[def_idx].span.start < cut_byte {
            continue;
        }
        let prev_kind = arena.kind(prev_id);
        let neutral = ends_with_blank_line(&source[cur_byte_start..cut_byte])
            && arena.span(prev_id).end < cut_byte
            && !block_tail_continues(prev_kind)
            && !(reaches_back && matches!(prev_kind, Node::Paragraph));
        let force_cut = block_count >= TARGET_MAX_BLOCKS * 2 || cur_bytes >= TARGET_MAX_BYTES * 2;
        if !neutral && !force_cut {
            continue;
        }
        out.push((cur_byte_start, cut_byte, cur_block_start, i));
        cur_byte_start = cut_byte;
        cur_block_start = i;
    }

    out.push((
        cur_byte_start,
        source.len(),
        cur_block_start,
        top_blocks.len(),
    ));
}

/// Partitions `source` (and its `top_blocks` in `arena`) into contiguous
/// whole-line `BlockPage` ranges targeting `16..32` blocks / `<= 4 KiB` per page.
fn partition_top_blocks(
    source: &str,
    arena: &zmark_core::arena::Arena<'_>,
    top_blocks: &[zmark_core::arena::NodeId],
    defs: &[zmark_core::node::SpannedDef<'_>],
    reaches_back: bool,
) -> Vec<PagePartition> {
    if source.is_empty() {
        return Vec::new();
    }
    if top_blocks.is_empty() {
        return vec![PagePartition {
            byte_start: 0,
            byte_end: source.len(),
            block_start: 0,
            block_end: 0,
        }];
    }

    let mut out = Vec::new();
    let mut cur_byte_start = 0usize;
    let mut cur_block_start = 0usize;
    let mut def_idx = 0usize;

    for i in 1..top_blocks.len() {
        let block_count = i - cur_block_start;
        let blk_start = arena.span(top_blocks[i]).start;
        if blk_start > source.len() {
            continue;
        }
        let cut_byte = line_start_of(source, blk_start);
        if cut_byte <= cur_byte_start || cut_byte >= source.len() {
            continue;
        }
        let cur_bytes = cut_byte - cur_byte_start;
        let want_cut = block_count >= TARGET_MAX_BLOCKS
            || (block_count >= TARGET_MIN_BLOCKS && cur_bytes >= 1024)
            || cur_bytes >= TARGET_MAX_BYTES;
        if !want_cut {
            continue;
        }
        // Only cut when the line start before `top_blocks[i]` contains only
        // spaces/tabs and `top_blocks[i-1]` ended at or before `cut_byte`.
        if !source.as_bytes()[cut_byte..blk_start]
            .iter()
            .all(|&b| b == b' ' || b == b'\t')
        {
            continue;
        }
        let prev_id = top_blocks[i - 1];
        if arena.span(prev_id).end > cut_byte {
            continue;
        }
        // Advance `def_idx` and ensure no definition straddles `cut_byte`.
        while def_idx < defs.len() && defs[def_idx].span.end <= cut_byte {
            def_idx += 1;
        }
        if def_idx < defs.len() && defs[def_idx].span.start < cut_byte {
            continue;
        }
        // Prefer cutting at a neutral boundary unless we've grown well past target size.
        let prev_kind = arena.kind(prev_id);
        let neutral = ends_with_blank_line(&source[cur_byte_start..cut_byte])
            && arena.span(prev_id).end < cut_byte
            && !block_tail_continues(prev_kind)
            && !(reaches_back && matches!(prev_kind, Node::Paragraph));
        let force_cut = block_count >= TARGET_MAX_BLOCKS * 2 || cur_bytes >= TARGET_MAX_BYTES * 2;
        if !neutral && !force_cut {
            continue;
        }
        out.push(PagePartition {
            byte_start: cur_byte_start,
            byte_end: cut_byte,
            block_start: cur_block_start,
            block_end: i,
        });
        cur_byte_start = cut_byte;
        cur_block_start = i;
    }

    out.push(PagePartition {
        byte_start: cur_byte_start,
        byte_end: source.len(),
        block_start: cur_block_start,
        block_end: top_blocks.len(),
    });
    out
}

/// Returns `true` if a `BlockLocalPass` declaring `marks` could possibly find
/// any matching text node inside `src` (accounting for HTML character
/// references starting with `&` that could decode into a mark byte).
#[inline]
fn window_pass_may_match(marks: &[u8], src: &str) -> bool {
    if marks.is_empty() {
        return true;
    }
    src.as_bytes()
        .iter()
        .any(|&b| b == b'&' || marks.contains(&b))
}

fn dedup_labels(buf: &mut RefLabelBuf, prev: Option<&Arc<[Arc<str>]>>) -> Arc<[Arc<str>]> {
    if buf.is_empty() {
        return Arc::from([]);
    }
    buf.sort_and_dedup();
    if let Some(prev_arc) = prev {
        if prev_arc.len() == buf.iter().len()
            && prev_arc
                .iter()
                .zip(buf.iter())
                .all(|(p, s)| p.as_ref() == s)
        {
            return Arc::clone(prev_arc);
        }
    }
    buf.iter()
        .map(|s| {
            if let Some(prev_arc) = prev {
                if let Ok(idx) = prev_arc.binary_search_by(|p| p.as_ref().cmp(s)) {
                    return Arc::clone(&prev_arc[idx]);
                }
            }
            Arc::from(s)
        })
        .collect()
}

fn merge_win_and_fn_ranges(
    win_range: Range<usize>,
    mut fn_ranges: Vec<Range<usize>>,
) -> Vec<Range<usize>> {
    if win_range.start >= win_range.end {
        return fn_ranges;
    }
    // `fn_ranges` is already sorted and non-overlapping. Insert `win_range`
    // in sorted position and coalesce.
    let pos = fn_ranges.partition_point(|r| r.start < win_range.start);
    fn_ranges.insert(pos, win_range);
    let mut coalesced: Vec<Range<usize>> = Vec::with_capacity(fn_ranges.len());
    for r in fn_ranges {
        if let Some(last) = coalesced.last_mut() {
            if r.start <= last.end {
                last.end = last.end.max(r.end);
                continue;
            }
        }
        coalesced.push(r);
    }
    coalesced
}

#[inline]
fn map_new_leaf_to_old(
    new_lidx: usize,
    win_start: usize,
    old_win_len: usize,
    new_win_len: usize,
) -> usize {
    if new_lidx < win_start {
        new_lidx
    } else {
        new_lidx - new_win_len + old_win_len
    }
}

fn block_range_for_leaves(tree: &BTreeRoot, start_leaf: usize, end_leaf: usize) -> Range<usize> {
    if start_leaf >= end_leaf {
        let pos = if start_leaf < tree.page_count() {
            tree.get_leaf_with_offsets(start_leaf).unwrap().3
        } else {
            tree.total_blocks()
        };
        return pos..pos;
    }
    let (_, _, _, b_start, _, _) = tree.get_leaf_with_offsets(start_leaf).unwrap();
    let (last_p, _, _, last_b_start, _, _) = tree.get_leaf_with_offsets(end_leaf - 1).unwrap();
    b_start..(last_b_start + last_p.top_blocks as usize)
}

/// Marks `stale_html_pages` for `extra_leaves` (strictly ascending and disjoint
/// from `win_start..win_end`) and returns coalesced dirty block ranges for
/// `win_start..win_end` union `extra_leaves`.
///
/// Uses ONE sequential `O(P)` `for_each_leaf` pass (zero B-tree descents, zero
/// sorting) whenever `extra_leaves` reaches the depth-aware crossover
/// `K * depth >= P`, and at most ONE `get_leaf_with_offsets` per extra leaf
/// (reusing the caller's precomputed `win_range`) otherwise — guaranteeing
/// `O(min(K * depth, P)) = O(min(K log P, P))` across all tree depths.
fn mark_stale_and_collect_dirty_block_ranges(
    tree: &BTreeRoot,
    win_start: usize,
    win_end: usize,
    win_range: Range<usize>,
    extra_leaves: &[usize],
    stale_html_pages: &mut Arc<HashSet<PageId>>,
) -> Vec<Range<usize>> {
    mark_stale_and_collect_dirty_block_ranges_counted(
        tree,
        win_start,
        win_end,
        win_range,
        extra_leaves,
        stale_html_pages,
    )
    .0
}

fn mark_stale_and_collect_dirty_block_ranges_counted(
    tree: &BTreeRoot,
    win_start: usize,
    win_end: usize,
    win_range: Range<usize>,
    extra_leaves: &[usize],
    stale_html_pages: &mut Arc<HashSet<PageId>>,
) -> (Vec<Range<usize>>, usize, usize) {
    let mut coalesced: Vec<Range<usize>> = Vec::with_capacity(extra_leaves.len().min(64) + 1);
    let mut push_coalesced = |r: Range<usize>| {
        if r.start >= r.end {
            return;
        }
        if let Some(last) = coalesced.last_mut() {
            if r.start <= last.end {
                last.end = last.end.max(r.end);
                return;
            }
        }
        coalesced.push(r);
    };

    let page_count = tree.page_count();
    let depth = tree.depth().max(1);
    if extra_leaves.len().saturating_mul(depth) >= page_count && !extra_leaves.is_empty() {
        let mut extra_cur = 0usize;
        let mut leaf_idx = 0usize;
        let mut cur_block = 0usize;
        let mut stale_reserved = false;
        let mut leaf_visits = 0usize;
        tree.for_each_leaf(&mut |page| {
            leaf_visits += 1;
            let p_blocks = page.top_blocks as usize;
            let in_win = leaf_idx >= win_start && leaf_idx < win_end;
            let in_extra = if extra_cur < extra_leaves.len() && extra_leaves[extra_cur] == leaf_idx
            {
                extra_cur += 1;
                true
            } else {
                false
            };
            if in_extra && page.cached_body_html.is_some() {
                let set = Arc::make_mut(stale_html_pages);
                if !stale_reserved {
                    set.reserve(extra_leaves.len());
                    stale_reserved = true;
                }
                set.insert(page.id);
            }
            if in_win || in_extra {
                push_coalesced(cur_block..(cur_block + p_blocks));
            }
            cur_block += p_blocks;
            leaf_idx += 1;
        });
        return (coalesced, 0, leaf_visits);
    }

    let split = extra_leaves.partition_point(|&lidx| lidx < win_start);
    let mut stale_reserved = false;
    let mut descents = 0usize;
    for &lidx in &extra_leaves[..split] {
        descents += 1;
        let (p, _, _, b_start, _, _) = tree.get_leaf_with_offsets(lidx).unwrap();
        if p.cached_body_html.is_some() {
            let set = Arc::make_mut(stale_html_pages);
            if !stale_reserved {
                set.reserve(extra_leaves.len());
                stale_reserved = true;
            }
            set.insert(p.id);
        }
        push_coalesced(b_start..(b_start + p.top_blocks as usize));
    }
    push_coalesced(win_range);
    for &lidx in &extra_leaves[split..] {
        descents += 1;
        let (p, _, _, b_start, _, _) = tree.get_leaf_with_offsets(lidx).unwrap();
        if p.cached_body_html.is_some() {
            let set = Arc::make_mut(stale_html_pages);
            if !stale_reserved {
                set.reserve(extra_leaves.len());
                stale_reserved = true;
            }
            set.insert(p.id);
        }
        push_coalesced(b_start..(b_start + p.top_blocks as usize));
    }
    (coalesced, descents, 0)
}

/// Sorts body splices by `old_html_range.start` and coalesces adjacent
/// (touching) ranges in strictly linear `O(total_bytes)` time (one allocation
/// per contiguous run) so `patches` is strictly sorted and non-overlapping.
fn coalesce_splices(mut splices: Vec<HtmlSplice>) -> Vec<HtmlSplice> {
    if splices.len() <= 1 {
        return splices;
    }
    splices.sort_by_key(|s| (s.old_html_range.start, s.old_html_range.end));
    let mut out: Vec<HtmlSplice> = Vec::new();
    let mut run_start = 0usize;
    let n = splices.len();
    while run_start < n {
        let mut run_end = run_start + 1;
        let mut cur_old_end = splices[run_start].old_html_range.end;
        let mut cur_old_utf16_end = splices[run_start].old_html_utf16_range.end;
        while run_end < n && splices[run_end].old_html_range.start <= cur_old_end {
            debug_assert_eq!(splices[run_end].old_html_range.start, cur_old_end);
            debug_assert_eq!(
                splices[run_end].old_html_utf16_range.start,
                cur_old_utf16_end
            );
            cur_old_end = splices[run_end].old_html_range.end;
            cur_old_utf16_end = splices[run_end].old_html_utf16_range.end;
            run_end += 1;
        }
        if run_end == run_start + 1 {
            out.push(splices[run_start].clone());
        } else {
            let run = &splices[run_start..run_end];
            let total_bytes: usize = run.iter().map(|s| s.new_html.len()).sum();
            let mut merged = String::with_capacity(total_bytes);
            let mut src_start = run[0].source_span.start;
            let mut src_end = run[0].source_span.end;
            let mut u16_start = run[0].source_utf16_span.0;
            let mut u16_end = run[0].source_utf16_span.1;
            for s in run {
                merged.push_str(&s.new_html);
                src_start = src_start.min(s.source_span.start);
                src_end = src_end.max(s.source_span.end);
                u16_start = u16_start.min(s.source_utf16_span.0);
                u16_end = u16_end.max(s.source_utf16_span.1);
            }
            let last = &run[run.len() - 1];
            out.push(HtmlSplice {
                old_html_range: run[0].old_html_range.start..last.old_html_range.end,
                old_html_utf16_range: run[0].old_html_utf16_range.start
                    ..last.old_html_utf16_range.end,
                new_html: Arc::from(merged),
                old_block_range: run[0].old_block_range.start..last.old_block_range.end,
                new_block_range: run[0].new_block_range.start..last.new_block_range.end,
                source_span: Span::new(src_start, src_end),
                source_utf16_span: (u16_start, u16_end),
            });
        }
        run_start = run_end;
    }
    out
}

#[cfg(test)]
impl IncrementalDoc {
    /// Sets a synthetic HTML byte-length cap to test atomic rollback on
    /// `EditError::HtmlLengthOverflow`.
    pub(crate) fn set_test_html_limit(&mut self, limit: Option<u64>) {
        self.test_html_limit = limit;
    }

    /// Asserts internal B-tree invariants for testing.
    pub(crate) fn assert_btree_invariants(&self) {
        self.root.assert_invariants();
    }

    pub(crate) fn last_edit_probes(&self) -> usize {
        self.last_edit_probes
    }

    pub(crate) fn last_edit_probed_bytes(&self) -> usize {
        self.last_edit_probed_bytes
    }

    pub(crate) fn last_edit_streaming_suffix_bytes(&self) -> usize {
        self.last_edit_streaming_suffix_bytes
    }

    pub(crate) fn last_edit_index_work(&self) -> usize {
        self.last_edit_index_work
    }
}

#[cfg(test)]
mod whitebox_tests {
    use super::order_tree::OrderTree;
    use super::page::PageId;
    use super::{EditError, IncrementalDoc};
    use zmark_core::extension::Options;

    #[test]
    fn order_tree_100_consecutive_splits_at_offset_0_and_removals() {
        let mut tree = OrderTree::new();
        let mut expected: Vec<(PageId, u32)> = Vec::new();
        for i in 1..=100u64 {
            let pid = PageId(i);
            let blen = (i as u32) * 10;
            tree.insert_at(0, pid, blen);
            expected.insert(0, (pid, blen));
            assert_eq!(tree.len(), expected.len());
            let mut running_bytes = 0usize;
            for (idx, &(id, len)) in expected.iter().enumerate() {
                assert_eq!(tree.leaf_index_of(id), Some(idx));
                assert_eq!(tree.byte_offset_of(id), Some(running_bytes));
                running_bytes += len as usize;
            }
            for w in expected.windows(2) {
                assert_eq!(tree.cmp_pages(w[0].0, w[1].0), std::cmp::Ordering::Less);
                assert_eq!(tree.cmp_pages(w[1].0, w[0].0), std::cmp::Ordering::Greater);
                assert_eq!(
                    tree.cmp_occ((w[0].0, 0), (w[0].0, 1)),
                    std::cmp::Ordering::Less
                );
            }
        }
        // Replace single leaves in place.
        tree.replace_single(expected[50].0, PageId(999), 777);
        expected[50] = (PageId(999), 777);
        assert_eq!(tree.leaf_index_of(PageId(999)), Some(50));

        // Remove 95% of leaves from mixed positions, forcing borrows and merges.
        while expected.len() > 5 {
            let victim = expected.len() / 3;
            let (pid, _) = expected.remove(victim);
            tree.remove_page(pid);
            assert_eq!(tree.len(), expected.len());
            let mut running_bytes = 0usize;
            for (idx, &(id, len)) in expected.iter().enumerate() {
                assert_eq!(tree.leaf_index_of(id), Some(idx));
                assert_eq!(tree.byte_offset_of(id), Some(running_bytes));
                running_bytes += len as usize;
            }
        }
    }

    #[test]
    fn atomic_rollback_on_html_length_overflow_restores_root_and_indexes() {
        // Register `footnotes` BEFORE `heading_identifiers` so this exercises
        // the REAL incremental B-tree + GlobalIndexes path (NOT conservative
        // fallback!), across cold-open, lazy-edited, and already-materialized
        // states.
        let mut opts = Options::new();
        opts.extension(zmark_ext::footnotes())
            .extension(zmark_ext::heading_identifiers());
        let mut src = String::new();
        for i in 0..80 {
            src.push_str(&format!(
                "# Heading {i}\n\nParagraph {i} with [link][r{i}] and [^f{i}].\n\n[r{i}]: https://example.com/{i}\n\n[^f{i}]: Footnote body {i}.\n\n"
            ));
        }

        // Case 1: Cold-open (unmaterialized) doc fails during eager base materialization.
        let mut cold_doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(cold_doc.fallback.is_none(), "must run on incremental path");
        assert!(cold_doc.page_count() >= 4);
        assert!(!cold_doc.html_materialized);
        cold_doc.set_test_html_limit(Some(100));
        assert_eq!(
            cold_doc.apply_edit_eager(0..11, "# Cold Fail").unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        cold_doc.set_test_html_limit(None);
        assert!(!cold_doc.html_materialized);
        assert_eq!(cold_doc.revision(), 0);
        assert_eq!(cold_doc.source(), src);
        cold_doc.assert_btree_invariants();
        let expected_cold = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&src, &opts),
            &opts,
        );
        assert_eq!(cold_doc.html(), expected_cold);

        // Case 2: Lazy-edited doc fails during subsequent eager materialization.
        let _ = cold_doc.apply_edit_lazy(0..11, "# Lazy Base").unwrap();
        let lazy_src = cold_doc.source();
        let lazy_rev = cold_doc.revision();
        cold_doc.set_test_html_limit(Some(100));
        assert_eq!(
            cold_doc.apply_edit_eager(0..11, "# Lazy Fail").unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        cold_doc.set_test_html_limit(None);
        assert_eq!(cold_doc.revision(), lazy_rev);
        assert_eq!(cold_doc.source(), lazy_src);
        cold_doc.assert_btree_invariants();
        let expected_lazy = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&lazy_src, &opts),
            &opts,
        );
        assert_eq!(cold_doc.html(), expected_lazy);

        // Case 3: Already-materialized doc fails mid-incremental edit and rolls
        // back BOTH persistent B-tree root AND mutable GlobalIndexes!
        let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(doc.fallback.is_none(), "must run on incremental path");
        assert!(doc.page_count() >= 4);
        doc.assert_btree_invariants();
        let before_html = doc.html();
        let before_src = doc.source();
        let before_rev = doc.revision();
        let before_probs = doc.problems();

        doc.set_test_html_limit(Some(100));
        let err = doc
            .apply_edit_eager(
                0..11,
                "# Changed Heading 0\n\n[r0]: https://example.com/changed\n\n",
            )
            .unwrap_err();
        assert_eq!(err, EditError::HtmlLengthOverflow);

        doc.set_test_html_limit(None);
        doc.assert_btree_invariants();
        assert_eq!(doc.revision(), before_rev);
        assert_eq!(doc.source(), before_src);
        assert_eq!(doc.html(), before_html);
        assert_eq!(doc.problems(), before_probs);

        // Subsequent valid incremental edit works cleanly against rolled-back indexes!
        let mut cur_html = before_html;
        let rep = doc.apply_edit_eager(0..11, "# Updated 0").unwrap();
        assert!(
            !rep.fell_back_to_full,
            "subsequent edit must stay incremental"
        );
        rep.apply_to(&mut cur_html);
        let after_src = doc.source();
        let expected_parsed = zmark_core::parser::parse_with(&after_src, &opts);
        let expected_html = zmark_core::basic_html::render_with(&expected_parsed, &opts);
        assert_eq!(cur_html, expected_html);
        assert_eq!(doc.html(), expected_html);

        // Case 4a: Cold-open doc whose step-3 base materialization
        // SUCCEEDS under the limit, then the eager edit itself FAILS in step 8 ->
        // must roll back ALL THE WAY to the original pre-step-3 unmaterialized
        // state (`html_materialized == false`, identical `unique_live_bytes()`).
        let mut cold_step8 = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(!cold_step8.html_materialized);
        let cold_live_before = cold_step8.unique_live_bytes();
        cold_step8.set_test_html_limit(Some(expected_cold.len() as u64 + 4));
        assert_eq!(
            cold_step8
                .apply_edit_eager(
                    0..11,
                    "# Much Longer Replacement Heading That Overflows After Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        assert!(
            !cold_step8.html_materialized,
            "failed edit after cold-open base materialization must roll back html_materialized"
        );
        assert_eq!(cold_step8.revision(), 0);
        assert_eq!(cold_step8.source(), src);
        assert_eq!(
            cold_step8.unique_live_bytes(),
            cold_live_before,
            "rollback must drop materialized HTML and FooterCache created in step 3"
        );
        cold_step8.set_test_html_limit(Some(100));
        assert_eq!(cold_step8.try_html(), Err(EditError::HtmlLengthOverflow));
        assert_eq!(
            cold_step8.try_render_block_range(0..4),
            Err(EditError::HtmlLengthOverflow)
        );
        cold_step8.set_test_html_limit(None);
        assert_eq!(cold_step8.try_html().unwrap(), expected_cold);

        // Case 4b: Partially-rendered lazy doc with deferred footnote
        // numbering (`numbering_deferred == true`, `numbering_resume_leaf > 0`)
        // whose step-3 base materialization SUCCEEDS, then step 8 FAILS ->
        // must restore exact deferred cursor and unmaterialized state!
        let mut lazy_step8 = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        let _ = lazy_step8.apply_edit_lazy(0..11, "# Heading 0X").unwrap();
        // Touch a footnote ref lazily so numbering becomes deferred.
        let fn_pos = lazy_step8.source().find("[^f0]").unwrap();
        let _ = lazy_step8
            .apply_edit_lazy(fn_pos..fn_pos + 5, "[^f0] [^f1]")
            .unwrap();
        // Partially render page 0 only so `numbering_resume_leaf == 1`.
        let _ = lazy_step8.render_block_range(0..2);
        let before_def_state = lazy_step8.indexes.footnotes.deferred_state();
        assert!(
            before_def_state.0 && before_def_state.1 > 0,
            "expected partially-resumed deferred footnote state, got {before_def_state:?}"
        );
        let lazy_before_src = lazy_step8.source();
        let lazy_before_rev = lazy_step8.revision();
        let expected_lazy_step8 = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&lazy_before_src, &opts),
            &opts,
        );
        lazy_step8.set_test_html_limit(Some(expected_lazy_step8.len() as u64 + 4));
        assert_eq!(
            lazy_step8
                .apply_edit_eager(
                    0..12,
                    "# Overflowing Heading Replacement After Partial Lazy Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        assert!(!lazy_step8.html_materialized);
        assert_eq!(lazy_step8.revision(), lazy_before_rev);
        assert_eq!(lazy_step8.source(), lazy_before_src);
        assert_eq!(
            lazy_step8.indexes.footnotes.deferred_state(),
            before_def_state,
            "rollback must restore exact deferred footnote numbering cursor"
        );
        lazy_step8.set_test_html_limit(None);
        assert_eq!(lazy_step8.html(), expected_lazy_step8);

        // Case 4c: Warm footer cache -> lazy plain edit on a
        // footnote-free page (`!html_materialized`, `!footer_dirty`,
        // `footer_entries_len > 0`) -> eager edit whose step-3 base
        // materialization succeeds then step-8 FAILS -> must restore the exact
        // pre-edit warm footer cache AND `unique_live_bytes()`!
        let mut warm_src = String::new();
        for i in 0..24 {
            warm_src.push_str(&format!(
                "Plain intro paragraph {i:02} without footnotes.\n\n"
            ));
        }
        for i in 0..80 {
            warm_src.push_str(&format!(
                "# Warm Heading {i}\n\nWarm paragraph {i} with [^wf{i}].\n\n[^wf{i}]: Warm footnote body {i}.\n\n"
            ));
        }
        let mut warm_doc = IncrementalDoc::parse(&warm_src, opts.clone()).unwrap();
        assert!(warm_doc.page_count() >= 4);
        let _ = warm_doc.html();
        // Lazy edit on page 0 (no footnotes!) -> preserves warm footer cache
        // while clearing `html_materialized`.
        let _ = warm_doc.apply_edit_lazy(0..11, "Plain INTRO").unwrap();
        assert!(!warm_doc.html_materialized);
        let warm_def_state = warm_doc.indexes.footnotes.deferred_state();
        assert!(
            !warm_def_state.0 && !warm_def_state.2,
            "warm footer cache must stay clean after lazy plain edit: {warm_def_state:?}"
        );
        let warm_entries_before = warm_doc.indexes.footnotes.footer_entries_len();
        let warm_footer_bytes_before = warm_doc.indexes.footnotes.footer_byte_len();
        assert!(warm_entries_before == 80 && warm_footer_bytes_before > 0);
        let warm_live_before = warm_doc.unique_live_bytes();
        let warm_src_before = warm_doc.source();
        let warm_rev_before = warm_doc.revision();
        let expected_warm = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&warm_src_before, &opts),
            &opts,
        );

        // Set limit just above the materialized base so step 3 succeeds, then
        // step 8 overflows!
        warm_doc.set_test_html_limit(Some(expected_warm.len() as u64 + 4));
        assert_eq!(
            warm_doc
                .apply_edit_eager(
                    0..11,
                    "Much Longer Plain Paragraph Replacement That Overflows After Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        warm_doc.set_test_html_limit(None);
        assert!(!warm_doc.html_materialized);
        assert_eq!(warm_doc.revision(), warm_rev_before);
        assert_eq!(warm_doc.source(), warm_src_before);
        assert_eq!(
            warm_doc.indexes.footnotes.deferred_state(),
            warm_def_state,
            "rollback must preserve clean warm footer cache state"
        );
        assert_eq!(
            warm_doc.indexes.footnotes.footer_entries_len(),
            warm_entries_before,
            "rollback must preserve warm footer_entries"
        );
        assert_eq!(
            warm_doc.indexes.footnotes.footer_byte_len(),
            warm_footer_bytes_before,
            "rollback must preserve footer_total_bytes"
        );
        assert_eq!(
            warm_doc.unique_live_bytes(),
            warm_live_before,
            "rollback must restore exact unique_live_bytes() for warm footer cache"
        );
        let mut warm_html = warm_doc.html();
        assert_eq!(warm_html, expected_warm);
        let rep_warm = warm_doc.apply_edit_eager(0..11, "Plain FINAL").unwrap();
        assert!(
            rep_warm.footer_patch.is_none(),
            "subsequent plain edit must reuse restored warm footer cache"
        );
        rep_warm.apply_to(&mut warm_html);
        assert_eq!(
            warm_html,
            zmark_core::basic_html::render_with(
                &zmark_core::parser::parse_with(&warm_doc.source(), &opts),
                &opts,
            )
        );

        // Case 4d (Sequence 1): Active footnote switch `[^a] -> [^b]` ->
        // rematerialize (canonical pruning ensures only `b` is cached!) ->
        // lazy plain edit -> failed eager edit after base materialization ->
        // exact cache count (`1`) and `unique_live_bytes()` preserved!
        let mut sw_src = String::new();
        for i in 0..24 {
            sw_src.push_str(&format!(
                "Plain switch intro {i:02} without any footnotes.\n\n"
            ));
        }
        sw_src.push_str("Use [^a].\n\n");
        for i in 0..24 {
            sw_src.push_str(&format!(
                "Middle plain para {i:02} separating definitions.\n\n"
            ));
        }
        sw_src.push_str("[^a]: Alpha body.\n\n[^b]: Beta body.\n");
        let mut sw_doc = IncrementalDoc::parse(&sw_src, opts.clone()).unwrap();
        let _ = sw_doc.html();
        assert_eq!(sw_doc.indexes.footnotes.footer_entries_len(), 1);
        let a_pos = sw_doc.source().find("[^a]").unwrap();
        let _ = sw_doc.apply_edit_lazy(a_pos..a_pos + 4, "[^b]").unwrap();
        let _ = sw_doc.html();
        assert_eq!(
            sw_doc.indexes.footnotes.footer_entries_len(),
            1,
            "canonical post-loop pruning must drop inactive [^a] entry"
        );
        let _ = sw_doc.apply_edit_lazy(0..5, "PLAIN").unwrap();
        let sw_live_before = sw_doc.unique_live_bytes();
        let sw_entries_before = sw_doc.indexes.footnotes.footer_entries_len();
        let sw_def_before = sw_doc.indexes.footnotes.deferred_state();
        let sw_exp = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&sw_doc.source(), &opts),
            &opts,
        );
        sw_doc.set_test_html_limit(Some(sw_exp.len() as u64 + 4));
        assert_eq!(
            sw_doc
                .apply_edit_eager(
                    0..5,
                    "Much Longer Plain Prefix Causing Overflow After Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        sw_doc.set_test_html_limit(None);
        assert_eq!(
            sw_doc.indexes.footnotes.footer_entries_len(),
            sw_entries_before
        );
        assert_eq!(sw_doc.indexes.footnotes.deferred_state(), sw_def_before);
        assert_eq!(sw_doc.unique_live_bytes(), sw_live_before);
        assert_eq!(sw_doc.html(), sw_exp);

        // Case 4e (Sequence 2): Dirty-but-nondeferred cache with surviving
        // entries after lazy definition-body edit (`[^a]` evicted, `[^b]` survives)
        // -> failed eager edit after base materialization -> must restore exact
        // surviving `{b}` entry (`footer_entries_len == 1`, `footer_dirty == true`)
        // and exact `unique_live_bytes()`!
        let mut dirty_src = String::new();
        for i in 0..24 {
            dirty_src.push_str(&format!(
                "Dirty test plain para {i:02} without footnotes.\n\n"
            ));
        }
        dirty_src.push_str("Use [^a] and [^b].\n\n");
        for i in 0..24 {
            dirty_src.push_str(&format!(
                "Separator plain para {i:02} between refs and defs.\n\n"
            ));
        }
        dirty_src.push_str("[^a]: Alpha body text.\n\n[^b]: Beta body text.\n");
        let mut dirty_doc = IncrementalDoc::parse(&dirty_src, opts.clone()).unwrap();
        let _ = dirty_doc.html();
        assert_eq!(dirty_doc.indexes.footnotes.footer_entries_len(), 2);
        let alpha_pos = dirty_doc.source().find("Alpha body text.").unwrap();
        let _ = dirty_doc
            .apply_edit_lazy(alpha_pos..alpha_pos + 5, "ALPHA")
            .unwrap();
        let dirty_state_before = dirty_doc.indexes.footnotes.deferred_state();
        assert!(
            !dirty_state_before.0 && dirty_state_before.2,
            "lazy def-body edit must leave dirty-but-nondeferred cache: {dirty_state_before:?}"
        );
        assert_eq!(
            dirty_doc.indexes.footnotes.footer_entries_len(),
            1,
            "surviving [^b] entry must remain cached after lazy [^a] body edit"
        );
        let dirty_live_before = dirty_doc.unique_live_bytes();
        let dirty_exp = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&dirty_doc.source(), &opts),
            &opts,
        );
        dirty_doc.set_test_html_limit(Some(dirty_exp.len() as u64 + 4));
        assert_eq!(
            dirty_doc
                .apply_edit_eager(
                    0..5,
                    "Much Longer Plain Prefix Causing Overflow After Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        dirty_doc.set_test_html_limit(None);
        assert_eq!(
            dirty_doc.indexes.footnotes.deferred_state(),
            dirty_state_before
        );
        assert_eq!(dirty_doc.indexes.footnotes.footer_entries_len(), 1);
        assert_eq!(dirty_doc.unique_live_bytes(), dirty_live_before);
        assert_eq!(dirty_doc.html(), dirty_exp);

        // Case 4f: Exact restoration of `active_idx_dirty == true` +
        // stale `active_idx_by_key` & `footer_entries` after lazily removing
        // the sole footnote ref and rendering the viewport through EOF
        // (`finalize_deferred_numbering` leaves `active_footer_defs = []`,
        // `active_idx_dirty = true`, `numbering_deferred = false`,
        // `footer_dirty = true`), then failing an eager edit after base
        // materialization!
        let mut sole_src = String::new();
        for i in 0..24 {
            sole_src.push_str(&format!(
                "Sole ref plain intro {i:02} without footnotes.\n\n"
            ));
        }
        sole_src.push_str("Use [^a] once.\n\n");
        for i in 0..24 {
            sole_src.push_str(&format!(
                "Sole ref separator para {i:02} before definition.\n\n"
            ));
        }
        sole_src.push_str("[^a]: Sole footnote body.\n");
        let mut sole_doc = IncrementalDoc::parse(&sole_src, opts.clone()).unwrap();
        let _ = sole_doc.html();
        assert_eq!(sole_doc.indexes.footnotes.footer_entries_len(), 1);
        let sole_ref_pos = sole_doc.source().find("[^a]").unwrap();
        let _ = sole_doc
            .apply_edit_lazy(sole_ref_pos..sole_ref_pos + 4, "none")
            .unwrap();
        // Render through EOF to complete deferred numbering without
        // materializing the footer!
        let sole_total_blocks = sole_doc.root.total_blocks();
        let _ = sole_doc.render_block_range(0..sole_total_blocks);
        let sole_state_before = sole_doc.indexes.footnotes.deferred_state();
        assert!(
            !sole_state_before.0 && sole_state_before.2 && sole_state_before.3,
            "expected finalized-but-unmaterialized active_idx_dirty==true state, got {sole_state_before:?}"
        );
        assert_eq!(sole_doc.indexes.footnotes.footer_entries_len(), 1);
        let sole_live_before = sole_doc.unique_live_bytes();
        let sole_exp = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&sole_doc.source(), &opts),
            &opts,
        );
        sole_doc.set_test_html_limit(Some(sole_exp.len() as u64 + 4));
        assert_eq!(
            sole_doc
                .apply_edit_eager(
                    0..4,
                    "Much Longer Plain Prefix Causing Overflow After Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        sole_doc.set_test_html_limit(None);
        assert!(!sole_doc.html_materialized);
        assert_eq!(
            sole_doc.indexes.footnotes.deferred_state(),
            sole_state_before,
            "rollback must preserve active_idx_dirty == true"
        );
        assert_eq!(sole_doc.indexes.footnotes.footer_entries_len(), 1);
        assert_eq!(sole_doc.unique_live_bytes(), sole_live_before);
        assert_eq!(sole_doc.html(), sole_exp);

        // Case 4f-ext: Immediately after Case 4f's successful `html()`
        // (`html_materialized == true`, empty active footer canonicalized with
        // `active_idx_dirty == false` and empty `active_idx_by_key`), trigger
        // another eager overflow and verify exact flag, map, capacity, and
        // `unique_live_bytes()` preservation!
        assert!(sole_doc.html_materialized);
        let sole_mat_state_before = sole_doc.indexes.footnotes.deferred_state();
        assert!(
            !sole_mat_state_before.0 && !sole_mat_state_before.2 && !sole_mat_state_before.3,
            "empty-footer materialization must clear active_idx_dirty: {sole_mat_state_before:?}"
        );
        assert!(sole_doc.indexes.footnotes.active_idx_by_key.is_empty());
        let sole_mat_caps_before = sole_doc.indexes.footnotes.footer_caps();
        let sole_mat_live_before = sole_doc.unique_live_bytes();
        sole_doc.set_test_html_limit(Some(sole_exp.len() as u64 + 4));
        assert_eq!(
            sole_doc
                .apply_edit_eager(
                    0..4,
                    "Much Longer Plain Prefix Causing Overflow While Already Materialized",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        sole_doc.set_test_html_limit(None);
        assert!(sole_doc.html_materialized);
        assert_eq!(
            sole_doc.indexes.footnotes.deferred_state(),
            sole_mat_state_before
        );
        assert!(sole_doc.indexes.footnotes.active_idx_by_key.is_empty());
        assert_eq!(
            sole_doc.indexes.footnotes.footer_caps(),
            sole_mat_caps_before
        );
        assert_eq!(sole_doc.unique_live_bytes(), sole_mat_live_before);
        assert_eq!(sole_doc.html(), sole_exp);

        // Case 4g: Exact `footer_li_lens` spare-capacity preservation
        // (`len == 1, cap == 2`) across base materialization + rollback!
        let mut cap_src = String::new();
        for i in 0..24 {
            cap_src.push_str(&format!(
                "Capacity test plain intro {i:02} without footnotes.\n\n"
            ));
        }
        cap_src.push_str("Use [^a] and [^b].\n\n");
        for i in 0..24 {
            cap_src.push_str(&format!(
                "Capacity test middle para {i:02} before defs.\n\n"
            ));
        }
        cap_src.push_str("[^a]: Cap alpha.\n\n[^b]: Cap beta.\n");
        let mut cap_doc = IncrementalDoc::parse(&cap_src, opts.clone()).unwrap();
        let _ = cap_doc.html();
        assert_eq!(cap_doc.indexes.footnotes.footer_caps().footer_li_lens, 2);
        // Drop `[^b]` so active set shrinks 2 -> 1, then rematerialize (keeps cap == 2!).
        let b_ref_pos = cap_doc.source().find(" and [^b]").unwrap();
        let _ = cap_doc
            .apply_edit_lazy(b_ref_pos..b_ref_pos + 9, "")
            .unwrap();
        let _ = cap_doc.html();
        assert_eq!(cap_doc.indexes.footnotes.footer_entries_len(), 1);
        assert_eq!(
            cap_doc.indexes.footnotes.footer_caps().footer_li_lens,
            2,
            "rematerialization after 2 -> 1 active shrink must retain spare cap == 2"
        );
        // Lazy plain edit clears `html_materialized` while keeping `footer_li_lens` cap == 2.
        let _ = cap_doc.apply_edit_lazy(0..8, "CAPACITY").unwrap();
        assert!(!cap_doc.html_materialized);
        assert_eq!(cap_doc.indexes.footnotes.footer_caps().footer_li_lens, 2);
        let cap_live_before = cap_doc.unique_live_bytes();
        let cap_exp = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&cap_doc.source(), &opts),
            &opts,
        );
        cap_doc.set_test_html_limit(Some(cap_exp.len() as u64 + 4));
        assert_eq!(
            cap_doc
                .apply_edit_eager(
                    0..8,
                    "Much Longer Plain Prefix Causing Overflow After Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        cap_doc.set_test_html_limit(None);
        assert!(!cap_doc.html_materialized);
        assert_eq!(
            cap_doc.indexes.footnotes.footer_caps().footer_li_lens,
            2,
            "rollback must preserve exact footer_li_lens spare capacity"
        );
        assert_eq!(
            cap_doc.unique_live_bytes(),
            cap_live_before,
            "rollback must restore exact unique_live_bytes() including footer_li_lens spare capacity"
        );
        assert_eq!(cap_doc.html(), cap_exp);

        // Case 4h: Deferred rollback restores SMALLER `active_footer_defs`
        // capacity! Start with 1 active definition (`cap == 4`) and 10 unused
        // definitions, lazily introduce 8 more references (exceeding `cap == 4`
        // so `rebuild_from_tree` allocates `cap == 16`), then fail an eager
        // edit -> rollback must restore exact smaller `active_footer_defs` cap
        // (`4`, NOT `16`), exact contents, exact `active_idx_by_key`, exact
        // flags, and exact `unique_live_bytes()`!
        let mut def_shrink_src = String::new();
        for i in 0..24 {
            def_shrink_src.push_str(&format!(
                "Deferred shrink plain intro {i:02} without footnotes.\n\n"
            ));
        }
        def_shrink_src.push_str("Active [^f0] marker.\n\n");
        for i in 0..24 {
            def_shrink_src.push_str(&format!(
                "Deferred shrink middle para {i:02} before defs.\n\n"
            ));
        }
        for i in 0..11 {
            def_shrink_src.push_str(&format!("[^f{i}]: Footnote def body {i}.\n\n"));
        }
        let mut ds_doc = IncrementalDoc::parse(&def_shrink_src, opts.clone()).unwrap();
        let _ = ds_doc.html();
        let initial_active_cap = ds_doc.indexes.footnotes.footer_caps().active_footer_defs;
        assert_eq!(ds_doc.indexes.footnotes.active_footer_defs.len(), 1);
        assert!(
            initial_active_cap <= 4,
            "expected small initial active_footer_defs cap, got {initial_active_cap}"
        );
        // Lazily introduce 8 more refs (> initial_active_cap) so deferred state
        // retains the small old `active_footer_defs` while the document now has
        // 9 referenced definitions!
        let marker_pos = ds_doc.source().find("marker.").unwrap();
        let _ = ds_doc
            .apply_edit_lazy(
                marker_pos..marker_pos + 7,
                "[^f1] [^f2] [^f3] [^f4] [^f5] [^f6] [^f7] [^f8].",
            )
            .unwrap();
        let ds_state_before = ds_doc.indexes.footnotes.deferred_state();
        assert!(ds_state_before.0, "must be in deferred numbering state");
        let ds_caps_before = ds_doc.indexes.footnotes.footer_caps();
        assert_eq!(ds_caps_before.active_footer_defs, initial_active_cap);
        let ds_active_len_before = ds_doc.indexes.footnotes.active_footer_defs.len();
        let ds_active_idx_before = ds_doc.indexes.footnotes.active_idx_by_key.clone();
        let ds_live_before = ds_doc.unique_live_bytes();
        let ds_exp = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&ds_doc.source(), &opts),
            &opts,
        );
        ds_doc.set_test_html_limit(Some(ds_exp.len() as u64 + 4));
        assert_eq!(
            ds_doc
                .apply_edit_eager(
                    0..8,
                    "Much Longer Plain Prefix Causing Overflow After Base Materialization",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        ds_doc.set_test_html_limit(None);
        assert!(!ds_doc.html_materialized);
        assert_eq!(ds_doc.indexes.footnotes.deferred_state(), ds_state_before);
        assert_eq!(
            ds_doc.indexes.footnotes.active_footer_defs.len(),
            ds_active_len_before
        );
        assert_eq!(
            ds_doc.indexes.footnotes.active_idx_by_key,
            ds_active_idx_before
        );
        assert_eq!(
            ds_doc.indexes.footnotes.footer_caps(),
            ds_caps_before,
            "deferred rollback must restore smaller active_footer_defs capacity (not keep rebuild's larger cap)"
        );
        assert_eq!(ds_doc.unique_live_bytes(), ds_live_before);
        assert_eq!(ds_doc.html(), ds_exp);

        // Case 4i: Already-materialized shrunk active-set rollback
        // (6 active -> eagerly drop 4 leaving 2 active -> fail eager edit, plus
        // 10 active -> 2 active verifying tombstone-free `footer_entries`
        // pruning) -> must restore exact capacities across ALL 6 FootnoteIndex
        // containers and exact `unique_live_bytes()`!
        let mut mat_shrink_src = String::new();
        for i in 0..24 {
            mat_shrink_src.push_str(&format!("Mat shrink intro {i:02} without footnotes.\n\n"));
        }
        mat_shrink_src.push_str("Refs [^m0] [^m1] [^m2] [^m3] [^m4] [^m5].\n\n");
        for i in 0..24 {
            mat_shrink_src.push_str(&format!("Mat shrink middle {i:02} before defs.\n\n"));
        }
        for i in 0..6 {
            mat_shrink_src.push_str(&format!("[^m{i}]: Mat def {i}.\n\n"));
        }
        let mut ms_doc = IncrementalDoc::parse(&mat_shrink_src, opts.clone()).unwrap();
        let _ = ms_doc.html();
        let drop_start = ms_doc.source().find(" [^m2]").unwrap();
        let drop_end = ms_doc.source().find(".\n\nMat shrink middle").unwrap();
        let _ = ms_doc.apply_edit_eager(drop_start..drop_end, "").unwrap();
        assert!(ms_doc.html_materialized);
        assert_eq!(ms_doc.indexes.footnotes.active_footer_defs.len(), 2);
        let ms_caps_before = ms_doc.indexes.footnotes.footer_caps();
        assert!(ms_caps_before.active_footer_defs >= 6);
        assert!(ms_caps_before.footer_li_lens >= 6);
        let ms_state_before = ms_doc.indexes.footnotes.deferred_state();
        let ms_fn_bytes_before = ms_doc.indexes.footnotes.heap_bytes();
        let ms_live_before = ms_doc.unique_live_bytes();
        let ms_exp = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&ms_doc.source(), &opts),
            &opts,
        );
        ms_doc.set_test_html_limit(Some(ms_exp.len() as u64 + 4));
        assert_eq!(
            ms_doc
                .apply_edit_eager(
                    0..3,
                    "Much Longer Plain Prefix Causing Overflow While Materialized With Shrunk Active Set",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        ms_doc.set_test_html_limit(None);
        assert!(ms_doc.html_materialized);
        assert_eq!(ms_doc.indexes.footnotes.deferred_state(), ms_state_before);
        assert_eq!(ms_doc.indexes.footnotes.footer_caps(), ms_caps_before);
        assert_eq!(ms_doc.indexes.footnotes.heap_bytes(), ms_fn_bytes_before);
        assert_eq!(ms_doc.unique_live_bytes(), ms_live_before);
        assert_eq!(ms_doc.html(), ms_exp);

        // Also verify 10 -> 2 shrink (16-bucket table) prunes `footer_entries`
        // cleanly without tombstones and restores exact FootnoteIndex caps &
        // `footnotes.heap_bytes()`.
        let mut mat10_src = String::new();
        for i in 0..24 {
            mat10_src.push_str(&format!("Mat10 intro {i:02} without footnotes.\n\n"));
        }
        mat10_src.push_str("Refs [^m0] [^m1] [^m2] [^m3] [^m4] [^m5] [^m6] [^m7] [^m8] [^m9].\n\n");
        for i in 0..24 {
            mat10_src.push_str(&format!("Mat10 middle {i:02} before defs.\n\n"));
        }
        for i in 0..10 {
            mat10_src.push_str(&format!("[^m{i}]: Mat10 def {i}.\n\n"));
        }
        let mut ms10_doc = IncrementalDoc::parse(&mat10_src, opts.clone()).unwrap();
        let _ = ms10_doc.html();
        let d10_start = ms10_doc.source().find(" [^m2]").unwrap();
        let d10_end = ms10_doc.source().find(".\n\nMat10 middle").unwrap();
        let _ = ms10_doc.apply_edit_eager(d10_start..d10_end, "").unwrap();
        let ms10_caps_before = ms10_doc.indexes.footnotes.footer_caps();
        let ms10_fn_bytes_before = ms10_doc.indexes.footnotes.heap_bytes();
        let ms10_live_before = ms10_doc.unique_live_bytes();
        let ms10_state_before = ms10_doc.indexes.footnotes.deferred_state();
        let ms10_exp = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&ms10_doc.source(), &opts),
            &opts,
        );
        ms10_doc.set_test_html_limit(Some(ms10_exp.len() as u64 + 4));
        assert_eq!(
            ms10_doc
                .apply_edit_eager(
                    0..5,
                    "Much Longer Plain Prefix Causing Overflow On 16-Bucket Shrunk Active Set",
                )
                .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        ms10_doc.set_test_html_limit(None);
        assert!(ms10_doc.html_materialized);
        assert_eq!(
            ms10_doc.indexes.footnotes.deferred_state(),
            ms10_state_before
        );
        assert_eq!(ms10_doc.indexes.footnotes.footer_caps(), ms10_caps_before);
        assert_eq!(
            ms10_doc.indexes.footnotes.heap_bytes(),
            ms10_fn_bytes_before
        );
        assert_eq!(ms10_doc.unique_live_bytes(), ms10_live_before);
        assert_eq!(ms10_doc.html(), ms10_exp);
    }

    #[test]
    fn whitebox_bulk_shrink_keeps_nonzero_resume_cursor_and_ordered_scratch() {
        let mut opts = Options::new();
        opts.extension(zmark_ext::footnotes())
            .extension(zmark_ext::heading_identifiers());
        let mut src = String::from("Trigger X.\n\n");
        for i in 0..80 {
            src.push_str(&format!(
                "Ref [^n{i:02}] in para {i:02}.\n\n[^n{i:02}]: Footnote body {i:02}.\n\n"
            ));
        }
        // Buffer page strictly separating the 80 footnotes from the bulk-deleted tail.
        for i in 0..32 {
            src.push_str(&format!(
                "Buffer page paragraph {i:02} separating numbered prefix from tail.\n\n"
            ));
        }
        let tail_marker = "BEGIN_BULK_DELETE_TAIL\n\n";
        src.push_str(tail_marker);
        for i in 0..260 {
            src.push_str(&format!(
                "Trailing plain paragraph {i:03} padding many pages for bulk shrink.\n\n"
            ));
        }
        src.push_str("Final kept line.\n");

        let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        let _ = doc.html();
        let x_pos = doc.source().find('X').unwrap();
        let _ = doc.apply_edit_lazy(x_pos..x_pos + 1, "[^n00]").unwrap();

        // Render ONLY blocks 0..161 (strictly before the buffer page and tail!).
        let _ = doc.render_block_range(0..161);
        let state_before = doc.indexes.footnotes.deferred_state();
        assert!(state_before.0, "must still be deferred");
        assert!(
            state_before.1 > 0,
            "must have nonzero numbering_resume_leaf"
        );
        assert_eq!(
            doc.indexes.footnotes.ordered_scratch_len(),
            80,
            "all 80 footnotes must be live in ordered_scratch"
        );

        let cur = doc.source();
        let del_start = cur.find(tail_marker).unwrap();
        let del_end = cur.find("Final kept line.").unwrap();
        let pages_before = doc.page_count();
        let _ = doc.apply_edit_lazy(del_start..del_end, "").unwrap();
        assert!(pages_before >= doc.page_count() + 5);

        // Invariant: deletion was strictly AFTER `numbering_resume_leaf`,
        // so `maybe_shrink()` ran WHILE `numbering_deferred == true` and MUST
        // preserve both `numbering_resume_leaf > 0` AND all 80 entries in `ordered_scratch`!
        let state_after = doc.indexes.footnotes.deferred_state();
        assert!(
            state_after.0,
            "must remain deferred after non-overlapping bulk shrink"
        );
        assert_eq!(
            state_after.1, state_before.1,
            "numbering_resume_leaf must remain nonzero and intact"
        );
        assert_eq!(
            doc.indexes.footnotes.ordered_scratch_len(),
            80,
            "maybe_shrink must preserve live 80-entry ordered_scratch"
        );

        let expected = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&doc.source(), &opts),
            &opts,
        );
        assert_eq!(doc.html(), expected);
    }

    #[test]
    fn same_id_overflow_clears_obsolete_ref_assignments() {
        let mut opts = Options::new();
        opts.extension(zmark_ext::footnotes());
        // Page 0 holds 600 occurrences of `[^a][r]` (> K_INDEX_CAP), followed
        // by trailing pages holding `[^a]: Alpha.` and a plain tail.
        let mut src = String::from("Refs:");
        for _ in 0..600 {
            src.push_str(" [^a][r]");
        }
        src.push_str(".\n\n");
        for i in 0..40 {
            src.push_str(&format!(
                "Middle plain paragraph {i:02} separating page 0 from tail.\n\n"
            ));
        }
        src.push_str("[^a]: Alpha note.\n\nTail line.\n");

        let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(doc.page_count() >= 3);
        let page0_id = doc.root.get_leaf_with_offsets(0).unwrap().0.id;
        let mut html = doc.html();
        assert!(doc.indexes.footnotes.ref_assignments_contains(page0_id));

        // Add `[r]: https://example.com/r` at EOF -> remote same-`PageId`
        // reparse of page 0 turns ALL 600 `[^a][r]` into ordinary links
        // (leaving page 0 with 0 `fn_refs` while overflowing `K_INDEX_CAP`)!
        let eof = doc.source().len();
        let rep = doc
            .apply_edit_eager(eof..eof, "\n[r]: https://example.com/r\n")
            .unwrap();
        rep.apply_to(&mut html);
        assert!(
            !doc.indexes.footnotes.ref_assignments_contains(page0_id),
            "same-PageId remote reparse removing final fn_ref under K_INDEX_CAP overflow must drop obsolete ref_assignments_by_page entry"
        );
        let expected = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&doc.source(), &opts),
            &opts,
        );
        assert_eq!(html, expected);
        assert_eq!(doc.html(), expected);
    }

    #[test]
    fn first_line_len_bounded_respects_crlf_limit() {
        use super::page::first_line_len_bounded;
        // `\r\n` must NEVER return `limit + 1` when `\r` sits at `limit - 1`.
        assert_eq!(first_line_len_bounded("a\r\n", 2), None);
        assert_eq!(first_line_len_bounded("a\r\n", 3), Some(3));
        assert_eq!(first_line_len_bounded("a\r", 2), Some(2));
        assert_eq!(first_line_len_bounded("a\r", 1), None);
        assert_eq!(first_line_len_bounded("ab\ncd", 2), None);
        assert_eq!(first_line_len_bounded("ab\ncd", 3), Some(3));
        assert_eq!(first_line_len_bounded("abc", 3), Some(3));
        assert_eq!(first_line_len_bounded("abc", 2), None);
    }

    #[test]
    fn streaming_fallback_is_progressive_and_bounds_probe_work() {
        // Build a ~200 KiB multi-page doc where page 0 is a 20 KiB giant
        // fenced code block followed by ~180 KiB of normal paragraphs.
        let mut doc_src = String::with_capacity(220 * 1024);
        doc_src.push_str("```txt\n");
        for i in 0..320 {
            doc_src.push_str(&format!(
                "giant line {i:04} 0123456789abcdef0123456789abcdef0123456789abcdef\n"
            ));
        }
        doc_src.push_str("```\n\n");
        for i in 0..900 {
            doc_src.push_str(&format!(
                "Paragraph {i:04}: steady body content filling many pages beyond the giant block. Lorem ipsum dolor sit amet, consectetur adipiscing elit.\n\n"
            ));
        }

        let opts = Options::new();
        let mut doc = IncrementalDoc::parse(&doc_src, opts.clone()).unwrap();
        assert!(doc.page_count() >= 30);
        let mut cur_html = doc.html();

        // 1. Edit inside the 20 KiB giant page when it already ends neutrally ->
        //    must skip speculative probing (0 probes, 0 probed bytes) AND sync
        //    at `end_leaf + 1` with ZERO suffix bytes copied!
        let pos = doc_src.find("giant line 0010").unwrap();
        let rep = doc
            .apply_edit_eager(pos..pos + 15, "GIANT LINE 0010")
            .unwrap();
        assert!(!rep.fell_back_to_full);
        assert_eq!(doc.last_edit_probes(), 0);
        assert_eq!(doc.last_edit_probed_bytes(), 0);
        assert_eq!(
            doc.last_edit_streaming_suffix_bytes(),
            0,
            "giant neutral page must synchronize with 0 suffix bytes copied"
        );
        rep.apply_to(&mut cur_html);
        let expected = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&doc.source(), &opts),
            &opts,
        );
        assert_eq!(cur_html, expected);
        assert_eq!(doc.html(), expected);

        // 2. Now break the closing fence of the 20 KiB page while placing a
        //    closed 4-backtick fence containing an inner 3-backtick fence on
        //    page 1 (~4 KiB later) inside the 200 KiB doc: once page 0's
        //    closing ``` is removed, page 0's opening ``` closes at page 1's
        //    ````, and the inner ``` closes at the second ````, so page 1 ends
        //    neutrally and progressive chunked streaming copies ONLY the first
        //    chunk (<= 32 KiB, NOT the remaining ~180 KiB tail)!
        let cur_src = doc.source();
        let p1_para = cur_src.find("Paragraph 0025:").unwrap();
        let rep_add = doc
            .apply_edit_eager(p1_para..p1_para, "````\ninner\n```\n````\n\n")
            .unwrap();
        rep_add.apply_to(&mut cur_html);
        let cur_src = doc.source();
        let close_fence = cur_src.find("```\n\nParagraph 0000:").unwrap();
        let rep_open = doc
            .apply_edit_eager(close_fence..close_fence + 3, "xxx")
            .unwrap();
        assert!(!rep_open.fell_back_to_full);
        assert_eq!(doc.last_edit_probes(), 0);
        assert!(
            doc.last_edit_streaming_suffix_bytes() > 0
                && doc.last_edit_streaming_suffix_bytes() <= 32 * 1024,
            "progressive streaming copied {} suffix bytes (expected <= 32 KiB, not full 180 KiB tail)",
            doc.last_edit_streaming_suffix_bytes()
        );
        rep_open.apply_to(&mut cur_html);
        let expected2 = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&doc.source(), &opts),
            &opts,
        );
        assert_eq!(cur_html, expected2);
        assert_eq!(doc.html(), expected2);

        // 3. Multi-probe cap: opening a fence across > 4 small pages must cap
        //    speculative probes at <= 4 AND cumulative probed bytes at <= 16 KiB!
        let mut small_src = String::new();
        for i in 0..200 {
            small_src.push_str(&format!("Small para {i:03} text here.\n\n"));
        }
        let mut small_doc = IncrementalDoc::parse(&small_src, opts.clone()).unwrap();
        assert!(small_doc.page_count() >= 6);
        let mut small_html = small_doc.html();
        let rep_fence = small_doc.apply_edit_eager(0..0, "~~~\n").unwrap();
        assert!(small_doc.last_edit_probes() <= super::MAX_FORWARD_PROBES);
        assert!(small_doc.last_edit_probed_bytes() <= super::MAX_PROBE_BYTES);
        rep_fence.apply_to(&mut small_html);
        let expected_small = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&small_doc.source(), &opts),
            &opts,
        );
        assert_eq!(small_html, expected_small);
        assert_eq!(small_doc.html(), expected_small);

        // 4. Oversized-next-leaf overshoot test: Page 0 is a 20 KiB closed
        //    fence, Page 1 is a small (~2 KiB) page holding the syncing closer,
        //    and Page 2 is a 100 KiB giant closed fence singleton! Breaking Page
        //    0's closing fence MUST stop BEFORE copying the 100 KiB Page 2!
        let mut overshoot_src = String::with_capacity(140 * 1024);
        overshoot_src.push_str("```txt\n");
        for i in 0..320 {
            overshoot_src.push_str(&format!(
                "lead line {i:04} 0123456789abcdef0123456789abcdef0123456789abcdef\n"
            ));
        }
        overshoot_src.push_str("```\n\n");
        for i in 0..15 {
            overshoot_src.push_str(&format!(
                "Small page1 para {i:02} filling a ~1.2 KiB syncing page right before giant page 2.\n\n"
            ));
        }
        overshoot_src.push_str("````\ninner\n```\n````\n\n");
        overshoot_src.push_str("```txt\n");
        for i in 0..1600 {
            overshoot_src.push_str(&format!(
                "giant page2 line {i:04} 0123456789abcdef0123456789abcdef0123456789abcdef\n"
            ));
        }
        overshoot_src.push_str("```\n\nTail after giant page 2.\n");

        let mut ov_doc = IncrementalDoc::parse(&overshoot_src, opts.clone()).unwrap();
        assert!(ov_doc.page_count() >= 3);
        let p1_len = ov_doc.root.get_leaf_with_offsets(1).unwrap().0.src.len();
        let p2_len = ov_doc.root.get_leaf_with_offsets(2).unwrap().0.src.len();
        assert!(p1_len < 4 * 1024, "page 1 must be small, got {p1_len}");
        assert!(p2_len > 90 * 1024, "page 2 must be giant, got {p2_len}");
        let mut ov_html = ov_doc.html();
        let ov_close = ov_doc.source().find("```\n\nSmall page1 para 00").unwrap();
        let rep_ov = ov_doc
            .apply_edit_eager(ov_close..ov_close + 3, "xxx")
            .unwrap();
        assert!(!rep_ov.fell_back_to_full);
        assert_eq!(ov_doc.last_edit_probes(), 0);
        assert!(
            ov_doc.last_edit_streaming_suffix_bytes() > 0
                && ov_doc.last_edit_streaming_suffix_bytes() < 8 * 1024,
            "streaming fallback copied {} suffix bytes (oversized 100 KiB leaf right after syncing page must NOT be copied)",
            ov_doc.last_edit_streaming_suffix_bytes()
        );
        rep_ov.apply_to(&mut ov_html);
        let expected_ov = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&ov_doc.source(), &opts),
            &opts,
        );
        assert_eq!(ov_html, expected_ov);
        assert_eq!(ov_doc.html(), expected_ov);

        // 5. Failed bounded lookahead scan accounting: editing a small
        //    page right before a >20 KiB single line on the next page must
        //    charge the failed bounded scan into `last_edit_probed_bytes()`.
        let mut giant_line_src = String::new();
        for i in 0..18 {
            giant_line_src.push_str(&format!(
                "Normal page0 para {i:02} with ordinary text content filling page zero.\n\n"
            ));
        }
        giant_line_src.push_str(&"q".repeat(24 * 1024));
        giant_line_src.push_str("\n\nTail para.\n");
        let mut gl_doc = IncrementalDoc::parse(&giant_line_src, opts.clone()).unwrap();
        assert!(gl_doc.page_count() >= 2);
        let gl_p0_len = gl_doc.root.get_leaf_with_offsets(0).unwrap().0.src.len();
        let gl_p1_len = gl_doc.root.get_leaf_with_offsets(1).unwrap().0.src.len();
        assert!(
            gl_p0_len < 4 * 1024,
            "page 0 must be small, got {gl_p0_len}"
        );
        assert!(
            gl_p1_len > 20 * 1024,
            "page 1 must hold giant line, got {gl_p1_len}"
        );
        let mut gl_html = gl_doc.html();
        let rep_gl = gl_doc.apply_edit_eager(0..6, "Edited").unwrap();
        assert!(!rep_gl.fell_back_to_full);
        assert!(
            gl_doc.last_edit_probed_bytes() > 0
                && gl_doc.last_edit_probed_bytes() <= super::MAX_PROBE_BYTES,
            "failed bounded lookahead scan must be charged into last_edit_probed_bytes (got {})",
            gl_doc.last_edit_probed_bytes()
        );
        rep_gl.apply_to(&mut gl_html);
        let expected_gl = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&gl_doc.source(), &opts),
            &opts,
        );
        assert_eq!(gl_html, expected_gl);
        assert_eq!(gl_doc.html(), expected_gl);
    }

    #[test]
    fn shared_index_work_budget_bounds_multi_stage_work() {
        // Verify that ONE shared IndexWorkBudget bounds total index work
        // across all stages (pre-OrderTree + defs + reverse edges + refs + footnotes).
        let mut opts = Options::new();
        opts.extension(zmark_ext::footnotes());
        let mut src = String::new();
        for i in 0..180 {
            src.push_str(&format!(
                "[l{i}]: https://example.com/{i}\n\nRef [l{i}] and [^f{i}].\n\n[^f{i}]: Footnote {i}.\n\n"
            ));
        }
        let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        let mut cur_html = doc.html();
        let rep = doc
            .apply_edit_eager(0..31, "[l0]: https://example.com/updated")
            .unwrap();
        assert!(
            doc.last_edit_index_work() <= super::K_INDEX_CAP || rep.fell_back_to_full,
            "incremental edit index work {} exceeded K_INDEX_CAP without fallback",
            doc.last_edit_index_work()
        );
        rep.apply_to(&mut cur_html);
        let expected = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&doc.source(), &opts),
            &opts,
        );
        assert_eq!(cur_html, expected);
        assert_eq!(doc.html(), expected);
    }

    #[test]
    fn zero_length_phase1_boundary_problem_ownership() {
        // Verify exact block-index ownership of zero-length
        // Phase-1 problems at `pre_lookahead_len` and `block0.end` across
        // `closes_at_line_boundary` and `pop_lookahead_block`!
        use zmark_core::problems::Problem;
        use zmark_core::span::Span;

        let opts = Options::new();
        let run_opts = opts.begin_parse();
        let mut scratch = zmark_core::parser::FragmentScratch::new();

        let probe_src = "para\n\nnext\n";
        let pre_len = "para\n\n".len();

        // Case A: Lookahead block 1 owns a zero-length problem right at
        // `pre_lookahead_len` (`6..6`): `closes_at_line_boundary` accepts
        // convergence and `pop_lookahead_block` drops block 1's problem!
        let mut p1 =
            zmark_core::parser::parse_fragment_blocks(probe_src, &run_opts, false, &mut scratch);
        let kids = p1.arena.children(p1.root);
        assert_eq!(kids.len(), 2);
        let b0_end = p1.arena.span(kids[0]).end;
        p1.block_problems.push((
            1,
            Problem::new("lookahead zero-len", Span::new(pre_len, pre_len)),
        ));
        assert!(super::closes_at_line_boundary(
            &p1, probe_src, pre_len, 0, false
        ));
        p1.pop_lookahead_block(pre_len);
        assert!(
            p1.block_problems.is_empty(),
            "pop_lookahead_block must drop zero-length problem owned by lookahead block 1"
        );
        p1.recycle_into(&mut scratch);

        // Case B: Block 0 owns a zero-length problem at `b0_end..b0_end` AND
        // lookahead block 1 owns a zero-length problem at `pre_len..pre_len` ->
        // `pop_lookahead_block` retains block 0's problem and drops ONLY block 1's!
        let mut p2 =
            zmark_core::parser::parse_fragment_blocks(probe_src, &run_opts, false, &mut scratch);
        p2.block_problems.push((
            0,
            Problem::new("block0 zero-len", Span::new(b0_end, b0_end)),
        ));
        p2.block_problems.push((
            1,
            Problem::new("lookahead zero-len", Span::new(pre_len, pre_len)),
        ));
        assert!(super::closes_at_line_boundary(
            &p2, probe_src, pre_len, 0, false
        ));
        p2.pop_lookahead_block(pre_len);
        assert_eq!(p2.block_problems.len(), 1);
        assert_eq!(p2.block_problems[0].0, 0);
        assert_eq!(p2.block_problems[0].1.span, Span::new(b0_end, b0_end));
        p2.recycle_into(&mut scratch);

        // Case C: Non-lookahead block 0 emitting a problem extending past
        // `pre_lookahead_len` must reject convergence!
        let mut p3 =
            zmark_core::parser::parse_fragment_blocks(probe_src, &run_opts, false, &mut scratch);
        p3.block_problems.push((
            0,
            Problem::new("straddling problem", Span::new(pre_len, pre_len + 1)),
        ));
        assert!(!super::closes_at_line_boundary(
            &p3, probe_src, pre_len, 0, false
        ));
        p3.recycle_into(&mut scratch);
    }

    #[test]
    fn depth_aware_dirty_range_crossover_bounds_work() {
        use std::collections::HashSet;
        use std::sync::Arc;

        // Build one real cached BlockPage and clone it with distinct PageIds
        // into multi-level B-trees of depth 2 (P = 40) and depth 3 (P = 300)
        // to deterministically verify the exact depth-aware crossover
        // `K * depth >= P` (`O(min(K * depth, P)) = O(min(K log P, P))`).
        let opts = Options::new();
        let mut seed_doc = IncrementalDoc::parse("Seed paragraph.\n\n", opts).unwrap();
        let _ = seed_doc.html();
        let template_page = seed_doc.root.get_leaf_with_offsets(0).unwrap().0;
        assert!(template_page.cached_body_html.is_some());

        let make_tree = |page_count: usize| -> super::BTreeRoot {
            let pages: Vec<Arc<super::page::BlockPage>> = (0..page_count)
                .map(|i| {
                    let mut p = (**template_page).clone();
                    p.id = PageId((i as u64) + 1);
                    Arc::new(p)
                })
                .collect();
            super::BTreeRoot::from_pages(pages).unwrap()
        };

        let b = super::btree::B;
        for (page_count, expected_depth) in [(b, 2usize), (b * 2 + 4, 3usize), (b * b + 4, 4usize)]
        {
            let tree = make_tree(page_count);
            let depth = tree.depth();
            assert_eq!(
                depth, expected_depth,
                "unexpected B-tree depth for P={page_count}"
            );
            let win_start = page_count / 2;
            let win_end = win_start + 1;
            let win_range = super::block_range_for_leaves(&tree, win_start, win_end);

            // Exact crossover K where `K * depth >= page_count`.
            let k_cross = page_count.div_ceil(depth);
            assert!(k_cross >= 2);

            let pick_extra = |k: usize| -> Vec<usize> {
                (0..page_count)
                    .filter(|&i| i < win_start || i >= win_end)
                    .take(k)
                    .collect()
            };

            // 1. Just BELOW crossover (`K = k_cross - 1`): MUST use sparse
            //    per-leaf descent path (`descents == K`, `leaf_visits == 0`,
            //    total step work `K * depth < P`).
            let extra_below = pick_extra(k_cross - 1);
            let mut stale_below: Arc<HashSet<PageId>> = Arc::new(HashSet::new());
            let (ranges_below, descents_below, visits_below) =
                super::mark_stale_and_collect_dirty_block_ranges_counted(
                    &tree,
                    win_start,
                    win_end,
                    win_range.clone(),
                    &extra_below,
                    &mut stale_below,
                );
            assert_eq!(descents_below, extra_below.len());
            assert_eq!(visits_below, 0);
            assert!(descents_below * depth < page_count);
            assert_eq!(stale_below.len(), extra_below.len());

            // 2. AT crossover (`K = k_cross`): MUST switch to single sequential
            //    `for_each_leaf` pass (`descents == 0`, `leaf_visits == P`,
            //    bounded by `<= K * depth`).
            let extra_at = pick_extra(k_cross);
            let mut stale_at: Arc<HashSet<PageId>> = Arc::new(HashSet::new());
            let (ranges_at, descents_at, visits_at) =
                super::mark_stale_and_collect_dirty_block_ranges_counted(
                    &tree,
                    win_start,
                    win_end,
                    win_range.clone(),
                    &extra_at,
                    &mut stale_at,
                );
            assert_eq!(descents_at, 0);
            assert_eq!(visits_at, page_count);
            assert!(visits_at <= extra_at.len() * depth);
            assert_eq!(stale_at.len(), extra_at.len());

            // 3. Verify exact semantic equivalence between sparse and dense
            //    outputs against an explicit ground-truth range calculation!
            for (extra, got_ranges, got_stale) in [
                (&extra_below, &ranges_below, &stale_below),
                (&extra_at, &ranges_at, &stale_at),
            ] {
                let mut expected_stale = HashSet::new();
                let mut expected_ranges: Vec<std::ops::Range<usize>> = Vec::new();
                let mut cur_blk = 0usize;
                for lidx in 0..page_count {
                    let p = tree.get_leaf_with_offsets(lidx).unwrap().0;
                    let pb = p.top_blocks as usize;
                    let in_win = lidx >= win_start && lidx < win_end;
                    let in_extra = extra.binary_search(&lidx).is_ok();
                    if in_extra {
                        expected_stale.insert(p.id);
                    }
                    if in_win || in_extra {
                        let r = cur_blk..(cur_blk + pb);
                        if let Some(last) = expected_ranges.last_mut() {
                            if r.start <= last.end {
                                last.end = last.end.max(r.end);
                            } else {
                                expected_ranges.push(r);
                            }
                        } else {
                            expected_ranges.push(r);
                        }
                    }
                    cur_blk += pb;
                }
                assert_eq!(got_ranges, &expected_ranges);
                assert_eq!(got_stale.as_ref(), &expected_stale);
            }
        }
    }

    #[test]
    fn exact_capacity_helpers_preserve_all_sizes_0_to_64() {
        use super::indexes::{
            canonical_map_capacity, clone_map_preserving_capacity, resize_map_capacity_exact,
            resize_vec_capacity_exact,
        };
        use std::collections::HashMap;

        for c in 0..=1024usize {
            let m: HashMap<usize, usize> = HashMap::with_capacity(c);
            assert_eq!(
                canonical_map_capacity(c),
                m.capacity(),
                "canonical_map_capacity mismatch at c={c}"
            );
        }

        for n in 0..=64usize {
            let mut m: HashMap<usize, usize> = HashMap::new();
            for k in 0..n {
                m.insert(k, k * 3);
            }
            let cap_full = canonical_map_capacity(m.capacity());
            let cloned_full = clone_map_preserving_capacity(&m);
            assert_eq!(canonical_map_capacity(cloned_full.capacity()), cap_full);
            assert_eq!(cloned_full, m);

            // Shrink to 1 element (`hashbrown` tombstones can lower
            // `m.capacity()` to `items + growth_left`, while
            // `canonical_map_capacity` stays invariant across reconstruction!).
            if n > 1 {
                m.retain(|&k, _| k == 0);
                let cap_shrunk = canonical_map_capacity(m.capacity());
                let cloned_shrunk = clone_map_preserving_capacity(&m);
                assert_eq!(canonical_map_capacity(cloned_shrunk.capacity()), cap_shrunk);
                assert_eq!(cloned_shrunk, m);
            }

            // Clear to 0 elements while retaining larger capacity.
            m.clear();
            let cap_cleared = canonical_map_capacity(m.capacity());
            assert_eq!(cap_cleared, cap_full);
            let cloned_empty = clone_map_preserving_capacity(&m);
            assert_eq!(canonical_map_capacity(cloned_empty.capacity()), cap_full);
            assert!(cloned_empty.is_empty());

            // Bidirectional exact resize: grow from 0 -> cap_full, then shrink
            // from a larger map back down to cap_full!
            let mut target: HashMap<usize, usize> = HashMap::new();
            resize_map_capacity_exact(&mut target, cap_full);
            assert_eq!(target.capacity(), cap_full);

            let mut bigger: HashMap<usize, usize> = HashMap::with_capacity(cap_full + 64);
            resize_map_capacity_exact(&mut bigger, cap_full);
            assert_eq!(bigger.capacity(), cap_full);

            // Bidirectional Vec exact capacity resize.
            let mut v: Vec<usize> = Vec::with_capacity(n + 16);
            v.extend(0..n);
            resize_vec_capacity_exact(&mut v, n);
            assert_eq!(v.capacity(), n);
            resize_vec_capacity_exact(&mut v, n + 7);
            assert_eq!(v.capacity(), n + 7);
        }
    }

    #[test]
    fn fallback_snapshot_and_restore_are_o1_shared_arc_with_500_problems() {
        use std::sync::Arc;
        use zmark_core::extension::{Extension, TreeCtx};
        use zmark_core::problems::Problem;
        use zmark_core::span::Span;

        struct ManyProblemsExt;
        impl Extension for ManyProblemsExt {
            fn name(&self) -> &str {
                "many_problems_fallback"
            }

            fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
                for i in 0..500usize {
                    let pos = i.min(ctx.source.len());
                    ctx.problems.push(Problem::new(
                        format!("synthetic problem #{i:03} for fallback O(1) snapshot"),
                        Span::new(pos, pos),
                    ));
                }
            }
        }

        let mut opts = Options::new();
        opts.extension(Arc::new(ManyProblemsExt));
        let mut doc =
            IncrementalDoc::parse("Hello fallback world.\n\nSecond para.\n", opts).unwrap();
        assert!(
            doc.fallback.is_some(),
            "unknown extension must use fallback"
        );
        assert_eq!(doc.problems().len(), 500);
        let initial_problems = doc.problems();

        let snap = doc.snapshot();
        let doc_fb = doc.fallback.as_ref().unwrap();
        let snap_fb = snap.fallback.as_ref().unwrap();
        assert!(
            Arc::ptr_eq(&doc_fb.problems, &snap_fb.problems),
            "fallback snapshot must share problems via Arc (O(1), zero Vec/String clones)"
        );
        assert!(
            Arc::ptr_eq(&doc_fb.source, &snap_fb.source),
            "fallback snapshot must share source via Arc"
        );
        assert_eq!(
            doc.unique_live_bytes_with_snapshots(&[&snap]),
            doc.unique_live_bytes(),
            "shared fallback snapshot must not duplicate problem storage in unique_live_bytes"
        );

        let _ = doc.apply_edit_eager(0..5, "Edited").unwrap();
        assert!(!Arc::ptr_eq(
            &doc.fallback.as_ref().unwrap().problems,
            &snap.fallback.as_ref().unwrap().problems
        ));

        doc.restore(&snap).unwrap();
        let restored_fb = doc.fallback.as_ref().unwrap();
        assert!(
            Arc::ptr_eq(
                &restored_fb.problems,
                &snap.fallback.as_ref().unwrap().problems
            ),
            "fallback restore must share problems via Arc (O(1))"
        );
        assert_eq!(doc.problems(), initial_problems);
    }

    #[test]
    fn nested_one_or_many_shrink_and_rollback_preserves_unique_live_bytes() {
        let mut opts = Options::new();
        opts.extension(zmark_ext::footnotes())
            .extension(zmark_ext::heading_identifiers());

        // Build a 4-page document where 3 separate pages share:
        // - reverse-reference label `[x][shared]` (`LinkDefIndex::refs_by_label`)
        // - duplicate link definition `[shared]: /u` (`LinkDefIndex::defs_by_label`)
        // - duplicate heading `# Shared Heading` (`HeadingIndex::headings_by_base`)
        // - duplicate footnote definition `[^dup]: body` (`FootnoteIndex::defs_by_fold`)
        // Growing each bucket to 3 elements allocates `cap == 4`; shrinking to
        // 2 must canonicalize `cap == 2` so rollback restores exact `unique_live_bytes()`.
        let mut src = String::new();
        for i in 0..24 {
            src.push_str(&format!("Page0 intro paragraph {i:02} padding bytes.\n\n"));
        }
        for page_i in 1..=3 {
            src.push_str(&format!(
                "# Shared Heading\n\nMarker{page_i} uses [x][shared] and [^dup].\n\n[shared]: https://example.com/{page_i}\n\n[^dup]: Dup body {page_i}.\n\n"
            ));
            for j in 0..20 {
                src.push_str(&format!(
                    "Spacer page {page_i} para {j:02} separating shared buckets across pages.\n\n"
                ));
            }
        }

        let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(doc.page_count() >= 4);
        let _ = doc.html();
        assert_eq!(doc.indexes.link_defs.refs_by_label["shared"].len(), 3);
        assert_eq!(doc.indexes.link_defs.defs_by_label["shared"].len(), 3);
        assert_eq!(
            doc.indexes.headings.headings_by_base["shared-heading"].len(),
            3
        );
        assert_eq!(doc.indexes.footnotes.defs_by_fold["dup"].entries.len(), 3);

        // Remove page 3's occurrences so ALL 4 shared buckets shrink 3 -> 2!
        let cur = doc.source();
        let p3_start = cur.rfind("# Shared Heading").unwrap();
        let p3_end = cur.find("Spacer page 3 para 00").unwrap();
        let _ = doc
            .apply_edit_eager(p3_start..p3_end, "Plain replacement on page 3.\n\n")
            .unwrap();

        // Verify all 4 shared `OneOrMany::Many` buckets now have `len == 2`
        // and canonical `extra_heap_bytes` (`cap == 2`)!
        let check_many_cap2 = |d: &IncrementalDoc| {
            let refs_b = &d.indexes.link_defs.refs_by_label["shared"];
            assert_eq!(refs_b.len(), 2);
            assert_eq!(refs_b.extra_heap_bytes(), 2 * std::mem::size_of::<PageId>());
            let defs_b = &d.indexes.link_defs.defs_by_label["shared"];
            assert_eq!(defs_b.len(), 2);
            assert_eq!(
                defs_b.extra_heap_bytes(),
                2 * std::mem::size_of::<super::indexes::DefOcc>()
            );
            let head_b = &d.indexes.headings.headings_by_base["shared-heading"];
            assert_eq!(head_b.len(), 2);
            assert_eq!(
                head_b.extra_heap_bytes(),
                2 * std::mem::size_of::<super::indexes::HeadingEntry>()
            );
            let fn_b = &d.indexes.footnotes.defs_by_fold["dup"].entries;
            assert_eq!(fn_b.len(), 2);
            assert_eq!(
                fn_b.extra_heap_bytes(),
                2 * std::mem::size_of::<super::indexes::FnDefEntry>()
            );
        };
        check_many_cap2(&doc);

        // Now trigger a failed eager edit on page 0 -> rollback MUST preserve
        // exact `unique_live_bytes()` and every nested bucket capacity!
        let live_before = doc.unique_live_bytes();
        let expected_html = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&doc.source(), &opts),
            &opts,
        );
        doc.set_test_html_limit(Some(expected_html.len() as u64 + 4));
        assert_eq!(
            doc.apply_edit_eager(
                0..5,
                "Much Longer Page0 Replacement Causing Overflow After Nested Bucket Shrink",
            )
            .unwrap_err(),
            EditError::HtmlLengthOverflow
        );
        doc.set_test_html_limit(None);
        check_many_cap2(&doc);
        assert_eq!(
            doc.unique_live_bytes(),
            live_before,
            "rollback after 3 -> 2 nested OneOrMany::Many shrink must restore exact unique_live_bytes()"
        );
        assert_eq!(doc.html(), expected_html);
    }

    #[test]
    fn footnote_label_vtab_normalization_matches_full_parse() {
        // Exhaustively verify every single ASCII byte and trailing-ASCII label
        // matches `zmark_ext::footnotes::normalize_label_{preserve,fold}`.
        for b in 0u8..=127 {
            let buf = [b];
            let single = std::str::from_utf8(&buf).unwrap();
            let (raw, pres, fold) = super::page::intern_fn_label(single);
            assert_eq!(raw.as_ref(), single);
            assert_eq!(
                pres.as_ref(),
                zmark_ext::footnotes::normalize_label_preserve(single),
                "preserve mismatch for byte 0x{b:02x}"
            );
            assert_eq!(
                fold.as_ref(),
                zmark_ext::footnotes::normalize_label_fold(single),
                "fold mismatch for byte 0x{b:02x}"
            );

            let suffixed = format!("a{single}");
            let (_, pres2, fold2) = super::page::intern_fn_label(&suffixed);
            assert_eq!(
                pres2.as_ref(),
                zmark_ext::footnotes::normalize_label_preserve(&suffixed),
                "suffixed preserve mismatch for byte 0x{b:02x}"
            );
            assert_eq!(
                fold2.as_ref(),
                zmark_ext::footnotes::normalize_label_fold(&suffixed),
                "suffixed fold mismatch for byte 0x{b:02x}"
            );
        }

        // Trailing ASCII vertical tab (`\x0b`) in a footnote reference label is
        // trimmed by `footnotes::normalize_preserve` and must match `[^a]`.
        let mut opts = Options::new();
        for ext in zmark_ext::by_name("all").expect("all bundle") {
            opts.extension(ext);
        }
        let src = "#[Aa[^a\x0b\x0b\x0b]\n\n[^a]: Fo.\n";
        let mut doc = IncrementalDoc::parse(src, opts.clone()).unwrap();
        let full = zmark_core::parser::parse_with(src, &opts);
        assert_eq!(doc.problems(), full.problems);
        assert_eq!(
            doc.try_html().unwrap(),
            zmark_core::basic_html::render_with(&full, &opts)
        );
    }

    #[test]
    fn panic_rollback_mid_btree_edit_eager_lazy_full_and_fallback() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use zmark_core::extension::{CodeHighlighter, Extension, TreeCtx};

        let mut opts = Options::new();
        opts.extension(zmark_ext::footnotes())
            .extension(zmark_ext::heading_identifiers());
        let mut src = String::new();
        for i in 0..80 {
            src.push_str(&format!(
                "# Heading {i} café 🎉\n\nParagraph {i} with [link][r{i}] and [^f{i}].\n\n[r{i}]: https://example.com/{i}\n\n[^f{i}]: Footnote body {i} 日本語.\n\n"
            ));
        }

        // Case 1: Materialized eager incremental edit panics mid-B-tree AFTER
        // mutating `self.root`, `order`, `link_defs`, `footnotes`, and `headings`.
        let mut doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(doc.fallback.is_none());
        assert!(doc.page_count() >= 4);
        let before_html = doc.html();
        let before_src = doc.source();
        let before_rev = doc.revision();
        let before_probs = doc.problems();
        let next_pid_before = doc.next_page_id;

        super::_set_test_panic_hook(true);
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _ = doc.apply_edit_eager(
                0..22,
                "# Mutated Heading 0\n\n[r0]: https://example.com/mutated\n\n",
            );
        }));
        assert!(panicked.is_err(), "mid-edit panic hook must fire");
        doc.assert_btree_invariants();
        assert_eq!(doc.revision(), before_rev);
        assert_eq!(doc.source(), before_src);
        assert_eq!(doc.problems(), before_probs);
        assert!(
            doc.next_page_id >= next_pid_before,
            "next_page_id must remain strictly monotonic across panic rollback"
        );
        // On unwind with footnotes clean & no saved cache, footer is marked dirty
        // rather than re-rendered during unwind, and re-materializes cleanly on next call.
        assert!(!doc.html_materialized);
        assert_eq!(doc.html(), before_html);

        // Subsequent incremental eager edit works cleanly against rolled-back state.
        let mut cur_html = before_html.clone();
        let rep = doc.apply_edit_eager(0..11, "# Recovered").unwrap();
        assert!(!rep.fell_back_to_full);
        let checked = rep.try_apply_to(&cur_html).unwrap();
        rep.apply_to(&mut cur_html);
        assert_eq!(checked, cur_html);
        let expected_after = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&doc.source(), &opts),
            &opts,
        );
        assert_eq!(cur_html, expected_after);
        assert_eq!(doc.html(), expected_after);

        // Case 2: Lazy edit panics mid-B-tree after mutating root and indexes.
        let before_lazy_rev = doc.revision();
        let before_lazy_src = doc.source();
        let before_lazy_html = expected_after;
        let before_lazy_probs = doc.problems();
        super::_set_test_panic_hook(true);
        let panicked_lazy = catch_unwind(AssertUnwindSafe(|| {
            let _ = doc.apply_edit_lazy(0..11, "# Lazy Panic");
        }));
        assert!(panicked_lazy.is_err());
        doc.assert_btree_invariants();
        assert_eq!(doc.revision(), before_lazy_rev);
        assert_eq!(doc.source(), before_lazy_src);
        assert_eq!(doc.problems(), before_lazy_probs);
        assert_eq!(doc.html(), before_lazy_html);

        // Case 3: Cold-open eager edit panics after step-3 base materialization
        // + mid-B-tree mutation -> restores unmaterialized state and revision 0.
        let mut cold_doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(!cold_doc.html_materialized);
        super::_set_test_panic_hook(true);
        let panicked_cold = catch_unwind(AssertUnwindSafe(|| {
            let _ = cold_doc.apply_edit_eager(0..11, "# Cold Panic");
        }));
        assert!(panicked_cold.is_err());
        cold_doc.assert_btree_invariants();
        assert!(!cold_doc.html_materialized);
        assert_eq!(cold_doc.revision(), 0);
        assert_eq!(cold_doc.source(), src);
        assert_eq!(cold_doc.html(), before_html);

        // Case 4: Panic inside `on_base_materialized` hook during cold-open eager edit.
        let mut hook_doc = IncrementalDoc::parse(&src, opts.clone()).unwrap();
        assert!(!hook_doc.html_materialized);
        let panicked_hook = catch_unwind(AssertUnwindSafe(|| {
            let mut hook = || panic!("base hook panic");
            let _ = hook_doc.apply_edit_eager_with_base_hook(0..11, "# Hook", &mut hook);
        }));
        assert!(panicked_hook.is_err());
        hook_doc.assert_btree_invariants();
        assert!(!hook_doc.html_materialized);
        assert_eq!(hook_doc.revision(), 0);
        assert_eq!(hook_doc.source(), src);
        assert_eq!(hook_doc.html(), before_html);

        // Case 5: Full incremental rebuild path (`force_full`: delete entire doc) panics.
        let full_rev = cold_doc.revision();
        let full_src = cold_doc.source();
        let full_len = full_src.len();
        super::_set_test_panic_hook(true);
        let panicked_full = catch_unwind(AssertUnwindSafe(|| {
            let _ = cold_doc.apply_edit_eager(0..full_len, "");
        }));
        assert!(panicked_full.is_err());
        cold_doc.assert_btree_invariants();
        assert_eq!(cold_doc.revision(), full_rev);
        assert_eq!(cold_doc.source(), full_src);
        assert_eq!(cold_doc.html(), before_html);

        // Case 6: Fallback mode panics before commit -> restores fallback state & revision.
        struct DummyFallbackExt;
        impl Extension for DummyFallbackExt {
            fn name(&self) -> &str {
                "dummy_fallback_panic_test"
            }

            fn post_process(&self, _ctx: &mut TreeCtx<'_, '_, '_, '_>) {}
        }
        let mut fb_opts = Options::new();
        fb_opts.extension(Arc::new(DummyFallbackExt));
        let mut fb_doc = IncrementalDoc::parse("Hello café 🎉\n\nSecond.\n", fb_opts).unwrap();
        assert!(fb_doc.fallback.is_some());
        let fb_before_html = fb_doc.html();
        let fb_before_src = fb_doc.source();
        let fb_before_rev = fb_doc.revision();
        super::_set_test_panic_hook(true);
        let panicked_fb = catch_unwind(AssertUnwindSafe(|| {
            let _ = fb_doc.apply_edit_eager(0..5, "World");
        }));
        assert!(panicked_fb.is_err());
        assert_eq!(fb_doc.revision(), fb_before_rev);
        assert_eq!(fb_doc.source(), fb_before_src);
        assert_eq!(fb_doc.html(), fb_before_html);

        // Case 7: Panic inside `try_html` highlighter leaves doc consistent so
        // the next `try_html` succeeds cleanly.
        struct OneShotPanicHighlighter(AtomicBool);
        impl CodeHighlighter for OneShotPanicHighlighter {
            fn highlight(&self, code: &str, _language: &str) -> Option<String> {
                if self.0.swap(false, Ordering::SeqCst) {
                    panic!("injected highlighter panic");
                }
                let mut out = String::new();
                zmark_core::basic_html::escape_html_into(&mut out, code);
                Some(out)
            }
        }
        let mut hl_opts = Options::new();
        hl_opts.highlighter(Arc::new(OneShotPanicHighlighter(AtomicBool::new(true))));
        let mut hl_doc = IncrementalDoc::parse("```rs\nlet x = 1;\n```\n", hl_opts).unwrap();
        let hl_panic = catch_unwind(AssertUnwindSafe(|| {
            let _ = hl_doc.try_html();
        }));
        assert!(hl_panic.is_err());
        assert!(!hl_doc.html_materialized);
        let hl_html = hl_doc.try_html().unwrap();
        assert!(hl_html.contains("let x = 1;"));
        assert!(hl_doc.html_materialized);
    }

    #[test]
    fn internal_node_layout_and_size_is_cache_line_aligned() {
        let size = std::mem::size_of::<super::btree::InternalNode>();
        let align = std::mem::align_of::<super::btree::InternalNode>();
        assert_eq!(size % align, 0);
        #[cfg(target_arch = "aarch64")]
        {
            assert_eq!(align, 128);
            assert_eq!(size, 896);
        }
        #[cfg(all(not(target_arch = "aarch64"), target_pointer_width = "64"))]
        {
            assert_eq!(align, 64);
            assert_eq!(size, 896);
        }
        #[cfg(all(not(target_arch = "aarch64"), target_pointer_width = "32"))]
        {
            assert_eq!(align, 64);
            assert_eq!(size, 768);
        }
    }
}
