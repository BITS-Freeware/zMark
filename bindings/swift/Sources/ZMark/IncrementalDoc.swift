import CZMark

/// One exact HTML replacement slice produced by an eager incremental edit.
///
/// `oldHtmlRange` and `sourceSpan` are half-open UTF-8 byte ranges (not Swift
/// `String.Index` or UTF-16 code-unit offsets). `sourceUtf16Span` is a
/// half-open UTF-16 code-unit range. Prefer `ZMarkEagerEditReport.apply(to:)`
/// to apply splices safely to a Swift `String`.
public struct ZMarkHtmlSplice: Equatable {
    /// Exact UTF-8 byte range in `baseRevision`'s full rendered HTML.
    public let oldHtmlRange: Range<Int>
    /// Replacement HTML for `oldHtmlRange`.
    public let newHtml: String
    /// Top-level block index range in `baseRevision`.
    public let oldBlockRange: Range<Int>
    /// Top-level block index range in `newRevision`.
    public let newBlockRange: Range<Int>
    /// Source UTF-8 byte span in `newRevision`.
    public let sourceSpan: Range<Int>
    /// Source UTF-16 code-unit span in `newRevision`.
    public let sourceUtf16Span: Range<Int>

    init(
        oldHtmlRange: Range<Int>,
        newHtml: String,
        oldBlockRange: Range<Int>,
        newBlockRange: Range<Int>,
        sourceSpan: Range<Int>,
        sourceUtf16Span: Range<Int>
    ) {
        self.oldHtmlRange = oldHtmlRange
        self.newHtml = newHtml
        self.oldBlockRange = oldBlockRange
        self.newBlockRange = newBlockRange
        self.sourceSpan = sourceSpan
        self.sourceUtf16Span = sourceUtf16Span
    }

    init(_ raw: zmark_html_splice) {
        self.oldHtmlRange = raw.old_html_start..<raw.old_html_end
        self.newHtml = string(from: raw.new_html, len: raw.new_html_len)
        self.oldBlockRange = raw.old_block_start..<raw.old_block_end
        self.newBlockRange = raw.new_block_start..<raw.new_block_end
        self.sourceSpan = raw.source_start..<raw.source_end
        self.sourceUtf16Span = raw.source_utf16_start..<raw.source_utf16_end
    }
}

/// Report returned by `ZMarkIncrementalDoc.applyEdit` and `applyEditUtf16`.
public struct ZMarkEagerEditReport: Equatable {
    /// Revision whose full HTML `patches` and `footerPatch` index into.
    public let baseRevision: UInt64
    /// Revision after this edit.
    public let newRevision: UInt64
    /// Sorted, non-overlapping body HTML splices in UTF-8 byte coordinates;
    /// use `apply(to:)` or apply in reverse order after `footerPatch` (if
    /// present) on UTF-8 bytes.
    public let patches: [ZMarkHtmlSplice]
    /// Optional footnote footer replacement slice at the end of the document
    /// in UTF-8 byte coordinates.
    public let footerPatch: ZMarkHtmlSplice?
    /// Changed source UTF-8 byte spans in `newRevision`.
    public let changedSpans: [Range<Int>]
    /// Whether this edit ran the conservative full-parse / full-render path.
    public let fellBackToFull: Bool

    init(
        baseRevision: UInt64,
        newRevision: UInt64,
        patches: [ZMarkHtmlSplice],
        footerPatch: ZMarkHtmlSplice?,
        changedSpans: [Range<Int>],
        fellBackToFull: Bool
    ) {
        self.baseRevision = baseRevision
        self.newRevision = newRevision
        self.patches = patches
        self.footerPatch = footerPatch
        self.changedSpans = changedSpans
        self.fellBackToFull = fellBackToFull
    }

