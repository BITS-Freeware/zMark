//! Persistent B-tree [`IncrementalDoc`] WebAssembly binding (default full
//! `@bits-freeware/zmark` module, decision 0105).
//!
//! Compiled under `#[cfg(feature = "full")]` so `@bits-freeware/zmark` exports
//! `IncrementalDoc` and `IncrementalSnapshot` alongside `Document`, while the
//! page-load HTML modules (`./html` and `./html-simd`) contain zero bytes of
//! persistent incremental code and do not export them.
//!
//! Every numeric range parameter is validated strictly as a non-negative JS
//! safe integer (`0 <= x <= 2^53 - 1`, finite, integral, `typeof x === "number"`)
//! so NaN, Infinity, negative, fractional, non-number, or unsafe integers throw
//! a clean JS `Error` instead of silently truncating.

use js_sys::{Array, JsString, Object, Reflect};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use zmark_ffi::safe::{
    EagerEditReport, HtmlSplice, IncrementalDoc as SafeIncrementalDoc,
    IncrementalSnapshot as SafeIncrementalSnapshot, LazyInvalidation,
};

use crate::{MAX_SAFE_INT_U64, Options, Problem, checked_safe_u64};

#[wasm_bindgen(typescript_custom_section)]
const INCREMENTAL_TS_TYPES: &str = r#"
/**
 * One exact HTML replacement slice produced by an eager incremental edit.
 *
 * - `oldHtmlRange`: UTF-16 code-unit range `[start, end]` in `baseRevision`'s
 *   full JS HTML string (safe for `html.slice(0, start) + newHtml + html.slice(end)`
 *   and `applyHtmlPatches`).
 * - `oldHtmlByteRange`: UTF-8 byte range `[start, end]` in `baseRevision`'s
 *   UTF-8-encoded HTML (`Uint8Array`).
 * - `sourceSpan`: UTF-8 byte span `[start, end]` in `newRevision`'s source.
 * - `sourceUtf16Span`: UTF-16 code-unit span `[start, end]` in `newRevision`'s source.
 */
export interface HtmlSplice {
  /** UTF-16 code-unit range `[start, end]` in `baseRevision`'s JS HTML string. */
  oldHtmlRange: [number, number];
  /** UTF-8 byte range `[start, end]` in `baseRevision`'s UTF-8-encoded HTML. */
  oldHtmlByteRange: [number, number];
  /** Replacement HTML for `oldHtmlRange`. */
  newHtml: string;
  /** Top-level block index range `[start, end]` in `baseRevision`. */
  oldBlockRange: [number, number];
  /** Top-level block index range `[start, end]` in `newRevision`. */
  newBlockRange: [number, number];
  /** UTF-8 byte span `[start, end]` in `newRevision`'s source. */
  sourceSpan: [number, number];
  /** UTF-16 code-unit span `[start, end]` in `newRevision`'s source. */
  sourceUtf16Span: [number, number];
}

/**
 * Report returned by `IncrementalDoc.applyEdit` and `IncrementalDoc.applyEditUtf16`.
 */
export interface EagerEditReport {
  /** Revision whose full HTML `patches` and `footerPatch` index into. */
  baseRevision: number;
  /** Revision after this edit. */
  newRevision: number;
  /** Sorted, non-overlapping body HTML splices (`oldHtmlRange` in UTF-16 code units). */
  patches: HtmlSplice[];
  /** Optional footnote footer replacement slice at the end of the HTML, or `null`. */
  footerPatch: HtmlSplice | null;
  /** Changed UTF-8 byte spans `[start, end]` in `newRevision`'s source. */
  changedSpans: [number, number][];
  /** Whether this edit ran the conservative full-parse / full-render path. */
  fellBackToFull: boolean;
}

/**
 * Report returned by `IncrementalDoc.applyEditLazy` and `IncrementalDoc.applyEditUtf16Lazy`.
 */
