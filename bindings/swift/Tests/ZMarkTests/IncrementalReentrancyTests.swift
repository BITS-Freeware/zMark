import XCTest
import ZMark

/// Verifies that reentrant calls into `ZMarkIncrementalDoc` from Swift
/// highlighters and host extension hooks fail cleanly with `ZMarkError`
/// instead of aliasing the handle, and leave the outer call and document valid.
final class IncrementalReentrancyTests: XCTestCase {
    private func probeReentrantCalls(
        on doc: ZMarkIncrementalDoc,
        snapshot: ZMarkIncrementalSnapshot
    ) -> [(String, ZMarkError?)] {
        func capture(_ name: String, _ op: () throws -> Void) -> (String, ZMarkError?) {
            do {
                try op()
                return (name, nil)
            } catch let err as ZMarkError {
                return (name, err)
            } catch {
                XCTFail("\(name) threw unexpected error type: \(error)")
                return (name, nil)
            }
        }

        return [
            capture("applyEdit") { _ = try doc.applyEdit(start: 0, end: 0, inserted: "x") },
            capture("applyEditUtf16") { _ = try doc.applyEditUtf16(start: 0, end: 0, inserted: "x") },
            capture("applyEditLazy") { _ = try doc.applyEditLazy(start: 0, end: 0, inserted: "x") },
            capture("applyEditUtf16Lazy") { _ = try doc.applyEditUtf16Lazy(start: 0, end: 0, inserted: "x") },
            capture("revision") { _ = try doc.revision() },
            capture("problems") { _ = try doc.problems() },
            capture("html") { _ = try doc.html() },
            capture("renderBlockRange") { _ = try doc.renderBlockRange(start: 0, end: 1) },
            capture("snapshot") { _ = try doc.snapshot() },
            capture("restore") { try doc.restore(snapshot) },
        ]
    }

    func testHighlighterReentrancyThrowsZMarkError() throws {
        weak var weakDoc: ZMarkIncrementalDoc?
        var snapRef: ZMarkIncrementalSnapshot?
        var armed = false
        var probes: [(String, ZMarkError?)] = []

        let options = try ZMarkOptions()
        try options.setHighlighter { code, language in
            if armed, let doc = weakDoc, let snap = snapRef {
                armed = false
                probes = self.probeReentrantCalls(on: doc, snapshot: snap)
            }
            return language == "swift" ? "<em>\(code)</em>" : nil
        }

        let doc = try ZMarkIncrementalDoc("```swift\nlet x = 1\n```\n", options: options)
        let snap = try doc.snapshot()
        weakDoc = doc
        snapRef = snap
        armed = true

        let html = try doc.html()
        XCTAssertTrue(html.contains("<em>let x = 1\n</em>"), "outer html succeeded: \(html)")
        XCTAssertEqual(probes.count, 10, "all 10 reentrant probes executed")
        for (name, error) in probes {
            let err = try XCTUnwrap(error, "reentrant \(name) must throw ZMarkError")
            XCTAssertTrue(
                err.message.contains("already in use"),
                "reentrant \(name) message should mention already in use, got: \(err.message)")
            if name == "snapshot" {
                XCTAssertNil(err.status, "snapshot() reports null-handle error via callHandle")
            } else {
                XCTAssertNotNil(err.status, "\(name) should carry C status code")
            }
        }

        // Document remains valid after reentrant probes were rejected.
        XCTAssertEqual(try doc.revision(), 0)
        let rep = try doc.applyEdit(start: 0, end: 0, inserted: "intro\n\n")
        XCTAssertEqual(rep.newRevision, 1)
        XCTAssertTrue(try doc.html().contains("<p>intro</p>"))
    }

    func testHostHookReentrancyDuringApplyEditThrowsZMarkError() throws {
        weak var weakDoc: ZMarkIncrementalDoc?
        var snapRef: ZMarkIncrementalSnapshot?
        var armed = false
        var probes: [(String, ZMarkError?)] = []

        let options = try ZMarkOptions()
        let host = ZMarkHostExtension(name: "swift-reentrant-hook", incremental: .blockLocalPass)
        host.hooks.beginRender = {
            if armed, let doc = weakDoc, let snap = snapRef {
                armed = false
                probes = self.probeReentrantCalls(on: doc, snapshot: snap)
            }
        }
        try options.enableHost(host)

        let doc = try ZMarkIncrementalDoc("hello\n\nworld\n", options: options)
        let snap = try doc.snapshot()
        weakDoc = doc
        snapRef = snap
        armed = true

        let report = try doc.applyEdit(start: 0, end: 5, inserted: "hi")
        XCTAssertEqual(report.newRevision, 1)
        XCTAssertEqual(probes.count, 10, "all 10 reentrant probes executed")
        for (name, error) in probes {
            let err = try XCTUnwrap(error, "reentrant \(name) must throw ZMarkError")
            XCTAssertTrue(
                err.message.contains("already in use"),
                "reentrant \(name) message should mention already in use, got: \(err.message)")
        }

        XCTAssertEqual(try doc.html(), "<p>hi</p>\n<p>world</p>\n")
        try doc.restore(snap)
        XCTAssertEqual(try doc.html(), "<p>hello</p>\n<p>world</p>\n")
    }
}
