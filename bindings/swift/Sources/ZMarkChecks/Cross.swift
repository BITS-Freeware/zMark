import Foundation
import ZMark

// The cross-binding suite's Swift renderer: renders the case list
// through the Swift binding over the C ABI and returns one JSON line per
// case, the same shape the Rust reference (`cross_reference`) and the
// other bindings' runners write. The `ZMarkCross` executable writes it
// for `tools/cross_binding.py`, which requires it to match the core byte
// for byte; the WebKit tests compare the WebAssembly binding in
// WKWebView with it (decision 0062).

/// A failure rendering the case list.
public struct CrossFailure: Error, CustomStringConvertible {
    public let description: String
}

/// The conformance packages a case list names, sorted.
public func packagesNamed(_ cases: String) -> [String] {
    var names = Set<String>()
    for line in cases.split(separator: "\n", omittingEmptySubsequences: true) {
        guard let data = line.data(using: .utf8),
            let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { continue }
        for name in object["packages"] as? [String] ?? [] {
            names.insert(name)
        }
    }
    return names.sorted()
}

/// One conformance package: its manifest and spec text.
public struct PackageTexts {
    public let manifest: String
    public let spec: String

    public init(manifest: String, spec: String) {
        self.manifest = manifest
        self.spec = spec
    }
}

/// Renders every case in every format.
///
/// - Parameters:
///   - cases: The case list, one JSON object per line.
///   - packages: The packages `packagesNamed` lists, by name.
/// - Returns: One JSON line per case, each ending in a newline.
public func crossResults(cases: String, packages: [String: PackageTexts]) throws -> String {
    var output = ""
    var cache: [String: ZMarkOptions] = [:]
    for line in cases.split(separator: "\n", omittingEmptySubsequences: true) {
        guard let lineData = line.data(using: .utf8),
            let object = try? JSONSerialization.jsonObject(with: lineData),
            let testCase = object as? [String: Any],
            let name = testCase["name"] as? String,
            let source = testCase["source"] as? String
        else {
            throw CrossFailure(description: "a case line is not a JSON object with name and source")
        }
        let names = testCase["options"] as? [String] ?? []
        let settings = testCase["settings"] as? [String: Any] ?? [:]
        let safe = settings["safe"] as? Bool ?? false
        let rawHTML = settings["raw_html"] as? String
        let maxNesting = settings["max_nesting"] as? Int
        let packageNames = testCase["packages"] as? [String] ?? []
        let key = names.joined(separator: "\u{0}")
            + "\u{1}\(safe)\u{1}\(rawHTML ?? "")\u{1}\(maxNesting.map(String.init) ?? "")"
            + "\u{1}" + packageNames.joined(separator: "\u{0}")
        let options: ZMarkOptions
        if let cached = cache[key] {
            options = cached
        } else {
            do {
                let fresh = try safe ? ZMarkOptions.safe() : ZMarkOptions()
                if let rawHTML {
                    let policies: [String: ZMarkRawHTML] = [
                        "allow": .allow, "escape": .escape, "omit": .omit,
                    ]
                    guard let policy = policies[rawHTML] else {
                        throw CrossFailure(description: "unknown raw HTML policy \(rawHTML)")
                    }
                    try fresh.setRawHTML(policy)
                }
                if let maxNesting {
                    try fresh.setMaxNesting(maxNesting)
                }
                for builtin in names {
                    try fresh.enable(builtin: builtin)
                }
                for package in packageNames {
                    guard let texts = packages[package] else {
                        throw CrossFailure(description: "the package \(package) was not supplied")
                    }
                    try fresh.enable(packageManifest: texts.manifest, spec: texts.spec)
                }
                cache[key] = fresh
                options = fresh
            } catch {
                throw CrossFailure(description: "case \(name): \(error)")
            }
        }
        // Every output, from one document (decision 0060).
        var record: [String: Any] = ["name": name]
        do {
            let document = try ZMarkDocument(source, options: options)
            record["html"] = try document.html()
            record["json"] = try document.json()
            record["mdast"] = try document.mdast()
            record["commonmark"] = try document.commonMark()
        } catch {
            throw CrossFailure(description: "case \(name): \(error)")
        }
        guard let resultData = try? JSONSerialization.data(withJSONObject: record),
            let resultLine = String(data: resultData, encoding: .utf8)
        else {
            throw CrossFailure(description: "case \(name): the result could not be serialized")
        }
        output += resultLine + "\n"
    }
    return output
}

