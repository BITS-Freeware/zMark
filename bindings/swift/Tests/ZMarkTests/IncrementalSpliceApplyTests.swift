import XCTest
@testable import ZMark

/// Verifies `ZMarkEagerEditReport.apply(to:)` handles multi-byte UTF-8,
/// astral emoji, HTML attributes, and footnote footer patches accurately,
/// and rejects out-of-bounds, non-UTF-8-boundary, unsorted, or overlapping
/// ranges cleanly with `ZMarkError`.
final class IncrementalSpliceApplyTests: XCTestCase {
    func testApplyToNonAsciiEmojiLinkAndFootnotes() throws {
        let options = try ZMarkOptions()
        try options.enable(builtin: "gfm")
        try options.enable(builtin: "footnotes")
        try options.enable(builtin: "heading_identifiers")

        let initial =
            "Café 🎉 <a href=\"x\">link</a> and note[^1].\n\n"
            + "Second paragraph with 日本語.\n\n"
            + "[^1]: Footnote café 🎉.\n"
        let doc = try ZMarkIncrementalDoc(initial, options: options)
        var running = try doc.html()
        XCTAssertEqual(running, try renderHTML(initial, options: options))

        // Edit body after multi-byte UTF-8 + astral emoji + HTML attribute.
        let target = "Second paragraph with 日本語."
        let start = initial.utf8.distance(
            from: initial.startIndex, to: initial.range(of: target)!.lowerBound)
        let rep1 = try doc.applyEdit(
            start: start,
            end: start + target.utf8.count,
            inserted: "Updated [t](https://example.com) 🚀.")
        running = try rep1.apply(to: running)
        let after1 = initial.replacingOccurrences(of: target, with: "Updated [t](https://example.com) 🚀.")
        XCTAssertEqual(running, try doc.html())
        XCTAssertEqual(running, try renderHTML(after1, options: options))

        // Edit footnote body to trigger a footerPatch after multi-byte body HTML.
        let fnTarget = "Footnote café 🎉."
        let fnStart = after1.utf8.distance(
            from: after1.startIndex, to: after1.range(of: fnTarget)!.lowerBound)
        let rep2 = try doc.applyEdit(
            start: fnStart,
            end: fnStart + fnTarget.utf8.count,
            inserted: "Footnote updated 日本語 ✨.")
        XCTAssertNotNil(rep2.footerPatch)
        running = try rep2.apply(to: running)
        let after2 = after1.replacingOccurrences(of: fnTarget, with: "Footnote updated 日本語 ✨.")
        XCTAssertEqual(running, try doc.html())
        XCTAssertEqual(running, try renderHTML(after2, options: options))
    }

    func testApplyToRejectsOutOfBoundsAndMidUTF8Boundary() throws {
        let doc = try ZMarkIncrementalDoc("Café 🎉\n\nSecond\n")
        let html0 = try doc.html()
        let rep = try doc.applyEdit(start: "Café 🎉\n\n".utf8.count, end: "Café 🎉\n\nSecond".utf8.count, inserted: "Third")

        // Out-of-bounds: shorter HTML than baseRevision.
        XCTAssertThrowsError(try rep.apply(to: "<p>short</p>")) { error in
            guard let err = error as? ZMarkError else {
                XCTFail("expected ZMarkError, got \(error)")
                return
            }
            XCTAssertNotNil(err.status)
            XCTAssertTrue(err.message.contains("out of bounds"), err.message)
        }

        // Mid-UTF-8 character boundary: craft a string whose UTF-8 byte length
        // covers the splice range, but whose byte at `patch.oldHtmlRange.lowerBound`
        // is a UTF-8 continuation byte.
        let patchStart = try XCTUnwrap(rep.patches.first?.oldHtmlRange.lowerBound)
        let pad = patchStart % 4 == 0 ? "a" : ""
        let emojis = String(repeating: "🎉", count: (html0.utf8.count / 4) + 4)
        let misaligned = pad + emojis
        XCTAssertThrowsError(try rep.apply(to: misaligned)) { error in
            guard let err = error as? ZMarkError else {
                XCTFail("expected ZMarkError, got \(error)")
                return
            }
            XCTAssertNotNil(err.status)
            XCTAssertTrue(err.message.contains("UTF-8 character boundaries"), err.message)
        }
    }

    func testApplyToRejectsUnsortedAndOverlappingRanges() {
        func splice(_ range: Range<Int>, _ html: String) -> ZMarkHtmlSplice {
            ZMarkHtmlSplice(
                oldHtmlRange: range,
                newHtml: html,
                oldBlockRange: 0..<0,
                newBlockRange: 0..<0,
                sourceSpan: 0..<0,
                sourceUtf16Span: 0..<0)
        }

        // Unsorted patches.
        let unsorted = ZMarkEagerEditReport(
            baseRevision: 0,
            newRevision: 1,
            patches: [splice(5..<8, "a"), splice(1..<3, "b")],
            footerPatch: nil,
            changedSpans: [],
            fellBackToFull: false)
        XCTAssertThrowsError(try unsorted.apply(to: "0123456789")) { error in
            XCTAssertTrue(error is ZMarkError)
        }

        // Overlapping patches.
        let overlapping = ZMarkEagerEditReport(
            baseRevision: 0,
            newRevision: 1,
            patches: [splice(1..<5, "a"), splice(4..<8, "b")],
            footerPatch: nil,
            changedSpans: [],
            fellBackToFull: false)
        XCTAssertThrowsError(try overlapping.apply(to: "0123456789")) { error in
            XCTAssertTrue(error is ZMarkError)
        }

        // Footer overlapping last body patch.
        let footerOverlap = ZMarkEagerEditReport(
            baseRevision: 0,
            newRevision: 1,
            patches: [splice(1..<6, "a")],
            footerPatch: splice(5..<9, "f"),
            changedSpans: [],
            fellBackToFull: false)
        XCTAssertThrowsError(try footerOverlap.apply(to: "0123456789")) { error in
            XCTAssertTrue(error is ZMarkError)
        }
    }
}