export interface LazyInvalidation {
  /** Revision before this edit. */
  baseRevision: number;
  /** Revision after this edit. */
  newRevision: number;
  /** Replaced top-level block range `[start, end]` in `baseRevision`. */
  oldBlockRange: [number, number];
  /** Replacement top-level block range `[start, end]` in `newRevision`. */
  newBlockRange: [number, number];
  /** Sorted, coalesced dirty top-level block ranges `[start, end]` in `newRevision`. */
  dirtyBlockRanges: [number, number][];
  /** Whether the footnote footer is dirty and must be re-rendered. */
  footerDirty: boolean;
  /** Whether this edit ran the conservative full-parse path. */
  fellBackToFull: boolean;
}
"#;

#[inline(never)]
fn checked_safe_index(value: &JsValue, name: &str) -> Result<usize, JsError> {
    let u = checked_safe_u64(value, name)?;
    usize::try_from(u).map_err(|_| JsError::new(&format!("{name} exceeds addressable range")))
}

#[inline(never)]
fn checked_u64_to_js_number(value: u64) -> Result<f64, JsError> {
    if value > MAX_SAFE_INT_U64 {
        return Err(JsError::new(
            "revision exceeds Number.MAX_SAFE_INTEGER (2^53 - 1)",
        ));
    }
    #[allow(clippy::cast_precision_loss)]
    Ok(value as f64)
}

#[inline(never)]
fn set_prop(obj: &Object, key: &str, value: &JsValue) {
    let _ = Reflect::set(obj, &JsValue::from_str(key), value);
}

#[inline]
fn usize_to_js(value: usize) -> JsValue {
    #[allow(clippy::cast_precision_loss)]
    JsValue::from_f64(value as f64)
}

#[inline]
fn pair_array(start: usize, end: usize) -> Array {
    Array::of2(&usize_to_js(start), &usize_to_js(end))
}

#[inline(never)]
fn splice_to_js(splice: &HtmlSplice) -> Object {
    let obj = Object::new();
    set_prop(
        &obj,
        "oldHtmlRange",
        &pair_array(
            splice.old_html_utf16_range.start,
            splice.old_html_utf16_range.end,
        )
        .into(),
    );
    set_prop(
        &obj,
        "oldHtmlByteRange",
        &pair_array(splice.old_html_range.start, splice.old_html_range.end).into(),
    );
    set_prop(&obj, "newHtml", &JsValue::from_str(&splice.new_html));
    set_prop(
        &obj,
        "oldBlockRange",
        &pair_array(splice.old_block_range.start, splice.old_block_range.end).into(),
    );
    set_prop(
        &obj,
        "newBlockRange",
        &pair_array(splice.new_block_range.start, splice.new_block_range.end).into(),
    );
    set_prop(
        &obj,
        "sourceSpan",
        &pair_array(splice.source_span.start, splice.source_span.end).into(),
    );
    set_prop(
        &obj,
        "sourceUtf16Span",
        &pair_array(splice.source_utf16_span.0, splice.source_utf16_span.1).into(),
    );
    obj
}

