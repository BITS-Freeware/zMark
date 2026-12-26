//! Persistent B-tree [`IncrementalDoc`] Python binding.
//!
//! Uses `zmark_ffi::safe::IncrementalDoc` exclusively (zero `unsafe`,
//! fallible `try_html` / `try_render_block_range`, `catch_unwind` boundary).

use pyo3::prelude::*;
use zmark_ffi::safe::{
    EagerEditReport as SafeEagerEditReport, HtmlSplice as SafeHtmlSplice,
    IncrementalDoc as SafeIncrementalDoc, IncrementalError,
    IncrementalSnapshot as SafeIncrementalSnapshot, LazyInvalidation as SafeLazyInvalidation,
};

use crate::{Options, Problem, ZMarkError};

fn incremental_error(error: IncrementalError) -> PyErr {
    ZMarkError::new_err(error.to_string())
}

/// One exact HTML replacement slice produced by an eager incremental edit.
#[pyclass]
#[derive(Clone)]
pub(crate) struct HtmlSplice {
    old_html_range: (usize, usize),
    new_html: String,
    old_block_range: (usize, usize),
    new_block_range: (usize, usize),
    source_span: (usize, usize),
    source_utf16_span: (usize, usize),
}

impl From<&SafeHtmlSplice> for HtmlSplice {
    fn from(splice: &SafeHtmlSplice) -> Self {
        Self {
            old_html_range: (splice.old_html_range.start, splice.old_html_range.end),
            new_html: splice.new_html.to_string(),
            old_block_range: (splice.old_block_range.start, splice.old_block_range.end),
            new_block_range: (splice.new_block_range.start, splice.new_block_range.end),
            source_span: (splice.source_span.start, splice.source_span.end),
            source_utf16_span: splice.source_utf16_span,
        }
    }
}

#[pymethods]
impl HtmlSplice {
    /// Exact UTF-8 byte range `(start, end)` into `base_revision`'s UTF-8-encoded
    /// rendered HTML (`html.encode("utf-8")`), NOT Python `str` character indices.
    /// Prefer `EagerEditReport.apply_to(html)` to apply splices safely.
    #[getter]
    fn old_html_range(&self) -> (usize, usize) {
        self.old_html_range
    }

    /// Replacement HTML for `old_html_range`.
    #[getter]
    fn new_html(&self) -> &str {
        &self.new_html
    }

    /// Top-level block index range `(start, end)` in `base_revision`.
    #[getter]
    fn old_block_range(&self) -> (usize, usize) {
        self.old_block_range
    }

    /// Top-level block index range `(start, end)` in `new_revision`.
    #[getter]
    fn new_block_range(&self) -> (usize, usize) {
        self.new_block_range
    }

    /// Source UTF-8 byte span `(start, end)` into `new_revision`'s UTF-8-encoded source.
    #[getter]
    fn source_span(&self) -> (usize, usize) {
        self.source_span
    }

    /// Source UTF-16 code-unit span `(start, end)` in `new_revision`.
    #[getter]
    fn source_utf16_span(&self) -> (usize, usize) {
        self.source_utf16_span
    }

    fn __repr__(&self) -> String {
        format!(
            "HtmlSplice(old_html_range={:?}, new_html={:?}, old_block_range={:?}, new_block_range={:?})",
            self.old_html_range, self.new_html, self.old_block_range, self.new_block_range
        )
    }
}

/// Report returned by `IncrementalDoc.apply_edit` and
/// `IncrementalDoc.apply_edit_utf16`.
#[pyclass]
pub(crate) struct EagerEditReport {
    inner: SafeEagerEditReport,
    patches: Vec<HtmlSplice>,
    footer_patch: Option<HtmlSplice>,
    changed_spans: Vec<(usize, usize)>,
}

impl From<SafeEagerEditReport> for EagerEditReport {
    fn from(report: SafeEagerEditReport) -> Self {
        let patches = report.patches.iter().map(HtmlSplice::from).collect();
        let footer_patch = report.footer_patch.as_ref().map(HtmlSplice::from);
        let changed_spans = report
            .changed_spans
            .iter()
            .map(|s| (s.start, s.end))
            .collect();
        Self {
            inner: report,
            patches,
            footer_patch,
            changed_spans,
        }
    }
}

#[pymethods]
impl EagerEditReport {
    /// Revision whose full HTML `patches` and `footer_patch` index into.
    #[getter]
    fn base_revision(&self) -> u64 {
        self.inner.base_revision
    }

    /// Revision after this edit.
    #[getter]
    fn new_revision(&self) -> u64 {
        self.inner.new_revision
    }

