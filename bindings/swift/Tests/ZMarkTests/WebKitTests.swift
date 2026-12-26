#if canImport(WebKit)
import Foundation
import WebKit
import XCTest
import ZMarkChecks

/// Serves the browser harness to a WKWebView from the repository, on the
/// `zmark` URL scheme, with the routes `tools/browser-tests/run.mjs`
/// serves over HTTP: the checked-in glue (or `ZMARK_PKG_DIR` when set),
/// the runtime-neutral suites, the conformance packages, the case list,
/// the CommonMark spec (for the opt-in timing probe), and the harness page.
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
        "txt": "text/plain; charset=utf-8",
        "jsonl": "text/plain; charset=utf-8",
    ]

    private func file(for path: String) -> URL? {
        if path == "/cases.jsonl" {
            return Repository.url("tests/bindings/cases.jsonl")
        }
        if path == "/spec/spec.txt" {
            return Repository.url("spec/spec.txt")
        }
        for (prefix, directory) in Self.roots where path.hasPrefix(prefix) {
            let root: URL
            if prefix == "/pkg/",
               let overrideDir = ProcessInfo.processInfo.environment["ZMARK_PKG_DIR"],
               !overrideDir.isEmpty
            {
                root = URL(fileURLWithPath: overrideDir).standardizedFileURL
            } else {
                root = Repository.url(directory).standardizedFileURL
            }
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
/// Worker across `./`, `./html`, and `./html-simd`, and the cross-binding
/// suite, whose output must equal the Swift binding's byte for byte
/// (decision 0062). WebKit's API belongs to the main actor, and XCTest
/// runs these tests on the main thread.
@MainActor
final class WebKitTests: XCTestCase {
    private let handler = RepositorySchemeHandler()

    /// Loads `page` in a fresh WKWebView and waits for `window.zmarkOutcome`.
    private func loadOutcome(page: String, label: String) throws -> [String: Any] {
        let configuration = WKWebViewConfiguration()
        configuration.setURLSchemeHandler(handler, forURLScheme: "zmark")
        let webView = WKWebView(
            frame: CGRect(x: 0, y: 0, width: 320, height: 240), configuration: configuration)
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
        XCTFail("\(label) gave no outcome within five minutes")
        return [:]
    }

    /// Loads the harness for `suite` in `context` on `module` and waits for its
    /// outcome, as `tools/browser-tests/run.mjs` does in a browser.
    private func outcome(suite: String, context: String, module: String = "full") throws -> [String: Any] {
        let page = "zmark://app/harness/index.html?suite=\(suite)&context=\(context)&module=\(module)"
        return try loadOutcome(page: page, label: "\(suite) (\(module)) in the \(context)")
    }

    private func checkContract(context: String, module: String) throws {
        let outcome = try outcome(suite: "contract", context: context, module: module)
        if let error = outcome["error"] as? String {
            XCTFail("the contract (\(module)) did not run in the \(context): \(error)")
            return
        }
        let result = try XCTUnwrap(outcome["result"] as? [String: Any])
        let lines = try XCTUnwrap(result["lines"] as? [String])
        let failures = try XCTUnwrap(result["failures"] as? [String])
        for line in lines where !line.hasPrefix("ok - ") {
            XCTFail("\(context) (\(module)): \(line)")
        }
        XCTAssertGreaterThan(lines.count, 0)
        XCTAssertEqual(failures, [], "\(failures.count) of \(lines.count) checks failed (\(module))")
    }

    func testContractOnThePage() throws {
        try checkContract(context: "page", module: "full")
    }

    func testContractInAModuleWorker() throws {
        try checkContract(context: "worker", module: "full")
    }

    func testHtmlContractOnThePage() throws {
        try checkContract(context: "page", module: "html")
    }

    func testHtmlContractInAModuleWorker() throws {
        try checkContract(context: "worker", module: "html")
    }

    func testHtmlSimdContractOnThePage() throws {
        try checkContract(context: "page", module: "html-simd")
    }

    func testHtmlSimdContractInAModuleWorker() throws {
        try checkContract(context: "worker", module: "html-simd")
    }

    private func swiftCrossLines() throws -> ([Substring], Set<String>) {
        let cases = try Repository.text("tests/bindings/cases.jsonl")
        var packages: [String: PackageTexts] = [:]
        var packageCaseNames: Set<String> = []
        for line in cases.split(separator: "\n") {
            if let data = line.data(using: .utf8),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let name = obj["name"] as? String,
               let pkgs = obj["packages"] as? [String],
               !pkgs.isEmpty
            {
                packageCaseNames.insert(name)
            }
        }
        for name in packagesNamed(cases) {
            packages[name] = PackageTexts(
                manifest: try Repository.text("conformance/behavior/\(name)/extension.toml"),
                spec: try Repository.text("conformance/behavior/\(name)/spec.md"))
        }
        let swift = try crossResults(cases: cases, packages: packages)
        return (swift.split(separator: "\n"), packageCaseNames)
    }

    func testCrossBindingSuiteMatchesTheSwiftBinding() throws {
        let outcome = try outcome(suite: "cross", context: "worker", module: "full")
        if let error = outcome["error"] as? String {
            XCTFail("the cross-binding suite did not run: \(error)")
            return
        }
        let result = try XCTUnwrap(outcome["result"] as? [String: Any])
        XCTAssertEqual(result["failures"] as? [String], [])
        let webKit = try XCTUnwrap(result["results"] as? String)

        let (swiftLines, _) = try swiftCrossLines()
        let webKitLines = webKit.split(separator: "\n")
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

    func testHtmlAndHtmlSimdCrossBindingMatchSwiftHtml() throws {
        let (swiftLines, packageCases) = try swiftCrossLines()
        for module in ["html", "html-simd"] {
            let outcome = try outcome(suite: "cross", context: "worker", module: module)
            if let error = outcome["error"] as? String {
                XCTFail("the cross-binding suite (\(module)) did not run: \(error)")
                return
            }
            let result = try XCTUnwrap(outcome["result"] as? [String: Any])
            XCTAssertEqual(result["failures"] as? [String], [])
            let webKit = try XCTUnwrap(result["results"] as? String)
            let webKitLines = webKit.split(separator: "\n")
            XCTAssertEqual(webKitLines.count, swiftLines.count, "\(module) case count")
            var differing = 0
            var compared = 0
            var skippedCount = 0
            for (wasm, native) in zip(webKitLines, swiftLines) {
                let got = try parsed(wasm)
                let want = try parsed(native)
                let name = want["name"] ?? ""
                XCTAssertEqual(got["name"], name)
                if let skipped = got["skipped"] {
                    XCTAssertTrue(packageCases.contains(name), "\(module): unexpected skip \(name) (\(skipped))")
                    skippedCount += 1
                    continue
                }
                XCTAssertFalse(packageCases.contains(name), "\(module): package case \(name) was not skipped")
                compared += 1
                if got["html"] != want["html"] {
                    differing += 1
                    if differing <= 3 {
                        XCTFail("WebKit (\(module)) HTML differs from Swift on \(name)")
                    }
                }
            }
            XCTAssertEqual(skippedCount, packageCases.count, "\(module): skipped package count")
            XCTAssertEqual(compared, swiftLines.count - packageCases.count, "\(module): compared case count")
            XCTAssertEqual(differing, 0, "\(module): \(differing) of \(compared) cases differ")
            print("WebKit (\(module)): \(compared) cases HTML match the Swift binding byte for byte (\(skippedCount) package cases skipped)")
        }
    }

    /// Opt-in JSC/B3 WKWebView interleaved ABBA throughput probe comparing
    /// `./html-simd` against scalar `./html` with 10/10 SHA-256 parity first.
    ///
    /// Gated behind `ZMARK_WKWEBVIEW_BENCH=1` so normal `scripts/check.sh`
    /// stays fast. Optional env vars:
    /// - `ZMARK_WKWEBVIEW_BENCH_ROUNDS` (integer >= 1, default 16)
    /// - `ZMARK_WKWEBVIEW_BENCH_OUT` (path to write JSON receipt)
    func testWkWebViewHtmlSimdBenchmark() throws {
        guard ProcessInfo.processInfo.environment["ZMARK_WKWEBVIEW_BENCH"] == "1" else {
            return
        }
        let rounds = max(
            1,
            Int(ProcessInfo.processInfo.environment["ZMARK_WKWEBVIEW_BENCH_ROUNDS"] ?? "") ?? 16
        )

        func runBench(mode: String, module: String) throws -> [String: Any] {
            let page = "zmark://app/harness/bench.html?mode=\(mode)&module=\(module)"
            let out = try loadOutcome(page: page, label: "bench \(mode) \(module)")
            if let error = out["error"] as? String {
                XCTFail("WKWebView bench \(mode) (\(module)) failed: \(error)")
                throw NSError(domain: "ZMarkBench", code: 1, userInfo: [NSLocalizedDescriptionKey: error])
            }
            return try XCTUnwrap(out["result"] as? [String: Any])
        }

        // 1. Verify 10/10 SHA-256 HTML parity before timing; abort immediately on any mismatch.
        let parityA = try runBench(mode: "parity", module: "html")
        let parityB = try runBench(mode: "parity", module: "html-simd")
        let hashesA = try XCTUnwrap(parityA["hashes"] as? [String: String])
        let hashesB = try XCTUnwrap(parityB["hashes"] as? [String: String])
        let caseNames = hashesA.keys.sorted()
        guard caseNames.count == 10 else {
            XCTFail("WKWebView bench expected 10 parity cases, got \(caseNames.count)")
            return
        }
        var parityMismatches: [String] = []
        for name in caseNames {
            if hashesB[name] != hashesA[name] {
                parityMismatches.append(name)
                XCTFail("WKWebView parity mismatch on \(name): html-simd=\(hashesB[name] ?? "nil") html=\(hashesA[name] ?? "nil")")
            }
        }
        guard parityMismatches.isEmpty else {
            return
        }

        // 2. Interleaved ABBA using a fresh isolated WKWebView per arm sample.
        var samplesA: [String: [Double]] = Dictionary(uniqueKeysWithValues: caseNames.map { ($0, []) })
        var samplesB: [String: [Double]] = Dictionary(uniqueKeysWithValues: caseNames.map { ($0, []) })
        var elapsedA: [String: [Double]] = Dictionary(uniqueKeysWithValues: caseNames.map { ($0, []) })
        var elapsedB: [String: [Double]] = Dictionary(uniqueKeysWithValues: caseNames.map { ($0, []) })
        var orderLog: [String] = []

        for r in 0..<rounds {
            let pair: [(String, Bool)] = r % 2 == 0
                ? [("html", true), ("html-simd", false)]
                : [("html-simd", false), ("html", true)]
            orderLog.append(r % 2 == 0 ? "AB" : "BA")
            for (module, isA) in pair {
                let res = try runBench(mode: "sample", module: module)
                let sample = try XCTUnwrap(res["sample"] as? [String: Double])
                let elapsed = try XCTUnwrap(res["elapsed_ms"] as? [String: Double])
                for name in caseNames {
                    if isA {
                        samplesA[name, default: []].append(try XCTUnwrap(sample[name]))
                        elapsedA[name, default: []].append(try XCTUnwrap(elapsed[name]))
                    } else {
                        samplesB[name, default: []].append(try XCTUnwrap(sample[name]))
                        elapsedB[name, default: []].append(try XCTUnwrap(elapsed[name]))
                    }
                }
            }
        }

        func qLinear(_ sorted: [Double], _ q: Double) -> Double {
            let pos = q * Double(sorted.count - 1)
            let lo = Int(floor(pos))
            let hi = min(lo + 1, sorted.count - 1)
            return sorted[lo] + (pos - Double(lo)) * (sorted[hi] - sorted[lo])
        }
        func summarize(_ values: [Double]) -> [String: Any] {
            let s = values.sorted()
            let med = qLinear(s, 0.5)
            let q1 = qLinear(s, 0.25)
            let q3 = qLinear(s, 0.75)
            let iqr = q3 - q1
            return [
                "n": s.count,
                "median": (med * 1000).rounded() / 1000,
                "q1": (q1 * 1000).rounded() / 1000,
                "q3": (q3 * 1000).rounded() / 1000,
                "iqr": (iqr * 1000).rounded() / 1000,
                "iqr_pct": ((iqr / med) * 10000).rounded() / 100,
                "min": ((s.first ?? 0) * 1000).rounded() / 1000,
                "max": ((s.last ?? 0) * 1000).rounded() / 1000,
            ]
        }

        var results: [String: Any] = [:]
        var allRatios: [Double] = []
        var gfmRatios: [Double] = []
        for name in caseNames {
            let sA = samplesA[name] ?? []
            let sB = samplesB[name] ?? []
            let stA = summarize(sA)
            let stB = summarize(sB)
            let medA = stA["median"] as? Double ?? 1.0
            let medB = stB["median"] as? Double ?? 1.0
            let ratio = medB / medA
            allRatios.append(ratio)
            if name.hasSuffix("_gfm") { gfmRatios.append(ratio) }
            let medElA = summarize(elapsedA[name] ?? [])["median"] as? Double ?? 0.0
            let medElB = summarize(elapsedB[name] ?? [])["median"] as? Double ?? 0.0
            results[name] = [
                "A": stA,
                "B": stB,
                "median_elapsed_ms_a": medElA,
                "median_elapsed_ms_b": medElB,
                "ratio_b_over_a": (ratio * 10000).rounded() / 10000,
                "rel_pct": (((ratio - 1.0) * 100) * 100).rounded() / 100,
            ]
            print(String(format: "WKWebView %-22s html=%7.2f  html-simd=%7.2f  B/A=%.3fx", (name as NSString).utf8String!, medA, medB, ratio))
        }

        let all10 = exp(allRatios.map(log).reduce(0, +) / Double(allRatios.count))
        let gfm7 = exp(gfmRatios.map(log).reduce(0, +) / Double(gfmRatios.count))
        print(String(format: "WKWebView GEOMEAN (n=%d): all10=%.4fx gfm7=%.4fx parity=10/10 PASS", rounds, all10, gfm7))

        if let outPath = ProcessInfo.processInfo.environment["ZMARK_WKWEBVIEW_BENCH_OUT"], !outPath.isEmpty {
            let report: [String: Any] = [
                "engine": "WKWebView",
                "user_agent": parityA["userAgent"] as? String ?? "",
                "pattern": "separate-webview-abba-alt",
                "order_log": orderLog.joined(separator: ","),
                "rounds": rounds,
                "parity_all_pass": true,
                "all10_geomean_b_over_a": (all10 * 10000).rounded() / 10000,
                "gfm7_geomean_b_over_a": (gfm7 * 10000).rounded() / 10000,
                "parity_hashes": hashesA,
                "results": results,
            ]
            let jsonData = try JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys])
            try jsonData.write(to: URL(fileURLWithPath: outPath))
        }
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