#[inline]
fn splits_surrogate_pair(html: &JsString, len: u32, idx: u32) -> bool {
    if idx == 0 || idx >= len {
        return false;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let prev = html.char_code_at(idx - 1) as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let next = html.char_code_at(idx) as u32;
    (0xD800..=0xDBFF).contains(&prev) && (0xDC00..=0xDFFF).contains(&next)
}

#[inline(never)]
fn parse_validated_splice(
    splice_val: &JsValue,
    html: &JsString,
    html_len: u32,
    prev_end: &mut u32,
    label: &str,
) -> Result<(u32, u32, JsString), JsError> {
    if !splice_val.is_object() || splice_val.is_null() || Array::is_array(splice_val) {
        return Err(JsError::new(&format!("{label} must be an object")));
    }
    let range_val = Reflect::get(splice_val, &JsValue::from_str("oldHtmlRange"))
        .map_err(|_| JsError::new(&format!("failed to read {label}.oldHtmlRange")))?;
    if !Array::is_array(&range_val) {
        return Err(JsError::new(&format!(
            "{label}.oldHtmlRange must be a [start, end] array"
        )));
    }
    let range_arr = range_val.unchecked_into::<Array>();
    if range_arr.length() != 2 {
        return Err(JsError::new(&format!(
            "{label}.oldHtmlRange must have length 2"
        )));
    }
    let start_u64 = checked_safe_u64(&range_arr.get(0), &format!("{label}.oldHtmlRange[0]"))?;
    let end_u64 = checked_safe_u64(&range_arr.get(1), &format!("{label}.oldHtmlRange[1]"))?;
    let len_u64 = u64::from(html_len);
    if start_u64 > end_u64 || end_u64 > len_u64 {
        return Err(JsError::new(&format!(
            "{label}.oldHtmlRange [{start_u64}, {end_u64}) is out of bounds for html length {html_len}"
        )));
    }
    #[allow(clippy::cast_possible_truncation)]
    let start = start_u64 as u32;
    #[allow(clippy::cast_possible_truncation)]
    let end = end_u64 as u32;
    if start < *prev_end {
        return Err(JsError::new(&format!(
            "{label}.oldHtmlRange [{start}, {end}) is unsorted or overlaps previous splice end {}",
            *prev_end
        )));
    }
    if splits_surrogate_pair(html, html_len, start) {
        return Err(JsError::new(&format!(
            "{label}.oldHtmlRange start {start} splits a UTF-16 surrogate pair"
        )));
    }
    if splits_surrogate_pair(html, html_len, end) {
        return Err(JsError::new(&format!(
            "{label}.oldHtmlRange end {end} splits a UTF-16 surrogate pair"
        )));
    }
    let new_html_val = Reflect::get(splice_val, &JsValue::from_str("newHtml"))
        .map_err(|_| JsError::new(&format!("failed to read {label}.newHtml")))?;
    if !new_html_val.is_string() {
        return Err(JsError::new(&format!("{label}.newHtml must be a string")));
    }
    let new_html = new_html_val.unchecked_into::<JsString>();
    *prev_end = end;
    Ok((start, end, new_html))
}

/// Validates and applies an [`EagerEditReport`]'s UTF-16 `patches` and
/// optional `footerPatch` to `html` directly in JavaScript UTF-16 space
/// without copying or UTF-8-encoding `html` through WebAssembly linear memory.
///
/// Validates all splice bounds, non-negative safe integers, sorted non-overlapping
/// order, UTF-16 surrogate-pair boundaries, and strict string types before
/// assembling the output in a single forward pass.
///
/// # Errors
/// Throws a JS `Error` if `html` is not a string, `report` is malformed, any
/// `oldHtmlRange` is out of bounds, unsorted, overlapping, or splits a UTF-16
/// surrogate pair, or any `newHtml` is not a string.
#[wasm_bindgen(js_name = applyHtmlPatches)]
pub fn apply_html_patches(
    #[wasm_bindgen(unchecked_param_type = "string")] html: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "EagerEditReport")] report: &JsValue,
) -> Result<JsString, JsError> {
    if !html.is_string() {
        return Err(JsError::new("html must be a string"));
    }
    if !report.is_object() || report.is_null() || Array::is_array(report) {
        return Err(JsError::new("report must be an object"));
    }
    let html = html.unchecked_ref::<JsString>();
    let html_len = html.length();

    let patches_val = Reflect::get(report, &JsValue::from_str("patches"))
        .map_err(|_| JsError::new("failed to read report.patches"))?;
    if !Array::is_array(&patches_val) {
        return Err(JsError::new("report.patches must be an array"));
    }
    let patches_arr = patches_val.unchecked_into::<Array>();
    let patch_count = patches_arr.length();

    let footer_val = Reflect::get(report, &JsValue::from_str("footerPatch"))
        .map_err(|_| JsError::new("failed to read report.footerPatch"))?;
    let has_footer = !footer_val.is_null() && !footer_val.is_undefined();

    let mut validated: Vec<(u32, u32, JsString)> =
        Vec::with_capacity(patch_count as usize + usize::from(has_footer));
    let mut prev_end = 0u32;

    for idx in 0..patch_count {
        let item = patches_arr.get(idx);
        let label = format!("report.patches[{idx}]");
        validated.push(parse_validated_splice(
            &item,
            html,
            html_len,
            &mut prev_end,
            &label,
        )?);
    }
    if has_footer {
        validated.push(parse_validated_splice(
            &footer_val,
            html,
            html_len,
            &mut prev_end,
            "report.footerPatch",
        )?);
    }

    if validated.is_empty() {
        return Ok(html.clone());
    }

    let parts = Array::new();
    let mut cursor = 0u32;
    for (start, end, new_html) in validated {
        if cursor < start {
            parts.push(&html.slice(cursor, start));
        }
        if new_html.length() > 0 {
            parts.push(&new_html);
        }
        cursor = end;
    }
    if cursor < html_len {
        parts.push(&html.slice(cursor, html_len));
    }
    Ok(parts.join(""))
}

#[inline(never)]
fn eager_report_to_js(report: &EagerEditReport) -> Result<JsValue, JsError> {
    let obj = Object::new();
    set_prop(
        &obj,
        "baseRevision",
        &JsValue::from_f64(checked_u64_to_js_number(report.base_revision)?),
    );
    set_prop(
        &obj,
        "newRevision",
        &JsValue::from_f64(checked_u64_to_js_number(report.new_revision)?),
    );
    let patches = Array::new_with_length(
        u32::try_from(report.patches.len()).map_err(|_| JsError::new("too many patches"))?,
    );
    for (idx, splice) in report.patches.iter().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        patches.set(idx as u32, splice_to_js(splice).into());
    }
    set_prop(&obj, "patches", &patches.into());
    let footer = match &report.footer_patch {
        Some(fp) => splice_to_js(fp).into(),
        None => JsValue::NULL,
    };
    set_prop(&obj, "footerPatch", &footer);
    let spans = Array::new_with_length(
        u32::try_from(report.changed_spans.len())
            .map_err(|_| JsError::new("too many changed spans"))?,
    );
    for (idx, span) in report.changed_spans.iter().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        spans.set(idx as u32, pair_array(span.start, span.end).into());
    }
    set_prop(&obj, "changedSpans", &spans.into());
    set_prop(
        &obj,
        "fellBackToFull",
        &JsValue::from_bool(report.fell_back_to_full),
    );
    Ok(obj.into())
}