    /// Sorted, non-overlapping body HTML splices (`old_html_range` in UTF-8
    /// bytes); apply via `apply_to(html)` or in reverse order on
    /// `html.encode("utf-8")` after `footer_patch`.
    #[getter]
    fn patches(&self) -> Vec<HtmlSplice> {
        self.patches.clone()
    }

    /// Optional footnote footer replacement slice at the end of the document.
    #[getter]
    fn footer_patch(&self) -> Option<HtmlSplice> {
        self.footer_patch.clone()
    }

    /// Changed source UTF-8 byte spans `(start, end)` in `new_revision`.
    #[getter]
    fn changed_spans(&self) -> Vec<(usize, usize)> {
        self.changed_spans.clone()
    }

    /// Whether this edit ran the conservative full-parse / full-render path.
    #[getter]
    fn fell_back_to_full(&self) -> bool {
        self.inner.fell_back_to_full
    }

    /// Validates all body and footer UTF-8 byte splice ranges against `html`
    /// and applies them in a single forward pass, returning the updated HTML.
    ///
    /// Raises `ZMarkError` if any splice range is out of bounds, lands inside
    /// a multi-byte UTF-8 character, or is unsorted/overlapping.
    fn apply_to(&self, html: &str) -> PyResult<String> {
        self.inner
            .try_apply_to(html)
            .map_err(|err| ZMarkError::new_err(err.to_string()))
    }

    fn __repr__(&self) -> String {
        format!(
            "EagerEditReport(base_revision={}, new_revision={}, patches={}, footer_patch={}, fell_back_to_full={})",
            self.inner.base_revision,
            self.inner.new_revision,
            self.patches.len(),
            self.footer_patch.is_some(),
            self.inner.fell_back_to_full
        )
    }
}

/// Report returned by `IncrementalDoc.apply_edit_lazy` and
/// `IncrementalDoc.apply_edit_utf16_lazy`.
#[pyclass]
pub(crate) struct LazyInvalidation {
    base_revision: u64,
    new_revision: u64,
    old_block_range: (usize, usize),
    new_block_range: (usize, usize),
    dirty_block_ranges: Vec<(usize, usize)>,
    footer_dirty: bool,
    fell_back_to_full: bool,
}

impl From<SafeLazyInvalidation> for LazyInvalidation {
    fn from(report: SafeLazyInvalidation) -> Self {
        Self {
            base_revision: report.base_revision,
            new_revision: report.new_revision,
            old_block_range: (report.old_block_range.start, report.old_block_range.end),
            new_block_range: (report.new_block_range.start, report.new_block_range.end),
            dirty_block_ranges: report
                .dirty_block_ranges
                .into_iter()
                .map(|r| (r.start, r.end))
                .collect(),
            footer_dirty: report.footer_dirty,
            fell_back_to_full: report.fell_back_to_full,
        }
    }
}

#[pymethods]
impl LazyInvalidation {
    /// Revision before this edit.
    #[getter]
    fn base_revision(&self) -> u64 {
        self.base_revision
    }

    /// Revision after this edit.
    #[getter]
    fn new_revision(&self) -> u64 {
        self.new_revision
    }

    /// Replaced top-level block range `(start, end)` in `base_revision`.
    #[getter]
    fn old_block_range(&self) -> (usize, usize) {
        self.old_block_range
    }

    /// Replacement top-level block range `(start, end)` in `new_revision`.
    #[getter]
    fn new_block_range(&self) -> (usize, usize) {
        self.new_block_range
    }

    /// Sorted, coalesced dirty block ranges `(start, end)` in `new_revision`.
    #[getter]
    fn dirty_block_ranges(&self) -> Vec<(usize, usize)> {
        self.dirty_block_ranges.clone()
    }

    /// Whether the footnote footer is dirty and must be re-rendered.
    #[getter]
    fn footer_dirty(&self) -> bool {
        self.footer_dirty
    }

    /// Whether this edit ran the conservative full-parse path.
    #[getter]
    fn fell_back_to_full(&self) -> bool {
        self.fell_back_to_full
    }

    fn __repr__(&self) -> String {
        format!(
            "LazyInvalidation(base_revision={}, new_revision={}, dirty_block_ranges={:?}, footer_dirty={}, fell_back_to_full={})",
            self.base_revision,
            self.new_revision,
            self.dirty_block_ranges,
            self.footer_dirty,
            self.fell_back_to_full
        )
    }
}

/// An `O(1)` persistent snapshot of an [`IncrementalDoc`].
#[pyclass]
pub(crate) struct IncrementalSnapshot {
    inner: SafeIncrementalSnapshot,
}

