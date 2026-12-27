//! Persistent B-tree [`IncrementalDoc`] safe wrapper and strictly additive C ABI.
//!
//! Because [`zmark_incremental::IncrementalDoc`] is `'static` (lifetime-free),
//! this wrapper requires **zero** `std::mem::transmute` calls. Every fallible
//! render calls [`zmark_incremental::IncrementalDoc::try_html`] or
//! [`zmark_incremental::IncrementalDoc::try_render_block_range`] so checked
//! HTML length overflows propagate cleanly as errors rather than panicking.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use zmark_core::extension::Options as CoreOptions;

pub use zmark_incremental::{EagerEditReport, EditError, HtmlSplice, LazyInvalidation};

use crate::panic_message;
use crate::safe::{
    ExtensionErrors, Options, PanicReport, ProblemReport, discard_extension_errors,
    drain_extension_errors,
};

/// Error returned by [`IncrementalDoc`] operations across the safe FFI boundary.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum IncrementalError {
    /// A fallible incremental parse, edit, render, or restore error.
    Edit(EditError),
    /// The engine panicked (always an engine bug).
    Panic(PanicReport),
}

impl std::fmt::Display for IncrementalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IncrementalError::Edit(err) => err.fmt(f),
            IncrementalError::Panic(panic) => panic.fmt(f),
        }
    }
}

impl std::error::Error for IncrementalError {}

impl From<EditError> for IncrementalError {
    fn from(err: EditError) -> Self {
        IncrementalError::Edit(err)
    }
}

impl From<PanicReport> for IncrementalError {
    fn from(panic: PanicReport) -> Self {
        IncrementalError::Panic(panic)
    }
}

fn catch_incremental<T>(f: impl FnOnce() -> Result<T, EditError>) -> Result<T, IncrementalError> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(val)) => Ok(val),
        Ok(Err(err)) => Err(IncrementalError::Edit(err)),
        Err(panic) => Err(IncrementalError::Panic(PanicReport {
            message: panic_message(&panic),
        })),
    }
}

/// An `O(1)` persistent snapshot of an [`IncrementalDoc`].
///
/// Cloning or taking a snapshot shares the persistent B-tree root and any
/// latched extension diagnostics via `Arc` without cloning global indexes or
/// copying diagnostic messages.
#[derive(Clone)]
pub struct IncrementalSnapshot {
    inner: zmark_incremental::IncrementalSnapshot,
    extension_errors: Arc<ExtensionErrors>,
}

impl IncrementalSnapshot {
    /// The revision at which this snapshot was taken.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.inner.revision()
    }
}

fn may_latch_errors(options: &CoreOptions) -> bool {
    options.has_custom_render_hooks()
        || options.extensions().iter().any(|ext| {
            let ext_ref = ext.as_ref();
            !zmark_ext::is_canonical_stateless_builtin(ext_ref)
                && zmark_ext::identify_builtin_incremental(ext_ref).is_none()
        })
}

/// Safe, `'static`, catch-unwind wrapper over [`zmark_incremental::IncrementalDoc`].
pub struct IncrementalDoc {
    inner: zmark_incremental::IncrementalDoc,
    /// Per-document isolated call options (`options.for_call()`), sharing
    /// `Arc` latches with `inner`'s options so host extension and highlighter
    /// failures stay isolated per document and never leak across sibling
    /// documents sharing the same [`Options`].
    call_options: CoreOptions,
    /// Shared persistent parse and render errors latched by host extensions and
    /// code highlighters for this document; cloned by `Arc` refcount in `O(1)`
    /// across `snapshot()` / `restore()` and updated copy-on-write on new
    /// render errors.
    extension_errors: Arc<ExtensionErrors>,
    /// True when `call_options` includes a highlighter, host extension, or
    /// other non-builtin extension that can latch errors into `take_error()`.
    tracks_latches: bool,
}

impl IncrementalDoc {
    /// Parses `source` into an [`IncrementalDoc`] with strictly lazy HTML.
    ///
    /// `options` of `None` parses plain `CommonMark`.
    ///
    /// # Errors
    /// Returns [`IncrementalError::Edit`] on [`EditError::InputTooLarge`] or
    /// [`IncrementalError::Panic`] on an engine panic.
    pub fn parse(source: &str, options: Option<&Options>) -> Result<Self, IncrementalError> {
        let core_opts = options.map_or(&*crate::PLAIN, |o| &o.inner);
        Self::parse_inner(source, core_opts)
    }

    pub(crate) fn parse_inner(
        source: &str,
        options: &CoreOptions,
    ) -> Result<Self, IncrementalError> {
        let call_options = options.for_call().into_owned();
        let tracks_latches = may_latch_errors(&call_options);
        let inner = match catch_incremental(|| {
            zmark_incremental::IncrementalDoc::parse(source, call_options.clone())
        }) {
            Ok(inner) => inner,
            Err(err) => {
                discard_extension_errors(&call_options);
                return Err(err);
            }
        };
        let mut parse_errors = Vec::new();
        if tracks_latches {
            drain_extension_errors(&call_options, &mut parse_errors);
        }
        Ok(Self {
            inner,
            call_options,
            extension_errors: Arc::new(ExtensionErrors::from_parse(parse_errors)),
            tracks_latches,
        })
    }

    #[inline(never)]
    fn record_render_errors(&mut self, latched: Vec<String>) {
        let mut to_add = Vec::new();
        for error in latched {
            if !self.extension_errors.entries.iter().any(|e| e == &error) {
                to_add.push(error);
            }
        }
        if !to_add.is_empty() {
            let kept = Arc::make_mut(&mut self.extension_errors);
            for error in to_add {
                kept.record_render(error);
            }
        }
    }

    #[inline(never)]
    fn drain_render_errors(&mut self) {
        if !self.tracks_latches {
            return;
        }
        let mut latched = Vec::new();
        drain_extension_errors(&self.call_options, &mut latched);
        self.record_render_errors(latched);
    }

    fn finish_eager_edit(
        &mut self,
        result: Result<EagerEditReport, IncrementalError>,
        mut base_errors: Vec<String>,
    ) -> Result<EagerEditReport, IncrementalError> {
        match result {
            Ok(report) => {
                if report.new_revision == report.base_revision {
                    if self.tracks_latches {
                        drain_extension_errors(&self.call_options, &mut base_errors);
                        self.record_render_errors(base_errors);
                    }
                } else if self.tracks_latches {
                    let mut ext_errors = Vec::new();
                    for extension in self.call_options.extensions() {
                        if let Some(error) = extension.take_error() {
                            ext_errors.push(format!("extension '{}': {error}", extension.name()));
                        }
                    }
                    let mut next = ExtensionErrors::from_parse(ext_errors);
                    if let Some(error) = self
                        .call_options
                        .code_highlighter()
                        .and_then(|highlighter| highlighter.take_error())
                    {
                        next.record_render(format!("highlighter: {error}"));
                    }
                    self.extension_errors = Arc::new(next);
                }
                Ok(report)
            }
            Err(err) => {
                if self.tracks_latches {
                    discard_extension_errors(&self.call_options);
                }
                Err(err)
            }
        }
    }

    fn finish_lazy_edit(
        &mut self,
        result: Result<LazyInvalidation, IncrementalError>,
    ) -> Result<LazyInvalidation, IncrementalError> {
        match result {
            Ok(report) => {
                if report.new_revision == report.base_revision {
                    if self.tracks_latches {
                        discard_extension_errors(&self.call_options);
                    }
                } else if self.tracks_latches {
                    let mut parse_errors = Vec::new();
                    drain_extension_errors(&self.call_options, &mut parse_errors);
                    self.extension_errors = Arc::new(ExtensionErrors::from_parse(parse_errors));
                }
                Ok(report)
            }
            Err(err) => {
                if self.tracks_latches {
                    discard_extension_errors(&self.call_options);
                }
                Err(err)
            }
        }
    }