#[inline(never)]
fn lazy_report_to_js(report: &LazyInvalidation) -> Result<JsValue, JsError> {
    let obj = Object::new();
    set_prop(
        &obj,
        "baseRevision",
        &JsValue::from_f64(checked_u64_to_js_number(report.base_revision)?),
    );
    set_prop(
        &obj,
        "newRevision",
        &JsValue::from_f64(checked_u64_to_js_number(report.new_revision)?),
    );
    set_prop(
        &obj,
        "oldBlockRange",
        &pair_array(report.old_block_range.start, report.old_block_range.end).into(),
    );
    set_prop(
        &obj,
        "newBlockRange",
        &pair_array(report.new_block_range.start, report.new_block_range.end).into(),
    );
    let dirty = Array::new_with_length(
        u32::try_from(report.dirty_block_ranges.len())
            .map_err(|_| JsError::new("too many dirty block ranges"))?,
    );
    for (idx, r) in report.dirty_block_ranges.iter().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        dirty.set(idx as u32, pair_array(r.start, r.end).into());
    }
    set_prop(&obj, "dirtyBlockRanges", &dirty.into());
    set_prop(
        &obj,
        "footerDirty",
        &JsValue::from_bool(report.footer_dirty),
    );
    set_prop(
        &obj,
        "fellBackToFull",
        &JsValue::from_bool(report.fell_back_to_full),
    );
    Ok(obj.into())
}

/// An `O(1)` persistent snapshot of an [`IncrementalDoc`].
///
/// Restoring via `IncrementalDoc.restore(snapshot)` resyncs global indexes
/// and advances the document's revision monotonically. Snapshots belong to the
/// document lineage that created them; restoring into another document throws.
#[wasm_bindgen]
pub struct IncrementalSnapshot {
    inner: SafeIncrementalSnapshot,
}