    init(_ raw: zmark_eager_edit_report) {
        self.baseRevision = raw.base_revision
        self.newRevision = raw.new_revision
        if raw.patches_len > 0, let ptr = raw.patches {
            self.patches = (0..<raw.patches_len).map { ZMarkHtmlSplice(ptr[$0]) }
        } else {
            self.patches = []
        }
        self.footerPatch = raw.has_footer_patch != 0 ? ZMarkHtmlSplice(raw.footer_patch) : nil
        if raw.changed_spans_len > 0, let ptr = raw.changed_spans {
            self.changedSpans = (0..<raw.changed_spans_len).map { ptr[$0].start..<ptr[$0].end }
        } else {
            self.changedSpans = []
        }
        self.fellBackToFull = raw.fell_back_to_full != 0
    }

    /// Applies `patches` and `footerPatch` to `html` (the full rendered HTML
    /// of `baseRevision`) using exact UTF-8 byte offsets and returns the
    /// updated HTML for `newRevision`.
    ///
    /// Validates every body and footer range (bounds, monotonic ordering,
    /// non-overlap, and UTF-8 character boundaries) before assembling the
    /// output in a single forward pass. Throws `ZMarkError` with
    /// `ZMARK_ERR_INVALID` if `html` does not match the report's ranges.
    public func apply(to html: String) throws -> String {
        let invalidStatus = Int32(ZMARK_ERR_INVALID.rawValue)
        let bytes = Array(html.utf8)
        let totalLen = bytes.count

        func isUTF8Boundary(_ offset: Int) -> Bool {
            offset == 0 || offset == totalLen || (bytes[offset] & 0xC0) != 0x80
        }

        func validateRange(_ range: Range<Int>, minStart: Int, label: String) throws {
            let start = range.lowerBound
            let end = range.upperBound
            guard start >= 0, start <= end, end <= totalLen else {
                throw ZMarkError(
                    status: invalidStatus,
                    message: "\(label) range \(start)..<\(end) is out of bounds for HTML byte length \(totalLen)")
            }
            guard start >= minStart else {
                throw ZMarkError(
                    status: invalidStatus,
                    message: "\(label) range \(start)..<\(end) overlaps or precedes prior end \(minStart)")
            }
            guard isUTF8Boundary(start), isUTF8Boundary(end) else {
                throw ZMarkError(
                    status: invalidStatus,
                    message: "\(label) range \(start)..<\(end) does not lie on UTF-8 character boundaries")
            }
        }

        var prevEnd = 0
        var outLen = totalLen
        for (idx, patch) in patches.enumerated() {
            let r = patch.oldHtmlRange
            try validateRange(r, minStart: prevEnd, label: "patch[\(idx)]")
            prevEnd = r.upperBound
            outLen = outLen - r.count + patch.newHtml.utf8.count
        }
        if let fp = footerPatch {
            let r = fp.oldHtmlRange
            try validateRange(r, minStart: prevEnd, label: "footerPatch")
            outLen = outLen - r.count + fp.newHtml.utf8.count
        }

        var out: [UInt8] = []
        out.reserveCapacity(outLen)
        var cursor = 0
        for patch in patches {
            let r = patch.oldHtmlRange
            if cursor < r.lowerBound {
                out.append(contentsOf: bytes[cursor..<r.lowerBound])
            }
            out.append(contentsOf: patch.newHtml.utf8)
            cursor = r.upperBound
        }
        if let fp = footerPatch {
            let r = fp.oldHtmlRange
            if cursor < r.lowerBound {
                out.append(contentsOf: bytes[cursor..<r.lowerBound])
            }
            out.append(contentsOf: fp.newHtml.utf8)
            cursor = r.upperBound
        }
        if cursor < totalLen {
            out.append(contentsOf: bytes[cursor..<totalLen])
        }

        return String(decoding: out, as: UTF8.self)
    }
}

/// Report returned by `ZMarkIncrementalDoc.applyEditLazy` and `applyEditUtf16Lazy`.
public struct ZMarkLazyInvalidation: Equatable {
    /// Revision before this edit.
    public let baseRevision: UInt64
    /// Revision after this edit.
    public let newRevision: UInt64
    /// Replaced top-level block range in `baseRevision`.
    public let oldBlockRange: Range<Int>
    /// Replacement top-level block range in `newRevision`.
    public let newBlockRange: Range<Int>
    /// Sorted, coalesced dirty block ranges in `newRevision`.
    public let dirtyBlockRanges: [Range<Int>]
    /// Whether the footnote footer is dirty and must be re-rendered.
    public let footerDirty: Bool
    /// Whether this edit ran the conservative full-parse path.
    public let fellBackToFull: Bool