    /// Current monotonic revision number.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.inner.revision()
    }

    /// Total source bytes currently held by this document.
    #[must_use]
    pub fn source_bytes(&self) -> usize {
        self.inner.source_bytes()
    }

    /// Total UTF-16 code units of the current source.
    #[must_use]
    pub fn utf16_len(&self) -> usize {
        self.inner.utf16_len()
    }

    /// Total top-level blocks in the current document.
    #[must_use]
    pub fn block_count(&self) -> usize {
        self.inner.block_count()
    }

    /// Applies a UTF-8 byte-range delta edit eagerly and returns exact
    /// revisioned HTML splices.
    ///
    /// # Errors
    /// Returns [`IncrementalError`] and leaves `self` unchanged on invalid
    /// bounds, non-UTF-8 boundary, input limit, HTML length overflow, or panic.
    pub fn apply_edit_eager(
        &mut self,
        byte_range: Range<usize>,
        inserted: &str,
    ) -> Result<EagerEditReport, IncrementalError> {
        let mut base_errors = Vec::new();
        let tracks_latches = self.tracks_latches;
        let call_options = &self.call_options;
        let inner = &mut self.inner;
        let res = catch_incremental(|| {
            let mut on_base = || {
                if tracks_latches {
                    drain_extension_errors(call_options, &mut base_errors);
                }
            };
            inner.apply_edit_eager_with_base_hook(byte_range, inserted, &mut on_base)
        });
        self.finish_eager_edit(res, base_errors)
    }

    /// Applies a UTF-16 code-unit delta edit eagerly and returns exact
    /// revisioned HTML splices.
    ///
    /// # Errors
    /// Returns [`IncrementalError`] and leaves `self` unchanged on invalid
    /// bounds, surrogate-pair split, input limit, HTML length overflow, or panic.
    pub fn apply_edit_utf16_eager(
        &mut self,
        utf16_range: Range<usize>,
        inserted: &str,
    ) -> Result<EagerEditReport, IncrementalError> {
        let mut base_errors = Vec::new();
        let tracks_latches = self.tracks_latches;
        let call_options = &self.call_options;
        let inner = &mut self.inner;
        let res = catch_incremental(|| {
            let mut on_base = || {
                if tracks_latches {
                    drain_extension_errors(call_options, &mut base_errors);
                }
            };
            inner.apply_edit_utf16_eager_with_base_hook(utf16_range, inserted, &mut on_base)
        });
        self.finish_eager_edit(res, base_errors)
    }

    /// Applies a UTF-8 byte-range delta edit lazily (no HTML rendering).
    ///
    /// # Errors
    /// Returns [`IncrementalError`] and leaves `self` unchanged on invalid
    /// bounds, non-UTF-8 boundary, input limit, or panic.
    pub fn apply_edit_lazy(
        &mut self,
        byte_range: Range<usize>,
        inserted: &str,
    ) -> Result<LazyInvalidation, IncrementalError> {
        let res = catch_incremental(|| self.inner.apply_edit_lazy(byte_range, inserted));
        self.finish_lazy_edit(res)
    }

    /// Applies a UTF-16 code-unit delta edit lazily (no HTML rendering).
    ///
    /// # Errors
    /// Returns [`IncrementalError`] and leaves `self` unchanged on invalid
    /// bounds, surrogate-pair split, input limit, or panic.
    pub fn apply_edit_utf16_lazy(
        &mut self,
        utf16_range: Range<usize>,
        inserted: &str,
    ) -> Result<LazyInvalidation, IncrementalError> {
        let res = catch_incremental(|| self.inner.apply_edit_utf16_lazy(utf16_range, inserted));
        self.finish_lazy_edit(res)
    }

    /// Renders only the pages intersecting top-level block range `blocks` on
    /// demand using the fallible [`zmark_incremental::IncrementalDoc::try_render_block_range`].
    ///
    /// # Errors
    /// Returns [`IncrementalError`] on [`EditError::HtmlLengthOverflow`] or panic.
    pub fn render_block_range(&mut self, blocks: Range<usize>) -> Result<String, IncrementalError> {
        match catch_incremental(|| self.inner.try_render_block_range(blocks)) {
            Ok(html) => {
                self.drain_render_errors();
                Ok(html)
            }
            Err(err) => {
                if self.tracks_latches {
                    discard_extension_errors(&self.call_options);
                }
                Err(err)
            }
        }
    }

    /// Materializes and returns the full HTML of the document using the fallible
    /// [`zmark_incremental::IncrementalDoc::try_html`].
    ///
    /// # Errors
    /// Returns [`IncrementalError`] on [`EditError::HtmlLengthOverflow`] or panic.
    pub fn html(&mut self) -> Result<String, IncrementalError> {
        match catch_incremental(|| self.inner.try_html()) {
            Ok(html) => {
                self.drain_render_errors();
                Ok(html)
            }
            Err(err) => {
                if self.tracks_latches {
                    discard_extension_errors(&self.call_options);
                }
                Err(err)
            }
        }
    }

    /// Returns all parse, footnote, and latched host extension/highlighter
    /// problems in document order.
    ///
    /// # Errors
    /// Returns [`IncrementalError::Panic`] on an engine panic.
    pub fn problems(&self) -> Result<Vec<ProblemReport>, IncrementalError> {
        let probs = catch_unwind(AssertUnwindSafe(|| self.inner.problems())).map_err(|panic| {
            IncrementalError::Panic(PanicReport {
                message: panic_message(&panic),
            })
        })?;
        let mut out: Vec<ProblemReport> = probs
            .into_iter()
            .map(|p| ProblemReport {
                message: p.message,
                start: p.span.start,
                end: p.span.end,
            })
            .collect();
        for message in &self.extension_errors.entries {
            out.push(ProblemReport {
                message: message.clone(),
                start: 0,
                end: 0,
            });
        }
        Ok(out)
    }

    /// Takes an `O(1)` persistent snapshot of this document.
    #[must_use]
    pub fn snapshot(&self) -> IncrementalSnapshot {
        IncrementalSnapshot {
            inner: self.inner.snapshot(),
            extension_errors: Arc::clone(&self.extension_errors),
        }
    }

    /// Restores `self` to `snapshot`, resyncing global indexes and advancing
    /// `revision()` monotonically.
    ///
    /// # Errors
    /// Returns [`IncrementalError::Edit`] with [`EditError::ForeignSnapshot`]
    /// without mutating `self` if `snapshot` belongs to another document lineage.
    pub fn restore(&mut self, snapshot: &IncrementalSnapshot) -> Result<(), IncrementalError> {
        match catch_incremental(|| self.inner.restore(&snapshot.inner)) {
            Ok(()) => {
                if self.tracks_latches {
                    discard_extension_errors(&self.call_options);
                }
                self.extension_errors = Arc::clone(&snapshot.extension_errors);
                Ok(())
            }
            Err(err) => {
                if self.tracks_latches {
                    discard_extension_errors(&self.call_options);
                }
                Err(err)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Strictly additive C ABI (`zmark_incremental_*`)
// ---------------------------------------------------------------------------

#[cfg(feature = "c-abi")]
mod c_abi {
    use std::cell::UnsafeCell;
    use std::ffi::c_char;
    use std::ptr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use zmark_core::extension::Options as CoreOptions;

    use super::{
        EagerEditReport, EditError, HtmlSplice, IncrementalDoc, IncrementalError,
        IncrementalSnapshot, LazyInvalidation,
    };
    use crate::{
        OptionsHandle, ProblemTable, Status, ZMarkChange, ZMarkProblemList, ZMarkString, set_error,
        validate_input, write_string,
    };

    const WRITER_BIT: usize = 1usize << (usize::BITS - 1);
    const DEFERRED_FREE_BIT: usize = 1usize << (usize::BITS - 2);
    const READER_MASK: usize = !(WRITER_BIT | DEFERRED_FREE_BIT);
    const MAX_READERS: usize = READER_MASK;

    const REENTRANT_ERR: &str =
        "incremental document handle is already in use (reentrant or concurrent call)";
    const DEFERRED_FREE_ERR: &str = "incremental document handle was freed during a callback";

    /// One exact HTML replacement slice produced by an eager incremental edit.
    ///
    /// `old_html_start..old_html_end` is a half-open UTF-8 byte range in
    /// `base_revision`'s full rendered HTML, matching the UTF-8 byte sequence
    /// in `new_html[..new_html_len]`. `source_start..source_end` is a UTF-8
    /// byte range in `new_revision`, and `source_utf16_start..source_utf16_end`
    /// is the corresponding UTF-16 code-unit range.
    ///
    /// `new_html` borrows from the `zmark_incremental_doc` handle that produced
    /// the report: it is UTF-8, not NUL-terminated, may be null when
    /// `new_html_len` is zero, and stays valid until the next mutating call on
    /// that handle (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`)
    /// or `zmark_incremental_free`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct ZMarkHtmlSplice {
        /// Start UTF-8 byte offset in `base_revision`'s full rendered HTML.
        pub old_html_start: usize,
        /// End UTF-8 byte offset (exclusive) in `base_revision`'s full rendered HTML.
        pub old_html_end: usize,
        /// Replacement HTML bytes (UTF-8, not NUL-terminated; may be null when `new_html_len == 0`).
        pub new_html: *const c_char,
        /// Byte length of `new_html`.
        pub new_html_len: usize,
        /// Start top-level block index in `base_revision`.
        pub old_block_start: usize,
        /// End top-level block index (exclusive) in `base_revision`.
        pub old_block_end: usize,
        /// Start top-level block index in `new_revision`.
        pub new_block_start: usize,
        /// End top-level block index (exclusive) in `new_revision`.
        pub new_block_end: usize,
        /// Source start UTF-8 byte offset in `new_revision`.
        pub source_start: usize,
        /// Source end UTF-8 byte offset (exclusive) in `new_revision`.
        pub source_end: usize,
        /// Source start UTF-16 code-unit offset in `new_revision`.
        pub source_utf16_start: usize,
        /// Source end UTF-16 code-unit offset (exclusive) in `new_revision`.
        pub source_utf16_end: usize,
    }

    impl ZMarkHtmlSplice {
        const EMPTY: Self = Self {
            old_html_start: 0,
            old_html_end: 0,
            new_html: ptr::null(),
            new_html_len: 0,
            old_block_start: 0,
            old_block_end: 0,
            new_block_start: 0,
            new_block_end: 0,
            source_start: 0,
            source_end: 0,
            source_utf16_start: 0,
            source_utf16_end: 0,
        };

        fn from_splice(splice: &HtmlSplice, text: &Arc<str>) -> Self {
            let new_html = if text.is_empty() {
                ptr::null()
            } else {
                text.as_ptr().cast::<c_char>()
            };
            Self {
                old_html_start: splice.old_html_range.start,
                old_html_end: splice.old_html_range.end,
                new_html,
                new_html_len: text.len(),
                old_block_start: splice.old_block_range.start,
                old_block_end: splice.old_block_range.end,
                new_block_start: splice.new_block_range.start,
                new_block_end: splice.new_block_range.end,
                source_start: splice.source_span.start,
                source_end: splice.source_span.end,
                source_utf16_start: splice.source_utf16_span.0,
                source_utf16_end: splice.source_utf16_span.1,
            }
        }
    }

    /// Report returned by `zmark_incremental_apply_edit` and
    /// `zmark_incremental_apply_edit_utf16`.
    ///
    /// `patches`, `changed_spans`, and every `new_html` pointer inside
    /// `patches` and `footer_patch` borrow from the `zmark_incremental_doc`
    /// handle and stay valid until the next mutating call on that handle
    /// (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`) or
    /// `zmark_incremental_free`.
    ///
    /// Apply `footer_patch` first (when `has_footer_patch != 0`), then apply
    /// `patches` in reverse order (`patches_len - 1` down to `0`).
    ///
    /// Zero the struct and set `struct_size` to `sizeof(zmark_eager_edit_report)`
    /// before the call. A later minor release may append fields; the
    /// engine writes only the `struct_size` bytes the host declared and
    /// sets `struct_size` to the bytes it wrote, so a host built against
    /// a newer header than the library can tell which fields it filled.
    #[repr(C)]
    #[derive(Clone, Copy)]
    #[non_exhaustive]
    pub struct ZMarkEagerEditReport {
        /// Size of this struct as the host's header declares it, set by
        /// the host before the call; the engine sets it to the bytes it
        /// wrote.
        pub struct_size: usize,
        /// Revision whose full HTML `patches` and `footer_patch` index into.
        pub base_revision: u64,
        /// Revision after this edit.
        pub new_revision: u64,
        /// Sorted, non-overlapping body HTML splices (null when `patches_len == 0`).
        pub patches: *const ZMarkHtmlSplice,
        /// Number of entries in `patches`.
        pub patches_len: usize,
        /// Non-zero when `footer_patch` carries a footnote footer splice.
        pub has_footer_patch: i32,
        /// Non-zero when this edit ran the conservative full-parse / full-render path.
        pub fell_back_to_full: i32,
        /// Footer HTML splice; valid only when `has_footer_patch != 0`.
        pub footer_patch: ZMarkHtmlSplice,
        /// Changed source spans in new-document byte coordinates (null when `changed_spans_len == 0`).
        pub changed_spans: *const ZMarkChange,
        /// Number of entries in `changed_spans`.
        pub changed_spans_len: usize,
    }

    /// One half-open top-level block index range `[start, end)`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct ZMarkBlockRange {
        /// First top-level block index in the range.
        pub start: usize,
        /// One past the last top-level block index in the range.
        pub end: usize,
    }

    /// Report returned by `zmark_incremental_apply_edit_lazy` and
    /// `zmark_incremental_apply_edit_utf16_lazy`.
    ///
    /// `dirty_block_ranges` borrows from the `zmark_incremental_doc` handle and
    /// stays valid until the next mutating call on that handle
    /// (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`) or
    /// `zmark_incremental_free`.
    ///
    /// Zero the struct and set `struct_size` to `sizeof(zmark_lazy_invalidation)`
    /// before the call. A later minor release may append fields; the
    /// engine writes only the `struct_size` bytes the host declared and
    /// sets `struct_size` to the bytes it wrote, so a host built against
    /// a newer header than the library can tell which fields it filled.
    #[repr(C)]
    #[derive(Clone, Copy)]
    #[non_exhaustive]
    pub struct ZMarkLazyInvalidation {
        /// Size of this struct as the host's header declares it, set by
        /// the host before the call; the engine sets it to the bytes it
        /// wrote.
        pub struct_size: usize,
        /// Revision before this edit.
        pub base_revision: u64,
        /// Revision after this edit.
        pub new_revision: u64,
        /// Start of the replaced top-level block range in `base_revision`.
        pub old_block_start: usize,
        /// End (exclusive) of the replaced top-level block range in `base_revision`.
        pub old_block_end: usize,
        /// Start of the replacement top-level block range in `new_revision`.
        pub new_block_start: usize,
        /// End (exclusive) of the replacement top-level block range in `new_revision`.
        pub new_block_end: usize,
        /// Sorted, coalesced dirty block ranges in `new_revision` (null when `dirty_block_ranges_len == 0`).
        pub dirty_block_ranges: *const ZMarkBlockRange,
        /// Number of entries in `dirty_block_ranges`.
        pub dirty_block_ranges_len: usize,
        /// Non-zero when the footnote footer is dirty and must be re-rendered.
        pub footer_dirty: i32,
        /// Non-zero when this edit ran the conservative full-parse path.
        pub fell_back_to_full: i32,
    }

    // SAFETY: `#[repr(C)]`, `struct_size` first, and every field an
    // integer, a raw pointer, or a `ZMarkHtmlSplice` of those, all valid
    // when zero.
    unsafe impl crate::sized::SizedStruct for ZMarkEagerEditReport {
        const C_NAME: &'static str = "zmark_eager_edit_report";
        // The 1.0 report ends with `changed_spans_len`, with no padding
        // before or after it; fields a later release appends go after
        // it and leave this unchanged.
        const MIN_SIZE: usize = std::mem::offset_of!(ZMarkEagerEditReport, changed_spans_len)
            + std::mem::size_of::<usize>();
    }

    // SAFETY: `#[repr(C)]`, `struct_size` first, and every field an
    // integer or a raw pointer, all valid when zero.
    unsafe impl crate::sized::SizedStruct for ZMarkLazyInvalidation {
        const C_NAME: &'static str = "zmark_lazy_invalidation";
        // The 1.0 report ends with `fell_back_to_full`.
        const MIN_SIZE: usize = std::mem::offset_of!(ZMarkLazyInvalidation, fell_back_to_full)
            + std::mem::size_of::<i32>();
    }

    impl Default for ZMarkEagerEditReport {
        /// A report with `struct_size` set and everything else zero, ready
        /// to pass to `zmark_incremental_apply_edit`.
        fn default() -> Self {
            crate::sized::zeroed_sized()
        }
    }

    impl Default for ZMarkLazyInvalidation {
        /// A report with `struct_size` set and everything else zero, ready
        /// to pass to `zmark_incremental_apply_edit_lazy`.
        fn default() -> Self {
            crate::sized::zeroed_sized()
        }
    }

    /// Backing storage for borrowed eager edit report views.
    ///
    /// Uses `Vec` (not `Box<[_]>`) and keeps all `Arc<str>` payloads alive
    /// without reallocating after pointers are handed to C, preserving Stacked
    /// Borrows / Tree Borrows soundness under Miri.
    #[allow(dead_code)]
    struct EagerReportStorage {
        patches: Vec<ZMarkHtmlSplice>,
        #[allow(dead_code)]
        patch_texts: Vec<Arc<str>>,
        #[allow(dead_code)]
        footer_text: Option<Arc<str>>,
        changed_spans: Vec<ZMarkChange>,
    }

    impl EagerReportStorage {
        fn build(report: &EagerEditReport) -> (Self, ZMarkEagerEditReport) {
            let mut patch_texts = Vec::with_capacity(report.patches.len());
            for splice in &report.patches {
                patch_texts.push(Arc::clone(&splice.new_html));
            }
            let mut patches = Vec::with_capacity(report.patches.len());
            for (splice, text) in report.patches.iter().zip(patch_texts.iter()) {
                patches.push(ZMarkHtmlSplice::from_splice(splice, text));
            }
            let (has_footer_patch, footer_patch, footer_text) = match &report.footer_patch {
                Some(fp) => {
                    let text = Arc::clone(&fp.new_html);
                    let c_fp = ZMarkHtmlSplice::from_splice(fp, &text);
                    (1, c_fp, Some(text))
                }
                None => (0, ZMarkHtmlSplice::EMPTY, None),
            };
            let changed_spans: Vec<ZMarkChange> = report
                .changed_spans
                .iter()
                .map(|span| ZMarkChange {
                    start: span.start,
                    end: span.end,
                })
                .collect();
            let view = ZMarkEagerEditReport {
                struct_size: std::mem::size_of::<ZMarkEagerEditReport>(),
                base_revision: report.base_revision,
                new_revision: report.new_revision,
                patches: if patches.is_empty() {
                    ptr::null()
                } else {
                    patches.as_ptr()
                },
                patches_len: patches.len(),
                has_footer_patch,
                footer_patch,
                changed_spans: if changed_spans.is_empty() {
                    ptr::null()
                } else {
                    changed_spans.as_ptr()
                },
                changed_spans_len: changed_spans.len(),
                fell_back_to_full: i32::from(report.fell_back_to_full),
            };
            let storage = Self {
                patches,
                patch_texts,
                footer_text,
                changed_spans,
            };
            (storage, view)
        }
    }

    /// Backing storage for borrowed lazy invalidation views.
    #[allow(dead_code)]
    struct LazyReportStorage {
        dirty_block_ranges: Vec<ZMarkBlockRange>,
    }

    impl LazyReportStorage {
        fn build(report: LazyInvalidation) -> (Self, ZMarkLazyInvalidation) {
            let dirty_block_ranges: Vec<ZMarkBlockRange> = report
                .dirty_block_ranges
                .into_iter()
                .map(|r| ZMarkBlockRange {
                    start: r.start,
                    end: r.end,
                })
                .collect();
            let view = ZMarkLazyInvalidation {
                struct_size: std::mem::size_of::<ZMarkLazyInvalidation>(),
                base_revision: report.base_revision,
                new_revision: report.new_revision,
                old_block_start: report.old_block_range.start,
                old_block_end: report.old_block_range.end,
                new_block_start: report.new_block_range.start,
                new_block_end: report.new_block_range.end,
                dirty_block_ranges: if dirty_block_ranges.is_empty() {
                    ptr::null()
                } else {
                    dirty_block_ranges.as_ptr()
                },
                dirty_block_ranges_len: dirty_block_ranges.len(),
                footer_dirty: i32::from(report.footer_dirty),
                fell_back_to_full: i32::from(report.fell_back_to_full),
            };
            (Self { dirty_block_ranges }, view)
        }
    }

    struct IncrementalDocState {
        doc: IncrementalDoc,
        last_eager: Option<EagerReportStorage>,
        last_lazy: Option<LazyReportStorage>,
        problems: Mutex<Vec<ProblemTable>>,
    }

    impl IncrementalDocState {
        fn invalidate_borrowed(&mut self) {
            self.last_eager = None;
            self.last_lazy = None;
            self.problems
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
        }
    }

    /// A persistent incremental Markdown document handle.
    ///
    /// Created with `zmark_incremental_create` and released with
    /// `zmark_incremental_free`. Unlike `zmark_document`, this handle stores
    /// its source partitioned across persistent B-tree pages and supports
    /// delta edits, exact HTML splice reports, lazy viewport rendering, and
    /// `O(1)` snapshots.
    ///
    /// Calls on a `zmark_incremental_doc` handle are not reentrant: calling
    /// any `zmark_incremental_*` query or mutation on the same handle from a
    /// host extension or highlighter callback fails with `ZMARK_ERR_INVALID`
    /// (or returns null with an error for `zmark_incremental_snapshot`).
    /// Calling `zmark_incremental_free` reentrantly on the same thread defers
    /// destruction until the active outer call exits and causes that outer
    /// call to fail with `ZMARK_ERR_INVALID` without writing `out`.
    ///
    /// Borrowed views handed out by `zmark_incremental_apply_edit*` and
    /// `zmark_incremental_problems` stay valid until the next mutating call on
    /// the handle (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`)
    /// or `zmark_incremental_free`.
    pub struct IncrementalDocHandle {
        state_bits: AtomicUsize,
        inner: UnsafeCell<IncrementalDocState>,
    }

    struct ExclusiveGuard {
        ptr: *mut IncrementalDocHandle,
    }

    impl ExclusiveGuard {
        /// # Safety
        /// `document` must be null or a live handle from `zmark_incremental_create`
        /// that is not concurrently freed on another thread.
        unsafe fn acquire(
            document: *mut IncrementalDocHandle,
            err: *mut c_char,
            err_cap: usize,
        ) -> Result<Self, Status> {
            if document.is_null() {
                set_error(err, err_cap, "incremental document handle is null");
                return Err(Status::ZMARK_ERR_NULL);
            }
            // SAFETY: `document` is non-null and live per caller contract.
            // `addr_of!` accesses only `state_bits` without creating an
            // `&IncrementalDocHandle` or `&mut IncrementalDocHandle` reference
            // covering `inner`.
            let state_bits = unsafe { &*ptr::addr_of!((*document).state_bits) };
            if state_bits
                .compare_exchange(0, WRITER_BIT, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                set_error(err, err_cap, REENTRANT_ERR);
                return Err(Status::ZMARK_ERR_INVALID);
            }
            Ok(Self { ptr: document })
        }

        fn state_mut(&mut self) -> &mut IncrementalDocState {
            // SAFETY: `WRITER_BIT` is exclusively held by `self`, so no other
            // `&IncrementalDocState` or `&mut IncrementalDocState` can exist.
            // This reference covers only `inner` and never overlaps `state_bits`.
            unsafe { &mut *UnsafeCell::raw_get(ptr::addr_of!((*self.ptr).inner)) }
        }

        fn is_deferred_free(&self) -> bool {
            // SAFETY: `self.ptr` remains valid until `ExclusiveGuard::drop`.
            let state_bits = unsafe { &*ptr::addr_of!((*self.ptr).state_bits) };
            (state_bits.load(Ordering::Acquire) & DEFERRED_FREE_BIT) != 0
        }
    }

    impl Drop for ExclusiveGuard {
        fn drop(&mut self) {
            let should_free = {
                // SAFETY: `self.ptr` remains live until `Box::from_raw` below,
                // and all borrows of `inner` ended before `drop` began.
                let state_bits = unsafe { &*ptr::addr_of!((*self.ptr).state_bits) };
                let prev = state_bits.fetch_and(!WRITER_BIT, Ordering::AcqRel);
                (prev & DEFERRED_FREE_BIT) != 0
            };
            if should_free {
                // SAFETY: `self.ptr` is the original owning raw pointer from
                // `Box::into_raw`, no references into `*self.ptr` remain alive,
                // and `DEFERRED_FREE_BIT` transferred ownership from
                // `zmark_incremental_free` exactly once.
                drop(unsafe { Box::from_raw(self.ptr) });
            }
        }
    }

    struct SharedGuard {
        ptr: *const IncrementalDocHandle,
    }

    impl SharedGuard {
        /// # Safety
        /// `document` must be null or a live handle from `zmark_incremental_create`
        /// that is not concurrently freed on another thread.
        unsafe fn acquire(
            document: *const IncrementalDocHandle,
            err: *mut c_char,
            err_cap: usize,
        ) -> Result<Self, Status> {
            if document.is_null() {
                set_error(err, err_cap, "incremental document handle is null");
                return Err(Status::ZMARK_ERR_NULL);
            }
            // SAFETY: `document` is non-null and live per caller contract.
            // `addr_of!` accesses only `state_bits` without creating an
            // aliasing reference over `inner`.
            let state_bits = unsafe { &*ptr::addr_of!((*document).state_bits) };
            let mut cur = state_bits.load(Ordering::Relaxed);
            loop {
                if (cur & (WRITER_BIT | DEFERRED_FREE_BIT)) != 0 || cur >= MAX_READERS {
                    set_error(err, err_cap, REENTRANT_ERR);
                    return Err(Status::ZMARK_ERR_INVALID);
                }
                match state_bits.compare_exchange_weak(
                    cur,
                    cur + 1,
                    Ordering::Acquire,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => return Ok(Self { ptr: document }),
                    Err(next) => cur = next,
                }
            }
        }

        fn state(&self) -> &IncrementalDocState {
            // SAFETY: `self` holds a shared reader count while `WRITER_BIT` is
            // clear, so no `&mut IncrementalDocState` can exist.
            unsafe { &*UnsafeCell::raw_get(ptr::addr_of!((*self.ptr).inner)) }
        }
    }

    impl Drop for SharedGuard {
        fn drop(&mut self) {
            // SAFETY: `self.ptr` remains live while this shared reader is active
            // per caller contract; `SharedGuard` never frees the handle.
            let state_bits = unsafe { &*ptr::addr_of!((*self.ptr).state_bits) };
            state_bits.fetch_sub(1, Ordering::Release);
        }
    }

    /// An `O(1)` persistent snapshot of a `zmark_incremental_doc`.
    ///
    /// Created with `zmark_incremental_snapshot` and released with
    /// `zmark_incremental_snapshot_free`. May outlive the document that created
    /// it, and can be restored only into that same document lineage.
    pub struct IncrementalSnapshotHandle {
        snapshot: IncrementalSnapshot,
    }

    fn status_for_error(error: &IncrementalError) -> Status {
        match error {
            IncrementalError::Panic(_) => Status::ZMARK_ERR_PANIC,
            IncrementalError::Edit(EditError::InputTooLarge { .. }) => Status::ZMARK_ERR_TOO_LARGE,
            IncrementalError::Edit(EditError::HtmlLengthOverflow) => Status::ZMARK_ERR_OUTPUT,
            IncrementalError::Edit(_) => Status::ZMARK_ERR_INVALID,
        }
    }

    /// Creates a persistent incremental document from `data[..len]` with
    /// strictly lazy HTML (no eager HTML render on open).
    ///
    /// `options` may be null for plain `CommonMark`. `data` may be null only
    /// when `len` is zero. On failure null is returned and `err` explains why.
    /// Release the returned handle with `zmark_incremental_free`.
    ///
    /// # Safety
    /// `options` must be null or a live handle from `zmark_options_create`;
    /// `data` must be readable for `len` bytes for the duration of the call,
    /// or null when `len` is zero; `err` must be null or writable for `err_cap`
    /// bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_create(
        options: *const OptionsHandle,
        data: *const c_char,
        len: usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut IncrementalDocHandle {
        let Ok(source) = validate_input(data, len, err, err_cap) else {
            return ptr::null_mut();
        };
        let options_ref: &CoreOptions = if options.is_null() {
            &crate::PLAIN
        } else {
            // SAFETY: non-null, live handle per caller contract.
            unsafe { &(*options).options.inner }
        };
        let doc = match IncrementalDoc::parse_inner(source, options_ref) {
            Ok(doc) => doc,
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                return ptr::null_mut();
            }
        };
        Box::into_raw(Box::new(IncrementalDocHandle {
            state_bits: AtomicUsize::new(0),
            inner: UnsafeCell::new(IncrementalDocState {
                doc,
                last_eager: None,
                last_lazy: None,
                problems: Mutex::new(Vec::new()),
            }),
        }))
    }

    /// Frees an incremental document handle and all borrowed views obtained
    /// from it. Null is accepted and ignored.
    ///
    /// Same-thread reentrant `zmark_incremental_free` from a host extension or
    /// highlighter callback consumes handle ownership immediately, invalidates
    /// the handle, causes the active outer call to fail with
    /// `ZMARK_ERR_INVALID` without writing `out` (an explicit exception to the
    /// ordinary rollback guarantee), and frees the handle when that outer call
    /// exits.
    ///
    /// # Safety
    /// `document` must be null or a live handle from `zmark_incremental_create`
    /// that has not been freed yet. Destroying `document` concurrently with
    /// another thread's active call (including shared readers such as
    /// `zmark_incremental_revision`, `zmark_incremental_problems`, or
    /// `zmark_incremental_snapshot`) is undefined behavior and requires
    /// external synchronization.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_free(document: *mut IncrementalDocHandle) {
        if document.is_null() {
            return;
        }
        let free_now = {
            // SAFETY: caller guarantees `document` is a live handle that has
            // not been freed yet and is not concurrently destroyed.
            let state_bits = unsafe { &*ptr::addr_of!((*document).state_bits) };
            match state_bits.compare_exchange(
                0,
                WRITER_BIT | DEFERRED_FREE_BIT,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => true,
                Err(cur) if (cur & WRITER_BIT) != 0 => {
                    state_bits.fetch_or(DEFERRED_FREE_BIT, Ordering::AcqRel);
                    false
                }
                Err(_) => {
                    // Concurrent destruction during a shared read or double-free
                    // violates the C ABI safety contract; never reclaim while
                    // shared readers remain active.
                    false
                }
            }
        };
        if free_now {
            // SAFETY: caller guarantees `document` came from `zmark_incremental_create`
            // and has not been freed yet; no guard or reference remains alive.
            drop(unsafe { Box::from_raw(document) });
        }
    }

    /// Reads the document's current monotonic revision number into `out`.
    ///
    /// Fails with `ZMARK_ERR_INVALID` and leaves `out` untouched if called
    /// reentrantly during an active exclusive operation on `document`.
    ///
    /// # Safety
    /// `document` must be a live handle from `zmark_incremental_create` that
    /// is not concurrently freed on another thread; `out` must be writable;
    /// `err` must be null or writable for `err_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_revision(
        document: *const IncrementalDocHandle,
        out: *mut u64,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let guard = match unsafe { SharedGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        // SAFETY: `out` checked non-null and writable per caller contract.
        unsafe { *out = guard.state().doc.revision() };
        Status::ZMARK_OK
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` eagerly, replacing
    /// that range with `inserted[..inserted_len]`, and writes exact revisioned
    /// HTML splices into `out`.
    ///
    /// On error (`ZMARK_ERR_INVALID`, `ZMARK_ERR_UTF8`, `ZMARK_ERR_TOO_LARGE`,
    /// `ZMARK_ERR_OUTPUT`, `ZMARK_ERR_NULL`, or `ZMARK_ERR_PANIC`), the document
    /// is rolled back atomically and `out` is untouched — except when a host
    /// callback frees `document` reentrantly via `zmark_incremental_free`, in
    /// which case handle ownership is consumed immediately, this call returns
    /// `ZMARK_ERR_INVALID` without writing `out`, and the handle is freed on
    /// exit. Reentrant calls on `document` from a host callback fail with
    /// `ZMARK_ERR_INVALID`.
    ///
    /// On `ZMARK_OK`, all borrowed pointers inside `*out` stay valid until the
    /// next mutating call on `document` or `zmark_incremental_free(document)`.
    ///
    /// Set `out->struct_size` to `sizeof(zmark_eager_edit_report)` first: a
    /// `struct_size` smaller than the 1.0 report fails with
    /// `ZMARK_ERR_INVALID` before the edit, leaving `document` and `out`
    /// unchanged.
    ///
    /// # Safety
    /// `document` must be a live handle from `zmark_incremental_create` that
    /// no other call uses during this one (and is not concurrently freed on
    /// another thread); `inserted` must be readable for `inserted_len` bytes
    /// or null when `inserted_len == 0`; `out` must be readable for its
    /// `struct_size` field and writable for the `struct_size` bytes it
    /// declares; `err` must be null or writable for `err_cap` bytes.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn zmark_incremental_apply_edit(
        document: *mut IncrementalDocHandle,
        start: usize,
        end: usize,
        inserted: *const c_char,
        inserted_len: usize,
        out: *mut ZMarkEagerEditReport,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let mut guard = match unsafe { ExclusiveGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        // SAFETY: `out` checked non-null; the caller's contract makes its
        // `struct_size` readable.
        let out_len = match unsafe { crate::sized::out_size(out) } {
            Ok(len) => len,
            Err(message) => {
                set_error(err, err_cap, &message);
                return Status::ZMARK_ERR_INVALID;
            }
        };
        let inserted = match validate_input(inserted, inserted_len, err, err_cap) {
            Ok(text) => text,
            Err(status) => return status,
        };
        let result = guard.state_mut().doc.apply_edit_eager(start..end, inserted);
        if guard.is_deferred_free() {
            set_error(err, err_cap, DEFERRED_FREE_ERR);
            return Status::ZMARK_ERR_INVALID;
        }
        match result {
            Ok(report) => {
                let state = guard.state_mut();
                state.invalidate_borrowed();
                let (storage, view) = EagerReportStorage::build(&report);
                state.last_eager = Some(storage);
                // SAFETY: `out` checked non-null, and the caller's contract
                // makes the `struct_size` bytes it declared writable.
                unsafe { crate::sized::write_sized(out, &view, out_len) };
                Status::ZMARK_OK
            }
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                status_for_error(&error)
            }
        }
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` eagerly, replacing
    /// that range with `inserted[..inserted_len]` (UTF-8), and writes exact
    /// revisioned HTML splices into `out`.
    ///
    /// Rejects surrogate-pair splits and out-of-bounds ranges with
    /// `ZMARK_ERR_INVALID` and leaves `document` and `out` unchanged. Not
    /// reentrant: reentrant calls on `document` from a host callback fail with
    /// `ZMARK_ERR_INVALID`, and same-thread reentrant `zmark_incremental_free`
    /// causes this call to fail with `ZMARK_ERR_INVALID` without writing `out`
    /// and frees the handle on exit.
    ///
    /// On `ZMARK_OK`, all borrowed pointers inside `*out` stay valid until the
    /// next mutating call on `document` or `zmark_incremental_free(document)`.
    /// Set `out->struct_size` as `zmark_incremental_apply_edit` describes.
    ///
    /// # Safety
    /// Same safety contract as `zmark_incremental_apply_edit`.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn zmark_incremental_apply_edit_utf16(
        document: *mut IncrementalDocHandle,
        start: usize,
        end: usize,
        inserted: *const c_char,
        inserted_len: usize,
        out: *mut ZMarkEagerEditReport,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let mut guard = match unsafe { ExclusiveGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        // SAFETY: `out` checked non-null; the caller's contract makes its
        // `struct_size` readable.
        let out_len = match unsafe { crate::sized::out_size(out) } {
            Ok(len) => len,
            Err(message) => {
                set_error(err, err_cap, &message);
                return Status::ZMARK_ERR_INVALID;
            }
        };
        let inserted = match validate_input(inserted, inserted_len, err, err_cap) {
            Ok(text) => text,
            Err(status) => return status,
        };
        let result = guard
            .state_mut()
            .doc
            .apply_edit_utf16_eager(start..end, inserted);
        if guard.is_deferred_free() {
            set_error(err, err_cap, DEFERRED_FREE_ERR);
            return Status::ZMARK_ERR_INVALID;
        }
        match result {
            Ok(report) => {
                let state = guard.state_mut();
                state.invalidate_borrowed();
                let (storage, view) = EagerReportStorage::build(&report);
                state.last_eager = Some(storage);
                // SAFETY: `out` checked non-null, and the caller's contract
                // makes the `struct_size` bytes it declared writable.
                unsafe { crate::sized::write_sized(out, &view, out_len) };
                Status::ZMARK_OK
            }
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                status_for_error(&error)
            }
        }
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` lazily (no HTML
    /// rendering) and writes the dirty block ranges into `out`.
    ///
    /// Render visible viewports via `zmark_incremental_render_block_range` or
    /// full HTML via `zmark_incremental_html`. On error, `document` and `out`
    /// are unchanged, except when a host callback frees `document` reentrantly
    /// via `zmark_incremental_free` (which fails with `ZMARK_ERR_INVALID`
    /// without writing `out` and frees the handle on exit). Reentrant calls on
    /// `document` from a host callback fail with `ZMARK_ERR_INVALID`. On
    /// `ZMARK_OK`, `out->dirty_block_ranges` stays valid until the next
    /// mutating call on `document` or `zmark_incremental_free`.
    ///
    /// Set `out->struct_size` to `sizeof(zmark_lazy_invalidation)` first: a
    /// `struct_size` smaller than the 1.0 report fails with
    /// `ZMARK_ERR_INVALID` before the edit, leaving `document` and `out`
    /// unchanged.
    ///
    /// # Safety
    /// Same safety contract as `zmark_incremental_apply_edit`.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn zmark_incremental_apply_edit_lazy(
        document: *mut IncrementalDocHandle,
        start: usize,
        end: usize,
        inserted: *const c_char,
        inserted_len: usize,
        out: *mut ZMarkLazyInvalidation,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let mut guard = match unsafe { ExclusiveGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        // SAFETY: `out` checked non-null; the caller's contract makes its
        // `struct_size` readable.
        let out_len = match unsafe { crate::sized::out_size(out) } {
            Ok(len) => len,
            Err(message) => {
                set_error(err, err_cap, &message);
                return Status::ZMARK_ERR_INVALID;
            }
        };
        let inserted = match validate_input(inserted, inserted_len, err, err_cap) {
            Ok(text) => text,
            Err(status) => return status,
        };
        let result = guard.state_mut().doc.apply_edit_lazy(start..end, inserted);
        if guard.is_deferred_free() {
            set_error(err, err_cap, DEFERRED_FREE_ERR);
            return Status::ZMARK_ERR_INVALID;
        }
        match result {
            Ok(report) => {
                let state = guard.state_mut();
                state.invalidate_borrowed();
                let (storage, view) = LazyReportStorage::build(report);
                state.last_lazy = Some(storage);
                // SAFETY: `out` checked non-null, and the caller's contract
                // makes the `struct_size` bytes it declared writable.
                unsafe { crate::sized::write_sized(out, &view, out_len) };
                Status::ZMARK_OK
            }
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                status_for_error(&error)
            }
        }
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` lazily (no HTML
    /// rendering) and writes the dirty block ranges into `out`.
    ///
    /// Rejects surrogate-pair splits and out-of-bounds ranges with
    /// `ZMARK_ERR_INVALID` and leaves `document` and `out` unchanged. Not
    /// reentrant: reentrant calls on `document` from a host callback fail with
    /// `ZMARK_ERR_INVALID`, and same-thread reentrant `zmark_incremental_free`
    /// fails with `ZMARK_ERR_INVALID` without writing `out` and frees the
    /// handle on exit. Set `out->struct_size` as
    /// `zmark_incremental_apply_edit_lazy` describes.
    ///
    /// # Safety
    /// Same safety contract as `zmark_incremental_apply_edit`.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn zmark_incremental_apply_edit_utf16_lazy(
        document: *mut IncrementalDocHandle,
        start: usize,
        end: usize,
        inserted: *const c_char,
        inserted_len: usize,
        out: *mut ZMarkLazyInvalidation,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let mut guard = match unsafe { ExclusiveGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        // SAFETY: `out` checked non-null; the caller's contract makes its
        // `struct_size` readable.
        let out_len = match unsafe { crate::sized::out_size(out) } {
            Ok(len) => len,
            Err(message) => {
                set_error(err, err_cap, &message);
                return Status::ZMARK_ERR_INVALID;
            }
        };
        let inserted = match validate_input(inserted, inserted_len, err, err_cap) {
            Ok(text) => text,
            Err(status) => return status,
        };
        let result = guard
            .state_mut()
            .doc
            .apply_edit_utf16_lazy(start..end, inserted);
        if guard.is_deferred_free() {
            set_error(err, err_cap, DEFERRED_FREE_ERR);
            return Status::ZMARK_ERR_INVALID;
        }
        match result {
            Ok(report) => {
                let state = guard.state_mut();
                state.invalidate_borrowed();
                let (storage, view) = LazyReportStorage::build(report);
                state.last_lazy = Some(storage);
                // SAFETY: `out` checked non-null, and the caller's contract
                // makes the `struct_size` bytes it declared writable.
                unsafe { crate::sized::write_sized(out, &view, out_len) };
                Status::ZMARK_OK
            }
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                status_for_error(&error)
            }
        }
    }

    /// Renders only the pages intersecting top-level block range
    /// `[block_start, block_end)` on demand into an owned `zmark_string`.
    ///
    /// Release `out` with `zmark_string_free`. On failure `out` is untouched.
    /// Not reentrant: reentrant calls on `document` from a host callback fail
    /// with `ZMARK_ERR_INVALID`, and same-thread reentrant
    /// `zmark_incremental_free` fails with `ZMARK_ERR_INVALID` without writing
    /// `out` and frees the handle on exit.
    ///
    /// # Safety
    /// `document` must be a live handle from `zmark_incremental_create` that
    /// no other call uses during this one (and is not concurrently freed on
    /// another thread); `out` must be writable; `err` must be null or writable
    /// for `err_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_render_block_range(
        document: *mut IncrementalDocHandle,
        block_start: usize,
        block_end: usize,
        out: *mut ZMarkString,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let mut guard = match unsafe { ExclusiveGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        let result = guard
            .state_mut()
            .doc
            .render_block_range(block_start..block_end);
        if guard.is_deferred_free() {
            set_error(err, err_cap, DEFERRED_FREE_ERR);
            return Status::ZMARK_ERR_INVALID;
        }
        match result {
            Ok(html) => write_string(&html, out, err, err_cap),
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                status_for_error(&error)
            }
        }
    }

    /// Materializes and returns the document's full HTML into an owned
    /// `zmark_string`.
    ///
    /// Release `out` with `zmark_string_free`. On failure `out` is untouched.
    /// Not reentrant: reentrant calls on `document` from a host callback fail
    /// with `ZMARK_ERR_INVALID`, and same-thread reentrant
    /// `zmark_incremental_free` fails with `ZMARK_ERR_INVALID` without writing
    /// `out` and frees the handle on exit.
    ///
    /// # Safety
    /// `document` must be a live handle from `zmark_incremental_create` that
    /// no other call uses during this one (and is not concurrently freed on
    /// another thread); `out` must be writable; `err` must be null or writable
    /// for `err_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_html(
        document: *mut IncrementalDocHandle,
        out: *mut ZMarkString,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let mut guard = match unsafe { ExclusiveGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        let result = guard.state_mut().doc.html();
        if guard.is_deferred_free() {
            set_error(err, err_cap, DEFERRED_FREE_ERR);
            return Status::ZMARK_ERR_INVALID;
        }
        match result {
            Ok(html) => write_string(&html, out, err, err_cap),
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                status_for_error(&error)
            }
        }
    }

    /// Reads the document's problems in document order.
    ///
    /// The returned list borrows from `document` and stays valid until the next
    /// mutating call on `document` (`zmark_incremental_apply_edit*`,
    /// `zmark_incremental_restore`) or `zmark_incremental_free`. Fails with
    /// `ZMARK_ERR_INVALID` and leaves `out` untouched if called reentrantly
    /// during an active exclusive operation on `document`.
    ///
    /// # Safety
    /// `document` must be a live handle from `zmark_incremental_create` that
    /// is not concurrently freed on another thread; `out` must be writable;
    /// `err` must be null or writable for `err_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_problems(
        document: *const IncrementalDocHandle,
        out: *mut ZMarkProblemList,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let guard = match unsafe { SharedGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        let state = guard.state();
        let reports = match state.doc.problems() {
            Ok(reports) => reports,
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                return status_for_error(&error);
            }
        };
        let mut tables = state
            .problems
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let list = match tables.last() {
            Some(current) if current.entries.len() == reports.len() => ZMarkProblemList {
                items: if current.entries.is_empty() {
                    ptr::null()
                } else {
                    current.entries.as_ptr()
                },
                len: current.entries.len(),
            },
            _ => {
                let table = ProblemTable::new(&reports);
                let list = ZMarkProblemList {
                    items: if table.entries.is_empty() {
                        ptr::null()
                    } else {
                        table.entries.as_ptr()
                    },
                    len: table.entries.len(),
                };
                tables.push(table);
                list
            }
        };
        // SAFETY: `out` checked non-null and writable per caller contract.
        unsafe { *out = list };
        Status::ZMARK_OK
    }

    /// Takes an `O(1)` persistent snapshot of `document`.
    ///
    /// Release the returned handle with `zmark_incremental_snapshot_free`.
    /// Returns null and writes an explanation to `err` if `document` is null
    /// or if called reentrantly during an active exclusive operation on
    /// `document`.
    ///
    /// # Safety
    /// `document` must be a live handle from `zmark_incremental_create` that
    /// is not concurrently freed on another thread; `err` must be null or
    /// writable for `err_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_snapshot(
        document: *const IncrementalDocHandle,
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut IncrementalSnapshotHandle {
        // SAFETY: caller contract.
        let Ok(guard) = (unsafe { SharedGuard::acquire(document, err, err_cap) }) else {
            return ptr::null_mut();
        };
        Box::into_raw(Box::new(IncrementalSnapshotHandle {
            snapshot: guard.state().doc.snapshot(),
        }))
    }

    /// Reads the revision number at which `snapshot` was taken into `out`.
    ///
    /// # Safety
    /// `snapshot` must be a live handle from `zmark_incremental_snapshot`;
    /// `out` must be writable; `err` must be null or writable for `err_cap`
    /// bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_snapshot_revision(
        snapshot: *const IncrementalSnapshotHandle,
        out: *mut u64,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        let Some(snapshot) = (unsafe { snapshot.as_ref() }) else {
            set_error(err, err_cap, "incremental snapshot handle is null");
            return Status::ZMARK_ERR_NULL;
        };
        if out.is_null() {
            set_error(err, err_cap, "output pointer is null");
            return Status::ZMARK_ERR_NULL;
        }
        // SAFETY: `out` checked non-null and writable per caller contract.
        unsafe { *out = snapshot.snapshot.revision() };
        Status::ZMARK_OK
    }

    /// Frees an incremental snapshot handle. Null is accepted and ignored.
    ///
    /// # Safety
    /// `snapshot` must be null or a live handle from `zmark_incremental_snapshot`
    /// that has not been freed yet.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_snapshot_free(
        snapshot: *mut IncrementalSnapshotHandle,
    ) {
        if snapshot.is_null() {
            return;
        }
        // SAFETY: caller guarantees `snapshot` came from `zmark_incremental_snapshot`
        // and has not been freed yet.
        drop(unsafe { Box::from_raw(snapshot) });
    }

    /// Restores `document` to `snapshot`, resyncing global indexes and advancing
    /// `document`'s revision monotonically.
    ///
    /// Rejects snapshots from a different document lineage with
    /// `ZMARK_ERR_INVALID` without mutating `document`. Not reentrant:
    /// reentrant calls on `document` from a host callback fail with
    /// `ZMARK_ERR_INVALID`, and same-thread reentrant `zmark_incremental_free`
    /// fails with `ZMARK_ERR_INVALID` and frees the handle on exit. On
    /// `ZMARK_OK`, all previously borrowed views from `document` are
    /// invalidated.
    ///
    /// # Safety
    /// `document` must be a live handle from `zmark_incremental_create` that
    /// no other call uses during this one (and is not concurrently freed on
    /// another thread); `snapshot` must be a live handle from
    /// `zmark_incremental_snapshot`; `err` must be null or writable for
    /// `err_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn zmark_incremental_restore(
        document: *mut IncrementalDocHandle,
        snapshot: *const IncrementalSnapshotHandle,
        err: *mut c_char,
        err_cap: usize,
    ) -> Status {
        // SAFETY: caller contract.
        let mut guard = match unsafe { ExclusiveGuard::acquire(document, err, err_cap) } {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(snapshot) = (unsafe { snapshot.as_ref() }) else {
            set_error(err, err_cap, "incremental snapshot handle is null");
            return Status::ZMARK_ERR_NULL;
        };
        let result = guard.state_mut().doc.restore(&snapshot.snapshot);
        if guard.is_deferred_free() {
            set_error(err, err_cap, DEFERRED_FREE_ERR);
            return Status::ZMARK_ERR_INVALID;
        }
        match result {
            Ok(()) => {
                guard.state_mut().invalidate_borrowed();
                Status::ZMARK_OK
            }
            Err(error) => {
                set_error(err, err_cap, &error.to_string());
                status_for_error(&error)
            }
        }
    }
}