#[wasm_bindgen]
impl IncrementalSnapshot {
    /// The revision at which this snapshot was taken.
    ///
    /// # Errors
    /// Throws if the revision exceeds `Number.MAX_SAFE_INTEGER`.
    pub fn revision(&self) -> Result<f64, JsError> {
        checked_u64_to_js_number(self.inner.revision())
    }
}

/// Persistent B-tree incremental Markdown document engine
/// (full `@bits-freeware/zmark` module).
///
/// Parses lazily on construction (zero eager HTML rendering) and supports
/// UTF-8 byte (`applyEdit`, `applyEditLazy`) and UTF-16 code-unit
/// (`applyEditUtf16`, `applyEditUtf16Lazy`) delta edits, exact revisioned HTML
/// splices, lazy viewport rendering (`renderBlockRange`), and `O(1)`
/// persistent snapshots (`snapshot`, `restore`).
#[wasm_bindgen]
pub struct IncrementalDoc {
    inner: SafeIncrementalDoc,
}

#[wasm_bindgen]
impl IncrementalDoc {
    /// Parses `source` as plain CommonMark into an `IncrementalDoc` with
    /// strictly lazy HTML. Use `IncrementalDoc.parseWith(source, options)` to
    /// parse with extensions or options.
    ///
    /// # Errors
    /// Throws if `source` exceeds the engine's input limit.
    #[wasm_bindgen(constructor)]
    pub fn new(source: &str) -> Result<IncrementalDoc, JsError> {
        SafeIncrementalDoc::parse(source, None)
            .map(|inner| IncrementalDoc { inner })
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Parses `source` with `options` into an `IncrementalDoc` with strictly
    /// lazy HTML. The options object may be reused or freed afterwards.
    ///
    /// # Errors
    /// Throws if `source` exceeds the configured `maxInputBytes` limit.
    #[wasm_bindgen(js_name = parseWith)]
    pub fn parse_with(source: &str, options: &Options) -> Result<IncrementalDoc, JsError> {
        SafeIncrementalDoc::parse(source, Some(&options.inner))
            .map(|inner| IncrementalDoc { inner })
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` eagerly and returns
    /// an `EagerEditReport` object (`baseRevision`, `newRevision`, `patches`,
    /// `footerPatch`, `changedSpans`, `fellBackToFull`).
    ///
    /// `start` and `end` are UTF-8 byte offsets validated as non-negative JS
    /// safe integers (`0 <= x <= 2^53 - 1`). For JavaScript string indices, use
    /// `applyEditUtf16`.
    ///
    /// # Errors
    /// Throws and leaves the document unchanged on invalid/non-safe-integer
    /// range, non-UTF-8 boundary, input limit overflow, or HTML length overflow.
    #[wasm_bindgen(js_name = applyEdit, unchecked_return_type = "EagerEditReport")]
    pub fn apply_edit(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] start: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] end: &JsValue,
        inserted: &str,
    ) -> Result<JsValue, JsError> {
        let start = checked_safe_index(start, "start")?;
        let end = checked_safe_index(end, "end")?;
        let report = self
            .inner
            .apply_edit_eager(start..end, inserted)
            .map_err(|error| JsError::new(&error.to_string()))?;
        eager_report_to_js(&report)
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` eagerly and returns
    /// an `EagerEditReport` object (`baseRevision`, `newRevision`, `patches`,
    /// `footerPatch`, `changedSpans`, `fellBackToFull`).
    ///
    /// `start` and `end` are JS string UTF-16 code-unit offsets validated as
    /// non-negative safe integers (`0 <= x <= 2^53 - 1`).
    ///
    /// # Errors
    /// Throws and leaves the document unchanged on invalid/non-safe-integer
    /// range, surrogate-pair split, input limit overflow, or HTML length overflow.
    #[wasm_bindgen(js_name = applyEditUtf16, unchecked_return_type = "EagerEditReport")]
    pub fn apply_edit_utf16(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] start: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] end: &JsValue,
        inserted: &str,
    ) -> Result<JsValue, JsError> {
        let start = checked_safe_index(start, "start")?;
        let end = checked_safe_index(end, "end")?;
        let report = self
            .inner
            .apply_edit_utf16_eager(start..end, inserted)
            .map_err(|error| JsError::new(&error.to_string()))?;
        eager_report_to_js(&report)
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` lazily (no HTML
    /// rendering) and returns a `LazyInvalidation` object (`baseRevision`,
    /// `newRevision`, `oldBlockRange`, `newBlockRange`, `dirtyBlockRanges`,
    /// `footerDirty`, `fellBackToFull`).
    ///
    /// # Errors
    /// Throws and leaves the document unchanged on invalid/non-safe-integer
    /// range, non-UTF-8 boundary, or input limit overflow.
    #[wasm_bindgen(js_name = applyEditLazy, unchecked_return_type = "LazyInvalidation")]
    pub fn apply_edit_lazy(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] start: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] end: &JsValue,
        inserted: &str,
    ) -> Result<JsValue, JsError> {
        let start = checked_safe_index(start, "start")?;
        let end = checked_safe_index(end, "end")?;
        let report = self
            .inner
            .apply_edit_lazy(start..end, inserted)
            .map_err(|error| JsError::new(&error.to_string()))?;
        lazy_report_to_js(&report)
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` lazily (no HTML
    /// rendering) and returns a `LazyInvalidation` object.
    ///
    /// # Errors
    /// Throws and leaves the document unchanged on invalid/non-safe-integer
    /// range, surrogate-pair split, or input limit overflow.
    #[wasm_bindgen(js_name = applyEditUtf16Lazy, unchecked_return_type = "LazyInvalidation")]
    pub fn apply_edit_utf16_lazy(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] start: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] end: &JsValue,
        inserted: &str,
    ) -> Result<JsValue, JsError> {
        let start = checked_safe_index(start, "start")?;
        let end = checked_safe_index(end, "end")?;
        let report = self
            .inner
            .apply_edit_utf16_lazy(start..end, inserted)
            .map_err(|error| JsError::new(&error.to_string()))?;
        lazy_report_to_js(&report)
    }