    init(_ raw: zmark_lazy_invalidation) {
        self.baseRevision = raw.base_revision
        self.newRevision = raw.new_revision
        self.oldBlockRange = raw.old_block_start..<raw.old_block_end
        self.newBlockRange = raw.new_block_start..<raw.new_block_end
        if raw.dirty_block_ranges_len > 0, let ptr = raw.dirty_block_ranges {
            self.dirtyBlockRanges = (0..<raw.dirty_block_ranges_len).map { ptr[$0].start..<ptr[$0].end }
        } else {
            self.dirtyBlockRanges = []
        }
        self.footerDirty = raw.footer_dirty != 0
        self.fellBackToFull = raw.fell_back_to_full != 0
    }
}

/// An `O(1)` persistent snapshot of a `ZMarkIncrementalDoc`.
public final class ZMarkIncrementalSnapshot {
    let handle: OpaquePointer?

    init(handle: OpaquePointer?) {
        self.handle = handle
    }

    /// The revision at which this snapshot was taken.
    public func revision() throws -> UInt64 {
        var rev: UInt64 = 0
        try call { err in
            zmark_incremental_snapshot_revision(handle, &rev, err, errCapacity)
        }
        return rev
    }

    deinit { zmark_incremental_snapshot_free(handle) }
}

/// Persistent B-tree incremental Markdown document engine.
///
/// Parses lazily on init (zero eager HTML rendering) and supports UTF-8 byte
/// and UTF-16 code-unit delta edits, exact revisioned HTML splices, lazy
/// viewport rendering, and `O(1)` persistent snapshots.
public final class ZMarkIncrementalDoc {
    let handle: OpaquePointer?