/// Replays `tests/bindings/incremental_cases.jsonl` through `ZMarkIncrementalDoc`
/// and writes one JSON line per sequence for `tools/cross_incremental.py`.
public func crossIncrementalResults(cases: String) throws -> String {
    func serSplice(_ sp: ZMarkHtmlSplice) -> [String: Any] {
        [
            "old_html_range": [sp.oldHtmlRange.lowerBound, sp.oldHtmlRange.upperBound],
            "new_html": sp.newHtml,
            "old_block_range": [sp.oldBlockRange.lowerBound, sp.oldBlockRange.upperBound],
            "new_block_range": [sp.newBlockRange.lowerBound, sp.newBlockRange.upperBound],
            "source_span": [sp.sourceSpan.lowerBound, sp.sourceSpan.upperBound],
            "source_utf16_span": [sp.sourceUtf16Span.lowerBound, sp.sourceUtf16Span.upperBound],
        ]
    }
    func serProblems(_ doc: ZMarkIncrementalDoc) throws -> [[String: Any]] {
        try doc.problems().map { p in
            ["message": p.message, "start": p.start, "end": p.end]
        }
    }

    var output = ""
    for line in cases.split(separator: "\n", omittingEmptySubsequences: true) {
        guard let lineData = line.data(using: .utf8),
            let obj = try? JSONSerialization.jsonObject(with: lineData) as? [String: Any],
            let name = obj["name"] as? String,
            let initial = obj["initial"] as? String,
            let steps = obj["steps"] as? [[String: Any]]
        else {
            throw CrossFailure(description: "invalid incremental case JSON line")
        }
        let names = obj["options"] as? [String] ?? []
        let settings = obj["settings"] as? [String: Any] ?? [:]
        let safe = settings["safe"] as? Bool ?? false
        let opts = try safe ? ZMarkOptions.safe() : ZMarkOptions()
        if let maxBytes = settings["max_input_bytes"] as? Int {
            try opts.setMaxInputBytes(maxBytes)
        }
        for builtin in names {
            try opts.enable(builtin: builtin)
        }

        let doc = try ZMarkIncrementalDoc(initial, options: opts)
        let other = try ZMarkIncrementalDoc("foreign\n", options: opts)
        let foreignSnap = try other.snapshot()
        var snaps: [String: ZMarkIncrementalSnapshot] = [:]
        var outSteps: [[String: Any]] = []

        for step in steps {
            guard let op = step["op"] as? String else {
                throw CrossFailure(description: "\(name): missing op")
            }
            let expectError = step["expect_error"] as? Bool ?? false
            switch op {
            case "html":
                outSteps.append([
                    "op": op,
                    "revision": try doc.revision(),
                    "html": try doc.html(),
                    "problems": try serProblems(doc),
                ])
            case "edit", "edit_utf16":
                guard let start = step["start"] as? Int,
                    let end = step["end"] as? Int,
                    let inserted = step["inserted"] as? String
                else {
                    throw CrossFailure(description: "\(name): bad edit args")
                }
                if expectError {
                    var rejected = false
                    do {
                        _ = op == "edit"
                            ? try doc.applyEdit(start: start, end: end, inserted: inserted)
                            : try doc.applyEditUtf16(start: start, end: end, inserted: inserted)
                    } catch {
                        rejected = true
                    }
                    outSteps.append([
                        "op": op,
                        "error_rejected": rejected,
                        "revision": try doc.revision(),
                    ])
                } else {
                    let rep = op == "edit"
                        ? try doc.applyEdit(start: start, end: end, inserted: inserted)
                        : try doc.applyEditUtf16(start: start, end: end, inserted: inserted)
                    outSteps.append([
                        "op": op,
                        "base_revision": rep.baseRevision,
                        "new_revision": rep.newRevision,
                        "patches": rep.patches.map(serSplice),
                        "footer_patch": rep.footerPatch.map(serSplice) ?? NSNull(),
                        "changed_spans": rep.changedSpans.map { [$0.lowerBound, $0.upperBound] },
                        "fell_back_to_full": rep.fellBackToFull,
                        "html": try doc.html(),
                        "problems": try serProblems(doc),
                    ])
                }
            case "edit_lazy", "edit_utf16_lazy":
                guard let start = step["start"] as? Int,
                    let end = step["end"] as? Int,
                    let inserted = step["inserted"] as? String
                else {
                    throw CrossFailure(description: "\(name): bad lazy edit args")
                }
                let rep = op == "edit_lazy"
                    ? try doc.applyEditLazy(start: start, end: end, inserted: inserted)
                    : try doc.applyEditUtf16Lazy(start: start, end: end, inserted: inserted)
                outSteps.append([
                    "op": op,
                    "base_revision": rep.baseRevision,
                    "new_revision": rep.newRevision,
                    "old_block_range": [rep.oldBlockRange.lowerBound, rep.oldBlockRange.upperBound],
                    "new_block_range": [rep.newBlockRange.lowerBound, rep.newBlockRange.upperBound],
                    "dirty_block_ranges": rep.dirtyBlockRanges.map { [$0.lowerBound, $0.upperBound] },
                    "footer_dirty": rep.footerDirty,
                    "fell_back_to_full": rep.fellBackToFull,
                ])
            case "render_block_range":
                guard let start = step["start"] as? Int, let end = step["end"] as? Int else {
                    throw CrossFailure(description: "\(name): bad range args")
                }
                outSteps.append([
                    "op": op,
                    "viewport_html": try doc.renderBlockRange(start: start, end: end),
                ])
            case "snapshot":
                guard let id = step["id"] as? String else {
                    throw CrossFailure(description: "\(name): missing snapshot id")
                }
                let snap = try doc.snapshot()
                snaps[id] = snap
                outSteps.append(["op": op, "snapshot_revision": try snap.revision()])
            case "restore":
                guard let id = step["id"] as? String, let snap = snaps[id] else {
                    throw CrossFailure(description: "\(name): missing snapshot")
                }
                try doc.restore(snap)
                outSteps.append([
                    "op": op,
                    "revision": try doc.revision(),
                    "html": try doc.html(),
                    "problems": try serProblems(doc),
                ])
            case "restore_foreign":
                var rejected = false
                do {
                    try doc.restore(foreignSnap)
                } catch {
                    rejected = true
                }
                outSteps.append([
                    "op": op,
                    "error_rejected": rejected,
                    "revision": try doc.revision(),
                ])
            default:
                throw CrossFailure(description: "\(name): unknown op \(op)")
            }
        }

        let record: [String: Any] = ["name": name, "steps": outSteps]
        let optsJson: JSONSerialization.WritingOptions = [.sortedKeys]
        guard let resultData = try? JSONSerialization.data(withJSONObject: record, options: optsJson),
            let resultLine = String(data: resultData, encoding: .utf8)
        else {
            throw CrossFailure(description: "\(name): failed to serialize")
        }
        output += resultLine + "\n"
    }
    return output
}