    /// Renders only the pages intersecting top-level block range
    /// `[blockStart, blockEnd)` on demand (lazy viewport rendering).
    ///
    /// # Errors
    /// Throws on invalid/non-safe-integer range or HTML length overflow.
    #[wasm_bindgen(js_name = renderBlockRange)]
    pub fn render_block_range(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] block_start: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] block_end: &JsValue,
    ) -> Result<String, JsError> {
        let start = checked_safe_index(block_start, "blockStart")?;
        let end = checked_safe_index(block_end, "blockEnd")?;
        self.inner
            .render_block_range(start..end)
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Materializes and returns the full rendered HTML of the document.
    ///
    /// # Errors
    /// Throws on HTML length overflow or an engine error.
    pub fn html(&mut self) -> Result<String, JsError> {
        self.inner
            .html()
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Returns all parse and footnote problems in document order.
    ///
    /// # Errors
    /// Throws only on an engine panic.
    pub fn problems(&self) -> Result<Vec<Problem>, JsError> {
        self.inner
            .problems()
            .map(|list| {
                list.into_iter()
                    .map(|p| Problem {
                        message: p.message,
                        start: p.start,
                        end: p.end,
                    })
                    .collect()
            })
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Returns the document's current monotonic revision number.
    ///
    /// # Errors
    /// Throws if the revision exceeds `Number.MAX_SAFE_INTEGER`.
    pub fn revision(&self) -> Result<f64, JsError> {
        checked_u64_to_js_number(self.inner.revision())
    }

    /// Takes an `O(1)` persistent snapshot of this document.
    #[must_use]
    pub fn snapshot(&self) -> IncrementalSnapshot {
        IncrementalSnapshot {
            inner: self.inner.snapshot(),
        }
    }

    /// Restores this document to `snapshot`, resyncing global indexes and
    /// advancing `revision()` monotonically.
    ///
    /// # Errors
    /// Throws without mutating the document if `snapshot` belongs to a
    /// different document lineage.
    pub fn restore(&mut self, snapshot: &IncrementalSnapshot) -> Result<(), JsError> {
        self.inner
            .restore(&snapshot.inner)
            .map_err(|error| JsError::new(&error.to_string()))
    }
}