#[cfg(feature = "c-abi")]
pub use c_abi::{
    IncrementalDocHandle, IncrementalSnapshotHandle, ZMarkBlockRange, ZMarkEagerEditReport,
    ZMarkHtmlSplice, ZMarkLazyInvalidation, zmark_incremental_apply_edit,
    zmark_incremental_apply_edit_lazy, zmark_incremental_apply_edit_utf16,
    zmark_incremental_apply_edit_utf16_lazy, zmark_incremental_create, zmark_incremental_free,
    zmark_incremental_html, zmark_incremental_problems, zmark_incremental_render_block_range,
    zmark_incremental_restore, zmark_incremental_revision, zmark_incremental_snapshot,
    zmark_incremental_snapshot_free, zmark_incremental_snapshot_revision,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safe::{HostExtension, HostHooks, Incremental, Options};

    #[test]
    fn ffi_snapshot_and_restore_share_extension_errors_via_arc_cow() {
        let big_payload = "E".repeat(64 * 1024);
        let hooks = HostHooks {
            incremental: Incremental::BlockLocalPass,
            post_process: Some(Box::new(move |_text: &str| Err(big_payload.clone()))),
            ..HostHooks::default()
        };
        let mut opts = Options::new();
        opts.enable_host(Arc::new(
            HostExtension::from_hooks("big-err".to_string(), vec![], vec![], hooks).unwrap(),
        ))
        .unwrap();
        opts.set_highlighter(Box::new(|_code, lang| {
            if lang == "boom" {
                Err(String::from("render-boom"))
            } else {
                Ok(None)
            }
        }));

        let mut doc = IncrementalDoc::parse("hello\n\n```boom\nx\n```\n", Some(&opts))
            .expect("parse with big error");
        let probs = doc.problems().unwrap();
        assert_eq!(probs.len(), 1);
        assert!(probs[0].message.len() > 64 * 1024);

        let snap = doc.snapshot();
        assert!(
            Arc::ptr_eq(&doc.extension_errors, &snap.extension_errors),
            "snapshot must share Arc<ExtensionErrors> in O(1) without deep-cloning"
        );
        for _ in 0..32 {
            let s = doc.snapshot();
            assert!(Arc::ptr_eq(&doc.extension_errors, &s.extension_errors));
        }

        // Rendering latches a new highlighter error via copy-on-write, leaving
        // `snap`'s Arc untouched.
        let _ = doc.html().unwrap();
        assert_eq!(doc.problems().unwrap().len(), 2);
        assert!(!Arc::ptr_eq(&doc.extension_errors, &snap.extension_errors));
        assert_eq!(snap.extension_errors.entries.len(), 1);

        // Restoring `snap` shares `snap.extension_errors` by Arc pointer again.
        doc.restore(&snap).unwrap();
        assert!(
            Arc::ptr_eq(&doc.extension_errors, &snap.extension_errors),
            "restore must share Arc<ExtensionErrors> in O(1) without deep-cloning"
        );
        assert_eq!(doc.problems().unwrap().len(), 1);
    }

    #[cfg(feature = "c-abi")]
    mod c_abi_reentrancy_tests {
        use std::ffi::{CStr, c_char, c_void};
        use std::ptr;
        use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        use super::*;
        use crate::{
            Status, ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS, ZMarkHighlighter, ZMarkHostVTable,
            ZMarkProblemList, ZMarkSpan, ZMarkString, zmark_options_create,
            zmark_options_enable_builtin, zmark_options_enable_host, zmark_options_free,
            zmark_options_set_highlighter, zmark_string_free,
        };

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum HookMode {
            ProbeAll,
            FreeSelf,
        }

        struct Control {
            doc: AtomicPtr<IncrementalDocHandle>,
            snap: AtomicPtr<IncrementalSnapshotHandle>,
            armed: AtomicBool,
            mode: HookMode,
            callback_count: AtomicUsize,
            free_count: AtomicUsize,
            free_count_inside_callback: AtomicUsize,
            post_free_rev_status: Mutex<Option<Status>>,
            probe_results: Mutex<Vec<(&'static str, Status, String)>>,
        }

        impl Control {
            fn new(mode: HookMode) -> Arc<Self> {
                Arc::new(Self {
                    doc: AtomicPtr::new(ptr::null_mut()),
                    snap: AtomicPtr::new(ptr::null_mut()),
                    armed: AtomicBool::new(false),
                    mode,
                    callback_count: AtomicUsize::new(0),
                    free_count: AtomicUsize::new(0),
                    free_count_inside_callback: AtomicUsize::new(usize::MAX),
                    post_free_rev_status: Mutex::new(None),
                    probe_results: Mutex::new(Vec::new()),
                })
            }
        }

        struct HookCtx {
            control: Arc<Control>,
        }

        fn err_string(buf: &[c_char]) -> String {
            // SAFETY: `set_error` always NUL-terminates non-empty buffers, and
            // callers zero-initialize `buf`.
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        }

        #[allow(clippy::too_many_lines)]
        unsafe fn run_hook_action(control: &Control) {
            if !control.armed.swap(false, Ordering::AcqRel) {
                return;
            }
            control.callback_count.fetch_add(1, Ordering::SeqCst);
            let doc = control.doc.load(Ordering::Acquire);
            assert!(!doc.is_null());

            match control.mode {
                HookMode::ProbeAll => {
                    let snap = control.snap.load(Ordering::Acquire);
                    assert!(!snap.is_null());
                    let ins = b"x";
                    let mut out_results = Vec::new();

                    let mut err = [0 as c_char; 256];
                    let mut eager = ZMarkEagerEditReport {
                        struct_size: std::mem::size_of::<ZMarkEagerEditReport>(),
                        base_revision: 99,
                        new_revision: 99,
                        patches: ptr::null(),
                        patches_len: 7,
                        has_footer_patch: 1,
                        footer_patch: ZMarkHtmlSplice {
                            old_html_start: 1,
                            old_html_end: 2,
                            new_html: ptr::null(),
                            new_html_len: 3,
                            old_block_start: 0,
                            old_block_end: 0,
                            new_block_start: 0,
                            new_block_end: 0,
                            source_start: 0,
                            source_end: 0,
                            source_utf16_start: 0,
                            source_utf16_end: 0,
                        },
                        changed_spans: ptr::null(),
                        changed_spans_len: 4,
                        fell_back_to_full: 1,
                    };
                    let st = unsafe {
                        zmark_incremental_apply_edit(
                            doc,
                            0,
                            0,
                            ins.as_ptr().cast(),
                            ins.len(),
                            &raw mut eager,
                            err.as_mut_ptr(),
                            err.len(),
                        )
                    };
                    assert_eq!(eager.base_revision, 99);
                    assert_eq!(eager.patches_len, 7);
                    out_results.push(("apply_edit", st, err_string(&err)));

                    err.fill(0);
                    let st = unsafe {
                        zmark_incremental_apply_edit_utf16(
                            doc,
                            0,
                            0,
                            ins.as_ptr().cast(),
                            ins.len(),
                            &raw mut eager,
                            err.as_mut_ptr(),
                            err.len(),
                        )
                    };
                    assert_eq!(eager.base_revision, 99);
                    out_results.push(("apply_edit_utf16", st, err_string(&err)));

                    err.fill(0);
                    let mut lazy = ZMarkLazyInvalidation {
                        struct_size: std::mem::size_of::<ZMarkLazyInvalidation>(),
                        base_revision: 88,
                        new_revision: 88,
                        old_block_start: 1,
                        old_block_end: 2,
                        new_block_start: 3,
                        new_block_end: 4,
                        dirty_block_ranges: ptr::null(),
                        dirty_block_ranges_len: 5,
                        footer_dirty: 1,
                        fell_back_to_full: 1,
                    };
                    let st = unsafe {
                        zmark_incremental_apply_edit_lazy(
                            doc,
                            0,
                            0,
                            ins.as_ptr().cast(),
                            ins.len(),
                            &raw mut lazy,
                            err.as_mut_ptr(),
                            err.len(),
                        )
                    };
                    assert_eq!(lazy.base_revision, 88);
                    out_results.push(("apply_edit_lazy", st, err_string(&err)));

                    err.fill(0);
                    let st = unsafe {
                        zmark_incremental_apply_edit_utf16_lazy(
                            doc,
                            0,
                            0,
                            ins.as_ptr().cast(),
                            ins.len(),
                            &raw mut lazy,
                            err.as_mut_ptr(),
                            err.len(),
                        )
                    };
                    assert_eq!(lazy.base_revision, 88);
                    out_results.push(("apply_edit_utf16_lazy", st, err_string(&err)));

                    err.fill(0);
                    let mut html = ZMarkString {
                        data: ptr::null_mut(),
                        len: 77,
                    };
                    let st = unsafe {
                        zmark_incremental_html(doc, &raw mut html, err.as_mut_ptr(), err.len())
                    };
                    assert!(html.data.is_null());
                    assert_eq!(html.len, 77);
                    out_results.push(("html", st, err_string(&err)));

                    err.fill(0);
                    let st = unsafe {
                        zmark_incremental_render_block_range(
                            doc,
                            0,
                            1,
                            &raw mut html,
                            err.as_mut_ptr(),
                            err.len(),
                        )
                    };
                    assert!(html.data.is_null());
                    assert_eq!(html.len, 77);
                    out_results.push(("render_block_range", st, err_string(&err)));

                    err.fill(0);
                    let mut rev = 12345u64;
                    let st = unsafe {
                        zmark_incremental_revision(doc, &raw mut rev, err.as_mut_ptr(), err.len())
                    };
                    assert_eq!(rev, 12345);
                    out_results.push(("revision", st, err_string(&err)));

                    err.fill(0);
                    let mut probs = ZMarkProblemList {
                        items: ptr::null(),
                        len: 42,
                    };
                    let st = unsafe {
                        zmark_incremental_problems(doc, &raw mut probs, err.as_mut_ptr(), err.len())
                    };
                    assert!(probs.items.is_null());
                    assert_eq!(probs.len, 42);
                    out_results.push(("problems", st, err_string(&err)));

                    err.fill(0);
                    let reentrant_snap =
                        unsafe { zmark_incremental_snapshot(doc, err.as_mut_ptr(), err.len()) };
                    assert!(reentrant_snap.is_null());
                    out_results.push(("snapshot", Status::ZMARK_ERR_INVALID, err_string(&err)));

                    err.fill(0);
                    let st = unsafe {
                        zmark_incremental_restore(doc, snap, err.as_mut_ptr(), err.len())
                    };
                    out_results.push(("restore", st, err_string(&err)));

                    *control.probe_results.lock().unwrap() = out_results;
                }
                HookMode::FreeSelf => {
                    unsafe { zmark_incremental_free(doc) };
                    control
                        .free_count_inside_callback
                        .store(control.free_count.load(Ordering::SeqCst), Ordering::SeqCst);
                    let mut rev = 0u64;
                    let mut err = [0 as c_char; 256];
                    let st = unsafe {
                        zmark_incremental_revision(doc, &raw mut rev, err.as_mut_ptr(), err.len())
                    };
                    *control.post_free_rev_status.lock().unwrap() = Some(st);
                }
            }
        }

        unsafe extern "C" fn host_free_ctx(ctx: *mut c_void) {
            let boxed = unsafe { Box::from_raw(ctx.cast::<HookCtx>()) };
            boxed.control.free_count.fetch_add(1, Ordering::SeqCst);
            drop(boxed);
        }

        unsafe extern "C" fn host_begin_render(ctx: *mut c_void) -> i32 {
            let hook_ctx = unsafe { &*ctx.cast::<HookCtx>() };
            unsafe { run_hook_action(&hook_ctx.control) };
            0
        }

        unsafe extern "C" fn host_post_process(
            ctx: *mut c_void,
            _text: *const u8,
            _text_len: usize,
            _out: *mut ZMarkSpan,
        ) -> i32 {
            let hook_ctx = unsafe { &*ctx.cast::<HookCtx>() };
            unsafe { run_hook_action(&hook_ctx.control) };
            0
        }

        unsafe extern "C" fn c_highlight(
            ctx: *mut c_void,
            _code: *const u8,
            _code_len: usize,
            _language: *const u8,
            _language_len: usize,
            out: *mut ZMarkSpan,
        ) -> i32 {
            let hook_ctx = unsafe { &*ctx.cast::<HookCtx>() };
            unsafe { run_hook_action(&hook_ctx.control) };
            let snippet = b"<em>hi</em>";
            unsafe {
                *out = ZMarkSpan {
                    data: snippet.as_ptr(),
                    len: snippet.len(),
                };
            }
            1
        }

        fn make_host_options(
            control: &Arc<Control>,
            use_begin_render: bool,
            use_post_process: bool,
        ) -> *mut crate::OptionsHandle {
            let opts = zmark_options_create();
            assert!(!opts.is_null());
            let name = b"reentrant-host";
            let ctx = Box::into_raw(Box::new(HookCtx {
                control: Arc::clone(control),
            }))
            .cast::<c_void>();
            let vtable = ZMarkHostVTable {
                ctx,
                free_ctx: Some(host_free_ctx),
                name: ZMarkSpan {
                    data: name.as_ptr(),
                    len: name.len(),
                },
                incremental: ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS,
                begin_render: use_begin_render.then_some(host_begin_render),
                post_process: use_post_process.then_some(host_post_process),
                ..ZMarkHostVTable::default()
            };
            let mut err = [0 as c_char; 256];
            let st = unsafe {
                zmark_options_enable_host(opts, &raw const vtable, err.as_mut_ptr(), err.len())
            };
            assert_eq!(
                st,
                Status::ZMARK_OK,
                "enable_host failed: {}",
                err_string(&err)
            );
            opts
        }

        fn make_highlighter_options(control: &Arc<Control>) -> *mut crate::OptionsHandle {
            let opts = zmark_options_create();
            assert!(!opts.is_null());
            let ctx = Box::into_raw(Box::new(HookCtx {
                control: Arc::clone(control),
            }))
            .cast::<c_void>();
            let hl = ZMarkHighlighter {
                ctx,
                highlight: Some(c_highlight),
                free_ctx: Some(host_free_ctx),
                ..ZMarkHighlighter::default()
            };
            let mut err = [0 as c_char; 256];
            let st = unsafe {
                zmark_options_set_highlighter(opts, &raw const hl, err.as_mut_ptr(), err.len())
            };
            assert_eq!(
                st,
                Status::ZMARK_OK,
                "set_highlighter failed: {}",
                err_string(&err)
            );
            opts
        }

        fn assert_all_ten_probes_rejected(control: &Control) {
            let results = control.probe_results.lock().unwrap();
            assert_eq!(results.len(), 10, "expected all 10 reentrant probes to run");
            for (name, status, message) in results.iter() {
                assert_eq!(
                    *status,
                    Status::ZMARK_ERR_INVALID,
                    "reentrant {name} must fail with ZMARK_ERR_INVALID (err: {message})"
                );
                assert!(
                    message.contains("already in use"),
                    "reentrant {name} error must explain handle is in use, got: {message}"
                );
            }
        }

        #[test]
        #[allow(clippy::too_many_lines)]
        fn c_abi_reentrant_calls_from_host_render_hook_are_rejected_and_outer_succeeds() {
            let control = Control::new(HookMode::ProbeAll);
            let opts = make_host_options(&control, true, false);
            let src = b"hello\n\nworld\n";
            let mut err = [0 as c_char; 256];
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null(), "create failed: {}", err_string(&err));
            unsafe { zmark_options_free(opts) };

            let snap = unsafe { zmark_incremental_snapshot(doc, err.as_mut_ptr(), err.len()) };
            assert!(!snap.is_null());
            control.doc.store(doc, Ordering::Release);
            control.snap.store(snap, Ordering::Release);

            // Outer call: zmark_incremental_html
            control.armed.store(true, Ordering::Release);
            let mut out = ZMarkString {
                data: ptr::null_mut(),
                len: 0,
            };
            let st =
                unsafe { zmark_incremental_html(doc, &raw mut out, err.as_mut_ptr(), err.len()) };
            assert_eq!(
                st,
                Status::ZMARK_OK,
                "outer html failed: {}",
                err_string(&err)
            );
            assert_eq!(control.callback_count.load(Ordering::SeqCst), 1);
            assert_all_ten_probes_rejected(&control);
            let rendered = unsafe {
                std::str::from_utf8(std::slice::from_raw_parts(out.data.cast::<u8>(), out.len))
                    .unwrap()
                    .to_owned()
            };
            assert_eq!(rendered, "<p>hello</p>\n<p>world</p>\n");
            unsafe { zmark_string_free(out) };

            // Outer call: zmark_incremental_apply_edit (also triggers render hook)
            control.probe_results.lock().unwrap().clear();
            control.armed.store(true, Ordering::Release);
            let mut report = ZMarkEagerEditReport {
                struct_size: std::mem::size_of::<ZMarkEagerEditReport>(),
                base_revision: 0,
                new_revision: 0,
                patches: ptr::null(),
                patches_len: 0,
                has_footer_patch: 0,
                footer_patch: ZMarkHtmlSplice {
                    old_html_start: 0,
                    old_html_end: 0,
                    new_html: ptr::null(),
                    new_html_len: 0,
                    old_block_start: 0,
                    old_block_end: 0,
                    new_block_start: 0,
                    new_block_end: 0,
                    source_start: 0,
                    source_end: 0,
                    source_utf16_start: 0,
                    source_utf16_end: 0,
                },
                changed_spans: ptr::null(),
                changed_spans_len: 0,
                fell_back_to_full: 0,
            };
            let replacement = b"hi";
            let st = unsafe {
                zmark_incremental_apply_edit(
                    doc,
                    0,
                    5,
                    replacement.as_ptr().cast(),
                    replacement.len(),
                    &raw mut report,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(st, Status::ZMARK_OK);
            assert_eq!(report.new_revision, 1);
            assert_eq!(control.callback_count.load(Ordering::SeqCst), 2);
            assert_all_ten_probes_rejected(&control);

            // Handle remains completely usable afterwards.
            let mut rev = 0u64;
            assert_eq!(
                unsafe {
                    zmark_incremental_revision(doc, &raw mut rev, err.as_mut_ptr(), err.len())
                },
                Status::ZMARK_OK
            );
            assert_eq!(rev, 1);
            assert_eq!(
                unsafe { zmark_incremental_restore(doc, snap, err.as_mut_ptr(), err.len()) },
                Status::ZMARK_OK
            );

            assert_eq!(control.free_count.load(Ordering::SeqCst), 0);
            unsafe {
                zmark_incremental_snapshot_free(snap);
                zmark_incremental_free(doc);
            }
            assert_eq!(control.free_count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn c_abi_reentrant_calls_from_highlighter_are_rejected_and_outer_succeeds() {
            let control = Control::new(HookMode::ProbeAll);
            let opts = make_highlighter_options(&control);
            let src = b"```rust\nlet a = 1;\n```\n";
            let mut err = [0 as c_char; 256];
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null());
            unsafe { zmark_options_free(opts) };

            let snap = unsafe { zmark_incremental_snapshot(doc, err.as_mut_ptr(), err.len()) };
            assert!(!snap.is_null());
            control.doc.store(doc, Ordering::Release);
            control.snap.store(snap, Ordering::Release);

            // Trigger highlighter via render_block_range
            control.armed.store(true, Ordering::Release);
            let mut out = ZMarkString {
                data: ptr::null_mut(),
                len: 0,
            };
            let st = unsafe {
                zmark_incremental_render_block_range(
                    doc,
                    0,
                    1,
                    &raw mut out,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(st, Status::ZMARK_OK);
            assert_eq!(control.callback_count.load(Ordering::SeqCst), 1);
            assert_all_ten_probes_rejected(&control);
            let rendered = unsafe {
                std::str::from_utf8(std::slice::from_raw_parts(out.data.cast::<u8>(), out.len))
                    .unwrap()
                    .to_owned()
            };
            assert!(rendered.contains("<em>hi</em>"), "got {rendered}");
            unsafe { zmark_string_free(out) };

            unsafe {
                zmark_incremental_snapshot_free(snap);
                zmark_incremental_free(doc);
            }
            assert_eq!(control.free_count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn c_abi_reentrant_calls_from_post_process_during_lazy_edit_are_rejected() {
            let control = Control::new(HookMode::ProbeAll);
            let opts = make_host_options(&control, false, true);
            let src = b"alpha\n\nbeta\n";
            let mut err = [0 as c_char; 256];
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null());
            unsafe { zmark_options_free(opts) };

            let snap = unsafe { zmark_incremental_snapshot(doc, err.as_mut_ptr(), err.len()) };
            assert!(!snap.is_null());
            control.doc.store(doc, Ordering::Release);
            control.snap.store(snap, Ordering::Release);

            control.armed.store(true, Ordering::Release);
            let mut lazy = ZMarkLazyInvalidation {
                struct_size: std::mem::size_of::<ZMarkLazyInvalidation>(),
                base_revision: 0,
                new_revision: 0,
                old_block_start: 0,
                old_block_end: 0,
                new_block_start: 0,
                new_block_end: 0,
                dirty_block_ranges: ptr::null(),
                dirty_block_ranges_len: 0,
                footer_dirty: 0,
                fell_back_to_full: 0,
            };
            let ins = b"gamma";
            let st = unsafe {
                zmark_incremental_apply_edit_lazy(
                    doc,
                    0,
                    5,
                    ins.as_ptr().cast(),
                    ins.len(),
                    &raw mut lazy,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(st, Status::ZMARK_OK);
            assert_eq!(lazy.new_revision, 1);
            assert_eq!(control.callback_count.load(Ordering::SeqCst), 1);
            assert_all_ten_probes_rejected(&control);

            unsafe {
                zmark_incremental_snapshot_free(snap);
                zmark_incremental_free(doc);
            }
            assert_eq!(control.free_count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn c_abi_reentrant_free_during_html_defers_destruction_and_leaves_out_untouched() {
            let control = Control::new(HookMode::FreeSelf);
            let opts = make_host_options(&control, true, false);
            let src = b"hello\n";
            let mut err = [0 as c_char; 256];
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null());
            unsafe { zmark_options_free(opts) };
            control.doc.store(doc, Ordering::Release);
            control.armed.store(true, Ordering::Release);

            let mut out = ZMarkString {
                data: ptr::null_mut(),
                len: 0xDEAD,
            };
            let st =
                unsafe { zmark_incremental_html(doc, &raw mut out, err.as_mut_ptr(), err.len()) };
            assert_eq!(st, Status::ZMARK_ERR_INVALID);
            assert!(err_string(&err).contains("freed during a callback"));
            assert!(out.data.is_null(), "out.data must remain untouched");
            assert_eq!(out.len, 0xDEAD, "out.len must remain untouched");
            assert_eq!(control.callback_count.load(Ordering::SeqCst), 1);
            assert_eq!(control.free_count_inside_callback.load(Ordering::SeqCst), 0);
            assert_eq!(
                *control.post_free_rev_status.lock().unwrap(),
                Some(Status::ZMARK_ERR_INVALID)
            );
            assert_eq!(control.free_count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn c_abi_reentrant_free_during_apply_edit_defers_destruction_and_leaves_out_untouched() {
            let control = Control::new(HookMode::FreeSelf);
            let opts = make_host_options(&control, true, false);
            let src = b"hello\n";
            let mut err = [0 as c_char; 256];
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null());
            unsafe { zmark_options_free(opts) };
            control.doc.store(doc, Ordering::Release);
            control.armed.store(true, Ordering::Release);

            let mut out = ZMarkEagerEditReport {
                struct_size: std::mem::size_of::<ZMarkEagerEditReport>(),
                base_revision: 55,
                new_revision: 66,
                patches: ptr::null(),
                patches_len: 77,
                has_footer_patch: 0,
                footer_patch: ZMarkHtmlSplice {
                    old_html_start: 0,
                    old_html_end: 0,
                    new_html: ptr::null(),
                    new_html_len: 0,
                    old_block_start: 0,
                    old_block_end: 0,
                    new_block_start: 0,
                    new_block_end: 0,
                    source_start: 0,
                    source_end: 0,
                    source_utf16_start: 0,
                    source_utf16_end: 0,
                },
                changed_spans: ptr::null(),
                changed_spans_len: 88,
                fell_back_to_full: 0,
            };
            let ins = b"world";
            let st = unsafe {
                zmark_incremental_apply_edit(
                    doc,
                    0,
                    5,
                    ins.as_ptr().cast(),
                    ins.len(),
                    &raw mut out,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(st, Status::ZMARK_ERR_INVALID);
            assert!(err_string(&err).contains("freed during a callback"));
            assert_eq!(out.base_revision, 55);
            assert_eq!(out.new_revision, 66);
            assert_eq!(out.patches_len, 77);
            assert_eq!(out.changed_spans_len, 88);
            assert_eq!(control.free_count_inside_callback.load(Ordering::SeqCst), 0);
            assert_eq!(control.free_count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn c_abi_reentrant_free_during_apply_edit_lazy_defers_destruction() {
            let control = Control::new(HookMode::FreeSelf);
            let opts = make_host_options(&control, false, true);
            let src = b"hello\n";
            let mut err = [0 as c_char; 256];
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null());
            unsafe { zmark_options_free(opts) };
            control.doc.store(doc, Ordering::Release);
            control.armed.store(true, Ordering::Release);

            let mut out = ZMarkLazyInvalidation {
                struct_size: std::mem::size_of::<ZMarkLazyInvalidation>(),
                base_revision: 11,
                new_revision: 22,
                old_block_start: 33,
                old_block_end: 44,
                new_block_start: 55,
                new_block_end: 66,
                dirty_block_ranges: ptr::null(),
                dirty_block_ranges_len: 77,
                footer_dirty: 0,
                fell_back_to_full: 0,
            };
            let ins = b"world";
            let st = unsafe {
                zmark_incremental_apply_edit_lazy(
                    doc,
                    0,
                    5,
                    ins.as_ptr().cast(),
                    ins.len(),
                    &raw mut out,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(st, Status::ZMARK_ERR_INVALID);
            assert!(err_string(&err).contains("freed during a callback"));
            assert_eq!(out.base_revision, 11);
            assert_eq!(out.new_revision, 22);
            assert_eq!(out.dirty_block_ranges_len, 77);
            assert_eq!(control.free_count_inside_callback.load(Ordering::SeqCst), 0);
            assert_eq!(control.free_count.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn c_abi_reentrant_free_from_highlighter_during_render_block_range_defers_destruction() {
            let control = Control::new(HookMode::FreeSelf);
            let opts = make_highlighter_options(&control);
            let src = b"```rust\nlet x = 1;\n```\n";
            let mut err = [0 as c_char; 256];
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null());
            unsafe { zmark_options_free(opts) };
            control.doc.store(doc, Ordering::Release);
            control.armed.store(true, Ordering::Release);

            let mut out = ZMarkString {
                data: ptr::null_mut(),
                len: 0xBEEF,
            };
            let st = unsafe {
                zmark_incremental_render_block_range(
                    doc,
                    0,
                    1,
                    &raw mut out,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(st, Status::ZMARK_ERR_INVALID);
            assert!(err_string(&err).contains("freed during a callback"));
            assert!(out.data.is_null());
            assert_eq!(out.len, 0xBEEF);
            assert_eq!(control.free_count_inside_callback.load(Ordering::SeqCst), 0);
            assert_eq!(control.free_count.load(Ordering::SeqCst), 1);
        }

        #[test]
        #[allow(clippy::too_many_lines)]
        fn c_abi_mid_btree_panic_rolls_back_and_leaves_handle_usable() {
            struct PanicHookDisarm;
            impl Drop for PanicHookDisarm {
                fn drop(&mut self) {
                    zmark_incremental::_set_test_panic_hook(false);
                }
            }

            let opts = zmark_options_create();
            assert!(!opts.is_null());
            let mut err = [0 as c_char; 256];
            for builtin in ["gfm", "footnotes", "heading_identifiers"] {
                let st = unsafe {
                    zmark_options_enable_builtin(
                        opts,
                        builtin.as_ptr().cast(),
                        builtin.len(),
                        err.as_mut_ptr(),
                        err.len(),
                    )
                };
                assert_eq!(
                    st,
                    Status::ZMARK_OK,
                    "enable {builtin}: {}",
                    err_string(&err)
                );
            }

            let initial = "# Intro\n\nAlpha [link][r] and note[^1].\n\nMiddle paragraph.\n\n[r]: https://example.com/1\n\n[^1]: Footnote one.\n";
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    initial.as_ptr().cast(),
                    initial.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert!(!doc.is_null(), "create failed: {}", err_string(&err));
            unsafe { zmark_options_free(opts) };

            let read_html = |d: *mut IncrementalDocHandle| -> String {
                let mut s = ZMarkString {
                    data: ptr::null_mut(),
                    len: 0,
                };
                let mut e = [0 as c_char; 256];
                let st = unsafe { zmark_incremental_html(d, &raw mut s, e.as_mut_ptr(), e.len()) };
                assert_eq!(st, Status::ZMARK_OK, "html failed: {}", err_string(&e));
                let out = unsafe {
                    std::str::from_utf8(std::slice::from_raw_parts(s.data.cast::<u8>(), s.len))
                        .unwrap()
                        .to_owned()
                };
                unsafe { zmark_string_free(s) };
                out
            };

            let html0 = read_html(doc);
            let mut rev0 = 99u64;
            assert_eq!(
                unsafe {
                    zmark_incremental_revision(doc, &raw mut rev0, err.as_mut_ptr(), err.len())
                },
                Status::ZMARK_OK
            );
            assert_eq!(rev0, 0);

            // Arm the one-shot mid-B-tree panic hook after root/indexes mutation.
            let _disarm = PanicHookDisarm;
            zmark_incremental::_set_test_panic_hook(true);

            let mut out = ZMarkEagerEditReport {
                struct_size: std::mem::size_of::<ZMarkEagerEditReport>(),
                base_revision: 777,
                new_revision: 888,
                patches: ptr::null(),
                patches_len: 999,
                has_footer_patch: 0,
                footer_patch: ZMarkHtmlSplice {
                    old_html_start: 0,
                    old_html_end: 0,
                    new_html: ptr::null(),
                    new_html_len: 0,
                    old_block_start: 0,
                    old_block_end: 0,
                    new_block_start: 0,
                    new_block_end: 0,
                    source_start: 0,
                    source_end: 0,
                    source_utf16_start: 0,
                    source_utf16_end: 0,
                },
                changed_spans: ptr::null(),
                changed_spans_len: 555,
                fell_back_to_full: 0,
            };
            err.fill(0);
            let middle_off = initial.find("Middle").unwrap();
            let ins = b"Changed";
            let st = unsafe {
                zmark_incremental_apply_edit(
                    doc,
                    middle_off,
                    middle_off + "Middle".len(),
                    ins.as_ptr().cast(),
                    ins.len(),
                    &raw mut out,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(st, Status::ZMARK_ERR_PANIC);
            assert!(
                !err_string(&err).is_empty(),
                "panic err buffer must be non-empty"
            );
            assert_eq!(out.base_revision, 777);
            assert_eq!(out.new_revision, 888);
            assert_eq!(out.patches_len, 999);
            assert_eq!(out.changed_spans_len, 555);

            // Revision, HTML, and problems all match pre-panic state identically.
            let mut rev_after = 99u64;
            assert_eq!(
                unsafe {
                    zmark_incremental_revision(doc, &raw mut rev_after, err.as_mut_ptr(), err.len())
                },
                Status::ZMARK_OK
            );
            assert_eq!(rev_after, 0);
            assert_eq!(read_html(doc), html0);

            let mut probs = ZMarkProblemList {
                items: ptr::null(),
                len: 99,
            };
            assert_eq!(
                unsafe {
                    zmark_incremental_problems(doc, &raw mut probs, err.as_mut_ptr(), err.len())
                },
                Status::ZMARK_OK
            );
            assert_eq!(probs.len, 0);

            // Subsequent real edit succeeds cleanly on the rolled-back handle.
            err.fill(0);
            let st = unsafe {
                zmark_incremental_apply_edit(
                    doc,
                    middle_off,
                    middle_off + "Middle".len(),
                    ins.as_ptr().cast(),
                    ins.len(),
                    &raw mut out,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            assert_eq!(
                st,
                Status::ZMARK_OK,
                "post-panic edit failed: {}",
                err_string(&err)
            );
            assert_eq!(out.base_revision, 0);
            assert_eq!(out.new_revision, 1);
            let html1 = read_html(doc);
            assert!(html1.contains("<p>Changed paragraph.</p>"), "got {html1}");
            assert!(!html1.contains("<p>Middle paragraph.</p>"));

            unsafe { zmark_incremental_free(doc) };
        }
    }

    #[cfg(feature = "c-abi")]
    mod c_abi_report_size_tests {
        use std::ffi::{CStr, c_char};
        use std::mem::size_of;

        use super::*;
        use crate::sized::SizedStruct;
        use crate::{Status, zmark_options_create, zmark_options_free};

        /// Which entry point a test calls.
        #[derive(Clone, Copy, Debug)]
        enum Call {
            Eager,
            EagerUtf16,
            Lazy,
            LazyUtf16,
        }

        const CALLS: [Call; 4] = [Call::Eager, Call::EagerUtf16, Call::Lazy, Call::LazyUtf16];

        impl Call {
            fn name(self) -> &'static str {
                match self {
                    Call::Eager | Call::EagerUtf16 => "zmark_eager_edit_report",
                    Call::Lazy | Call::LazyUtf16 => "zmark_lazy_invalidation",
                }
            }

            fn full_size(self) -> usize {
                match self {
                    Call::Eager | Call::EagerUtf16 => size_of::<ZMarkEagerEditReport>(),
                    Call::Lazy | Call::LazyUtf16 => size_of::<ZMarkLazyInvalidation>(),
                }
            }

            fn min_size(self) -> usize {
                match self {
                    Call::Eager | Call::EagerUtf16 => ZMarkEagerEditReport::MIN_SIZE,
                    Call::Lazy | Call::LazyUtf16 => ZMarkLazyInvalidation::MIN_SIZE,
                }
            }

            /// Where the report's two revisions are.
            fn revision_offsets(self) -> (usize, usize) {
                match self {
                    Call::Eager | Call::EagerUtf16 => (
                        std::mem::offset_of!(ZMarkEagerEditReport, base_revision),
                        std::mem::offset_of!(ZMarkEagerEditReport, new_revision),
                    ),
                    Call::Lazy | Call::LazyUtf16 => (
                        std::mem::offset_of!(ZMarkLazyInvalidation, base_revision),
                        std::mem::offset_of!(ZMarkLazyInvalidation, new_revision),
                    ),
                }
            }

            /// Replaces the document's first byte with `b` through this
            /// entry point, writing the report into `out`.
            fn run(
                self,
                doc: *mut IncrementalDocHandle,
                out: *mut u8,
                err: &mut [c_char; 256],
            ) -> Status {
                let inserted = b"b";
                // SAFETY: `doc` is live and unshared, `inserted` is
                // readable, and `out` points to a buffer of 8-byte words
                // longer than either report, whose `struct_size` the test
                // set.
                unsafe {
                    match self {
                        Call::Eager => zmark_incremental_apply_edit(
                            doc,
                            0,
                            1,
                            inserted.as_ptr().cast(),
                            1,
                            out.cast(),
                            err.as_mut_ptr(),
                            err.len(),
                        ),
                        Call::EagerUtf16 => zmark_incremental_apply_edit_utf16(
                            doc,
                            0,
                            1,
                            inserted.as_ptr().cast(),
                            1,
                            out.cast(),
                            err.as_mut_ptr(),
                            err.len(),
                        ),
                        Call::Lazy => zmark_incremental_apply_edit_lazy(
                            doc,
                            0,
                            1,
                            inserted.as_ptr().cast(),
                            1,
                            out.cast(),
                            err.as_mut_ptr(),
                            err.len(),
                        ),
                        Call::LazyUtf16 => zmark_incremental_apply_edit_utf16_lazy(
                            doc,
                            0,
                            1,
                            inserted.as_ptr().cast(),
                            1,
                            out.cast(),
                            err.as_mut_ptr(),
                            err.len(),
                        ),
                    }
                }
            }
        }

        /// Words enough for either report and two more past it.
        const WORDS: usize = 32;
        /// What the host's memory holds before a call.
        const UNTOUCHED: u8 = 0xAB;

        fn new_doc() -> *mut IncrementalDocHandle {
            let opts = zmark_options_create();
            let src = b"a\n";
            let mut err = [0 as c_char; 256];
            // SAFETY: `opts` is live and `src` readable.
            let doc = unsafe {
                zmark_incremental_create(
                    opts,
                    src.as_ptr().cast(),
                    src.len(),
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
            // SAFETY: `opts` came from `zmark_options_create`.
            unsafe { zmark_options_free(opts) };
            assert!(!doc.is_null());
            doc
        }

        fn revision(doc: *mut IncrementalDocHandle) -> u64 {
            let mut rev = u64::MAX;
            let mut err = [0 as c_char; 256];
            // SAFETY: `doc` is live and `rev` writable.
            let st = unsafe {
                zmark_incremental_revision(doc, &raw mut rev, err.as_mut_ptr(), err.len())
            };
            assert_eq!(st, Status::ZMARK_OK);
            rev
        }

        /// A host's report buffer: every byte `UNTOUCHED` but the size,
        /// a `usize` at the start as on every target.
        fn host_buffer(struct_size: usize) -> [u64; WORDS] {
            let mut words = [u64::from_ne_bytes([UNTOUCHED; 8]); WORDS];
            // SAFETY: the buffer is aligned for and longer than a `usize`.
            unsafe { words.as_mut_ptr().cast::<usize>().write(struct_size) };
            words
        }

        /// The `T` at byte `at` of the host's buffer, read without a
        /// typed read of the whole report, whose padding the engine may
        /// leave unset.
        fn read<T: Copy>(words: &[u64; WORDS], at: usize) -> T {
            // SAFETY: `at..at + size_of::<T>()` is inside the buffer, and
            // the tests read only a field the engine wrote whole or bytes
            // it did not write; `read_unaligned` needs no alignment.
            unsafe {
                words
                    .as_ptr()
                    .cast::<u8>()
                    .add(at)
                    .cast::<T>()
                    .read_unaligned()
            }
        }

        /// The size and the two revisions of the report in the buffer.
        fn size_and_revisions(call: Call, words: &[u64; WORDS]) -> (usize, u64, u64) {
            let (base, new) = call.revision_offsets();
            (read(words, 0), read(words, base), read(words, new))
        }

        #[test]
        fn the_one_point_zero_reports_end_at_their_last_field() {
            // With no padding after its last 1.0 field, a 1.0 header's
            // `sizeof` is the smallest size accepted, and a field a later
            // release appends starts at that size. A release that appends
            // fields keeps these as the 1.0 sizes.
            assert_eq!(
                ZMarkEagerEditReport::MIN_SIZE,
                size_of::<ZMarkEagerEditReport>()
            );
            assert_eq!(
                ZMarkLazyInvalidation::MIN_SIZE,
                size_of::<ZMarkLazyInvalidation>()
            );
            #[cfg(target_pointer_width = "64")]
            {
                assert_eq!(ZMarkEagerEditReport::MIN_SIZE, 160);
                assert_eq!(ZMarkLazyInvalidation::MIN_SIZE, 80);
            }
        }

        #[test]
        fn a_report_without_its_size_is_refused_before_the_edit() {
            for call in CALLS {
                for size in [0, call.min_size() - 1] {
                    let doc = new_doc();
                    let mut words = host_buffer(size);
                    let mut err = [0 as c_char; 256];
                    let st = call.run(doc, words.as_mut_ptr().cast(), &mut err);
                    assert_eq!(st, Status::ZMARK_ERR_INVALID, "{call:?} with {size}");
                    // SAFETY: `set_error` NUL-terminates.
                    let message = unsafe { CStr::from_ptr(err.as_ptr()) }.to_string_lossy();
                    assert!(
                        message.contains(&format!("set it to sizeof({})", call.name())),
                        "{call:?}: {message}"
                    );
                    assert_eq!(revision(doc), 0, "{call:?} applied the edit");
                    assert_eq!(words, host_buffer(size), "{call:?} wrote the report");
                    // SAFETY: `doc` came from `zmark_incremental_create`.
                    unsafe { zmark_incremental_free(doc) };
                }
            }
        }

        #[test]
        fn an_older_report_gets_only_the_bytes_it_declared() {
            for call in CALLS {
                let doc = new_doc();
                let mut words = host_buffer(call.min_size());
                let mut err = [0 as c_char; 256];
                let st = call.run(doc, words.as_mut_ptr().cast(), &mut err);
                assert_eq!(st, Status::ZMARK_OK, "{call:?}");
                assert_eq!(
                    size_and_revisions(call, &words),
                    (call.min_size(), 0, 1),
                    "{call:?}"
                );
                for at in call.min_size()..WORDS * 8 {
                    assert_eq!(
                        read::<u8>(&words, at),
                        UNTOUCHED,
                        "{call:?} wrote byte {at}"
                    );
                }
                // SAFETY: `doc` came from `zmark_incremental_create`.
                unsafe { zmark_incremental_free(doc) };
            }
        }

        #[test]
        fn a_newer_report_gets_every_field_and_the_size_written() {
            for call in CALLS {
                let doc = new_doc();
                let declared = call.full_size() + 2 * size_of::<usize>();
                let mut words = host_buffer(declared);
                let mut err = [0 as c_char; 256];
                let st = call.run(doc, words.as_mut_ptr().cast(), &mut err);
                assert_eq!(st, Status::ZMARK_OK, "{call:?}");
                assert_eq!(
                    size_and_revisions(call, &words),
                    (call.full_size(), 0, 1),
                    "{call:?}"
                );
                for at in call.full_size()..WORDS * 8 {
                    assert_eq!(
                        read::<u8>(&words, at),
                        UNTOUCHED,
                        "{call:?} wrote byte {at}"
                    );
                }
                // SAFETY: `doc` came from `zmark_incremental_create`.
                unsafe { zmark_incremental_free(doc) };
            }
        }
    }
}