#[pymethods]
impl IncrementalSnapshot {
    /// The revision at which this snapshot was taken.
    fn revision(&self) -> u64 {
        self.inner.revision()
    }

    fn __repr__(&self) -> String {
        format!("IncrementalSnapshot(revision={})", self.inner.revision())
    }
}

/// Persistent B-tree incremental Markdown document engine.
///
/// Parses lazily on construction (zero eager HTML rendering) and supports
/// UTF-8 byte (`apply_edit`, `apply_edit_lazy`) and UTF-16 code-unit
/// (`apply_edit_utf16`, `apply_edit_utf16_lazy`) delta edits, exact revisioned
/// HTML splices, lazy viewport rendering (`render_block_range`), and `O(1)`
/// persistent snapshots (`snapshot`, `restore`).
#[pyclass]
pub(crate) struct IncrementalDoc {
    inner: std::sync::Mutex<SafeIncrementalDoc>,
}

impl IncrementalDoc {
    fn try_lock(&self) -> PyResult<std::sync::MutexGuard<'_, SafeIncrementalDoc>> {
        match self.inner.try_lock() {
            Ok(guard) => Ok(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                Err(pyo3::exceptions::PyRuntimeError::new_err(
                    "reentrant access to IncrementalDoc during an active callback is not permitted",
                ))
            }
        }
    }
}

#[pymethods]
impl IncrementalDoc {
    /// Parses `source` into an `IncrementalDoc` with strictly lazy HTML.
    #[new]
    #[pyo3(signature = (source, options=None))]
    fn new(source: &str, options: Option<&Options>) -> PyResult<Self> {
        let safe_opts = options.map(|o| &o.inner);
        SafeIncrementalDoc::parse(source, safe_opts)
            .map(|inner| Self {
                inner: std::sync::Mutex::new(inner),
            })
            .map_err(incremental_error)
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` eagerly.
    fn apply_edit(&self, start: usize, end: usize, inserted: &str) -> PyResult<EagerEditReport> {
        self.try_lock()?
            .apply_edit_eager(start..end, inserted)
            .map(EagerEditReport::from)
            .map_err(incremental_error)
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` eagerly.
    fn apply_edit_utf16(
        &self,
        start: usize,
        end: usize,
        inserted: &str,
    ) -> PyResult<EagerEditReport> {
        self.try_lock()?
            .apply_edit_utf16_eager(start..end, inserted)
            .map(EagerEditReport::from)
            .map_err(incremental_error)
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` lazily.
    fn apply_edit_lazy(
        &self,
        start: usize,
        end: usize,
        inserted: &str,
    ) -> PyResult<LazyInvalidation> {
        self.try_lock()?
            .apply_edit_lazy(start..end, inserted)
            .map(LazyInvalidation::from)
            .map_err(incremental_error)
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` lazily.
    fn apply_edit_utf16_lazy(
        &self,
        start: usize,
        end: usize,
        inserted: &str,
    ) -> PyResult<LazyInvalidation> {
        self.try_lock()?
            .apply_edit_utf16_lazy(start..end, inserted)
            .map(LazyInvalidation::from)
            .map_err(incremental_error)
    }

    /// Renders only the pages intersecting top-level block range
    /// `[block_start, block_end)` on demand (lazy viewport rendering).
    fn render_block_range(&self, block_start: usize, block_end: usize) -> PyResult<String> {
        self.try_lock()?
            .render_block_range(block_start..block_end)
            .map_err(incremental_error)
    }

    /// Materializes and returns the full HTML of the document.
    fn html(&self) -> PyResult<String> {
        self.try_lock()?.html().map_err(incremental_error)
    }

    /// Returns all parse and footnote problems in document order.
    fn problems(&self) -> PyResult<Vec<Problem>> {
        self.try_lock()?
            .problems()
            .map(|list| list.into_iter().map(Problem::from).collect())
            .map_err(incremental_error)
    }

    /// Returns the document's current monotonic revision number.
    fn revision(&self) -> PyResult<u64> {
        Ok(self.try_lock()?.revision())
    }

    /// Takes an `O(1)` persistent snapshot of this document.
    fn snapshot(&self) -> PyResult<IncrementalSnapshot> {
        Ok(IncrementalSnapshot {
            inner: self.try_lock()?.snapshot(),
        })
    }

    /// Restores this document to `snapshot`, resyncing global indexes and
    /// advancing `revision()` monotonically.
    fn restore(&self, snapshot: &IncrementalSnapshot) -> PyResult<()> {
        self.try_lock()?
            .restore(&snapshot.inner)
            .map_err(incremental_error)
    }
}