    /// Parses `markdown` into an incremental document with strictly lazy HTML.
    public init(_ markdown: String, options: ZMarkOptions? = nil) throws {
        handle = try callHandle { err in
            withUTF8Pointer(markdown) { chars, count in
                zmark_incremental_create(options?.handle, chars, count, err, errCapacity)
            }
        }
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` eagerly.
    public func applyEdit(start: Int, end: Int, inserted: String) throws -> ZMarkEagerEditReport {
        guard start >= 0, end >= 0 else {
            throw ZMarkError(
                status: Int32(ZMARK_ERR_INVALID.rawValue),
                message: "edit range bounds must be non-negative")
        }
        var report = zmark_eager_edit_report()
        report.struct_size = MemoryLayout<zmark_eager_edit_report>.size
        try call { err in
            withUTF8Pointer(inserted) { chars, count in
                zmark_incremental_apply_edit(
                    handle, start, end, chars, count, &report, err, errCapacity)
            }
        }
        return ZMarkEagerEditReport(report)
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` eagerly.
    public func applyEditUtf16(
        start: Int, end: Int, inserted: String
    ) throws -> ZMarkEagerEditReport {
        guard start >= 0, end >= 0 else {
            throw ZMarkError(
                status: Int32(ZMARK_ERR_INVALID.rawValue),
                message: "edit range bounds must be non-negative")
        }
        var report = zmark_eager_edit_report()
        report.struct_size = MemoryLayout<zmark_eager_edit_report>.size
        try call { err in
            withUTF8Pointer(inserted) { chars, count in
                zmark_incremental_apply_edit_utf16(
                    handle, start, end, chars, count, &report, err, errCapacity)
            }
        }
        return ZMarkEagerEditReport(report)
    }

    /// Applies a UTF-8 byte-range delta edit `[start, end)` lazily.
    public func applyEditLazy(
        start: Int, end: Int, inserted: String
    ) throws -> ZMarkLazyInvalidation {
        guard start >= 0, end >= 0 else {
            throw ZMarkError(
                status: Int32(ZMARK_ERR_INVALID.rawValue),
                message: "edit range bounds must be non-negative")
        }
        var report = zmark_lazy_invalidation()
        report.struct_size = MemoryLayout<zmark_lazy_invalidation>.size
        try call { err in
            withUTF8Pointer(inserted) { chars, count in
                zmark_incremental_apply_edit_lazy(
                    handle, start, end, chars, count, &report, err, errCapacity)
            }
        }
        return ZMarkLazyInvalidation(report)
    }

    /// Applies a UTF-16 code-unit delta edit `[start, end)` lazily.
    public func applyEditUtf16Lazy(
        start: Int, end: Int, inserted: String
    ) throws -> ZMarkLazyInvalidation {
        guard start >= 0, end >= 0 else {
            throw ZMarkError(
                status: Int32(ZMARK_ERR_INVALID.rawValue),
                message: "edit range bounds must be non-negative")
        }
        var report = zmark_lazy_invalidation()
        report.struct_size = MemoryLayout<zmark_lazy_invalidation>.size
        try call { err in
            withUTF8Pointer(inserted) { chars, count in
                zmark_incremental_apply_edit_utf16_lazy(
                    handle, start, end, chars, count, &report, err, errCapacity)
            }
        }
        return ZMarkLazyInvalidation(report)
    }

    /// Renders only the pages intersecting top-level block range `[start, end)`
    /// on demand (lazy viewport rendering).
    public func renderBlockRange(start: Int, end: Int) throws -> String {
        guard start >= 0, end >= 0 else {
            throw ZMarkError(
                status: Int32(ZMARK_ERR_INVALID.rawValue),
                message: "block range bounds must be non-negative")
        }
        var out = zmark_string(data: nil, len: 0)
        try call { err in
            zmark_incremental_render_block_range(handle, start, end, &out, err, errCapacity)
        }
        defer { zmark_string_free(out) }
        return string(from: out)
    }

    /// Materializes and returns the full HTML of the document.
    public func html() throws -> String {
        var out = zmark_string(data: nil, len: 0)
        try call { err in
            zmark_incremental_html(handle, &out, err, errCapacity)
        }
        defer { zmark_string_free(out) }
        return string(from: out)
    }

    /// Returns all parse and footnote problems in document order.
    public func problems() throws -> [ZMarkProblem] {
        var list = zmark_problem_list(items: nil, len: 0)
        try call { err in
            zmark_incremental_problems(handle, &list, err, errCapacity)
        }
        guard list.len > 0, let items = list.items else { return [] }
        var result: [ZMarkProblem] = []
        result.reserveCapacity(list.len)
        for index in 0..<list.len {
            let p = items[index]
            result.append(ZMarkProblem(
                message: string(from: p.message, len: p.message_len),
                start: p.start,
                end: p.end))
        }
        return result
    }

    /// Returns the document's current monotonic revision number.
    public func revision() throws -> UInt64 {
        var rev: UInt64 = 0
        try call { err in
            zmark_incremental_revision(handle, &rev, err, errCapacity)
        }
        return rev
    }

    /// Takes an `O(1)` persistent snapshot of this document.
    public func snapshot() throws -> ZMarkIncrementalSnapshot {
        let snap = try callHandle { err in
            zmark_incremental_snapshot(handle, err, errCapacity)
        }
        return ZMarkIncrementalSnapshot(handle: snap)
    }

    /// Restores this document to `snapshot`, resyncing global indexes and
    /// advancing `revision()` monotonically. Throws on a foreign snapshot.
    public func restore(_ snapshot: ZMarkIncrementalSnapshot) throws {
        try call { err in
            zmark_incremental_restore(handle, snapshot.handle, err, errCapacity)
        }
    }

    deinit { zmark_incremental_free(handle) }
}

/// Alias for `ZMarkIncrementalDoc`.
public typealias IncrementalDoc = ZMarkIncrementalDoc
/// Alias for `ZMarkIncrementalSnapshot`.
public typealias IncrementalSnapshot = ZMarkIncrementalSnapshot
