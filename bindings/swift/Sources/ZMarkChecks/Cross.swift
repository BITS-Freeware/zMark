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
