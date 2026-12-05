#if canImport(WebKit)
import Foundation
import WebKit
import XCTest
import ZMarkChecks

/// Serves the browser harness to a WKWebView from the repository, on the
/// `zmark` URL scheme, with the routes `tools/browser-tests/run.mjs`
/// serves over HTTP: the checked-in glue, the runtime-neutral suites,
/// the conformance packages, the case list and the harness page.
final class RepositorySchemeHandler: NSObject, WKURLSchemeHandler {
    private static let roots: [(prefix: String, directory: String)] = [
        ("/pkg/", "crates/zmark-wasm/pkg"),
        ("/js-tests/", "crates/zmark-wasm/js-tests"),
        ("/conformance/", "conformance/behavior"),
        ("/harness/", "tools/browser-tests/page"),
    ]
    private static let types: [String: String] = [
        "html": "text/html; charset=utf-8",
        "js": "text/javascript; charset=utf-8",
        "mjs": "text/javascript; charset=utf-8",
        "wasm": "application/wasm",
        "toml": "text/plain; charset=utf-8",
        "md": "text/plain; charset=utf-8",
        "jsonl": "text/plain; charset=utf-8",
    ]

    private func file(for path: String) -> URL? {
        if path == "/cases.jsonl" {
            return Repository.url("tests/bindings/cases.jsonl")
        }
        for (prefix, directory) in Self.roots where path.hasPrefix(prefix) {
            let root = Repository.url(directory).standardizedFileURL
            let candidate = root.appendingPathComponent(String(path.dropFirst(prefix.count)))
                .standardizedFileURL
            if candidate.path.hasPrefix(root.path + "/") {
                return candidate
            }
        }
        return nil
    }

    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        guard let url = task.request.url else {
            task.didFailWithError(URLError(.badURL))
            return
        }
        guard let file = file(for: url.path), let data = try? Data(contentsOf: file) else {
            let missing = HTTPURLResponse(
                url: url, statusCode: 404, httpVersion: "HTTP/1.1", headerFields: [:])!
            task.didReceive(missing)
            task.didFinish()
            return
        }
        let type = Self.types[file.pathExtension] ?? "application/octet-stream"
        let response = HTTPURLResponse(
            url: url, statusCode: 200, httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": type, "Content-Length": String(data.count)])!
        task.didReceive(response)
        task.didReceive(data)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}
}

/// The WebAssembly binding in WebKit as an app embeds it: a WKWebView on
/// macOS and on the iOS simulator, loading the glue the way a page does
/// and running the contract suite on the page and in a module Web
/// Worker, and the cross-binding suite, whose output must equal the
/// Swift binding's byte for byte (decision 0062). WebKit's API belongs to
/// the main actor, and XCTest runs these tests on the main thread.
@MainActor
final class WebKitTests: XCTestCase {
    private let handler = RepositorySchemeHandler()

    /// Loads the harness for `suite` in `context` and waits for its
    /// outcome, as `tools/browser-tests/run.mjs` does in a browser.
    private func outcome(suite: String, context: String) throws -> [String: Any] {
        let configuration = WKWebViewConfiguration()
        configuration.setURLSchemeHandler(handler, forURLScheme: "zmark")
        let webView = WKWebView(
            frame: CGRect(x: 0, y: 0, width: 320, height: 240), configuration: configuration)
        let page = "zmark://app/harness/index.html?suite=\(suite)&context=\(context)"
        webView.load(URLRequest(url: try XCTUnwrap(URL(string: page))))
        let deadline = Date().addingTimeInterval(300)
        while Date() < deadline {
            var answer: String?
            var finished = false
            webView.evaluateJavaScript(
                "window.zmarkOutcome === undefined ? null : JSON.stringify(window.zmarkOutcome)"
            ) { value, _ in
                answer = value as? String
                finished = true
            }
            while !finished {
                RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            }
            if let answer {
                let object = try JSONSerialization.jsonObject(with: Data(answer.utf8))
                return try XCTUnwrap(object as? [String: Any])
            }
            RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        }
        XCTFail("\(suite) in the \(context) gave no outcome within five minutes")
        return [:]
    }

    private func checkContract(context: String) throws {
        let outcome = try outcome(suite: "contract", context: context)
        if let error = outcome["error"] as? String {
            XCTFail("the contract did not run in the \(context): \(error)")
            return
        }
        let result = try XCTUnwrap(outcome["result"] as? [String: Any])
        let lines = try XCTUnwrap(result["lines"] as? [String])
        let failures = try XCTUnwrap(result["failures"] as? [String])
        for line in lines where !line.hasPrefix("ok - ") {
            XCTFail("\(context): \(line)")
        }
        XCTAssertGreaterThan(lines.count, 0)
        XCTAssertEqual(failures, [], "\(failures.count) of \(lines.count) checks failed")
    }

    func testContractOnThePage() throws {
        try checkContract(context: "page")
    }

    func testContractInAModuleWorker() throws {
        try checkContract(context: "worker")
    }

    func testCrossBindingSuiteMatchesTheSwiftBinding() throws {
        let outcome = try outcome(suite: "cross", context: "worker")
        if let error = outcome["error"] as? String {
            XCTFail("the cross-binding suite did not run: \(error)")
            return
        }
        let result = try XCTUnwrap(outcome["result"] as? [String: Any])
        XCTAssertEqual(result["failures"] as? [String], [])
        let webKit = try XCTUnwrap(result["results"] as? String)

        let cases = try Repository.text("tests/bindings/cases.jsonl")
        var packages: [String: PackageTexts] = [:]
        for name in packagesNamed(cases) {
            packages[name] = PackageTexts(
                manifest: try Repository.text("conformance/behavior/\(name)/extension.toml"),
                spec: try Repository.text("conformance/behavior/\(name)/spec.md"))
        }
        let swift = try crossResults(cases: cases, packages: packages)

        let webKitLines = webKit.split(separator: "\n")
        let swiftLines = swift.split(separator: "\n")
        XCTAssertEqual(webKitLines.count, swiftLines.count, "case count")
        var differing = 0
        for (wasm, native) in zip(webKitLines, swiftLines) {
            if try parsed(wasm) == parsed(native) {
                continue
            }
            differing += 1
            if differing <= 3 {
                XCTFail("WebKit differs from Swift:\n  wasm:  \(wasm.prefix(300))\n  swift: \(native.prefix(300))")
            }
        }
        XCTAssertEqual(differing, 0, "\(differing) of \(swiftLines.count) cases differ")
        print("WebKit: \(webKitLines.count) cases in 4 formats match the Swift binding byte for byte")
    }

    /// One result line's fields: the two runners serialize JSON
    /// differently, so the lines are compared field by field.
    private func parsed(_ line: Substring) throws -> [String: String] {
        let object = try JSONSerialization.jsonObject(with: Data(line.utf8))
        let record = try XCTUnwrap(object as? [String: Any])
        return record.compactMapValues { $0 as? String }
    }
}
#endif
