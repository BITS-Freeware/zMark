// The cross-binding suite's Swift runner: renders the case list through
// the Swift binding over the C ABI and writes one JSON line per case,
// the same shape the Rust reference (`cross_reference`) and the other
// bindings' runners write. The driver (`tools/cross_binding.py`)
// requires every binding's output in every format (HTML, the JSON tree,
// mdast, CommonMark) for every case to match the reference's byte for
// byte.
//
// Usage: ZMarkCross <cases.jsonl> <results.jsonl>

import Foundation
import ZMark

let arguments = CommandLine.arguments
guard arguments.count == 3 else {
    FileHandle.standardError.write("usage: ZMarkCross <cases.jsonl> <results.jsonl>\n".data(using: .utf8)!)
    exit(2)
}
let casesURL = URL(fileURLWithPath: arguments[1])
let resultsURL = URL(fileURLWithPath: arguments[2])

guard let raw = try? String(contentsOf: casesURL, encoding: .utf8) else {
    FileHandle.standardError.write("ZMarkCross: cannot read \(arguments[1])\n".data(using: .utf8)!)
    exit(2)
}

func fail(_ message: String) -> Never {
    FileHandle.standardError.write("ZMarkCross: \(message)\n".data(using: .utf8)!)
    exit(1)
}

var output = ""
var cache: [String: ZMarkOptions] = [:]
for line in raw.split(separator: "\n", omittingEmptySubsequences: true) {
    guard let lineData = line.data(using: .utf8),
        let object = try? JSONSerialization.jsonObject(with: lineData),
        let testCase = object as? [String: Any],
        let name = testCase["name"] as? String,
        let source = testCase["source"] as? String
    else {
        fail("a case line is not a JSON object with name and source")
    }
    let names = testCase["options"] as? [String] ?? []
    let settings = testCase["settings"] as? [String: Any] ?? [:]
    let safe = settings["safe"] as? Bool ?? false
    let rawHTML = settings["raw_html"] as? String
    let maxNesting = settings["max_nesting"] as? Int
    let packages = testCase["packages"] as? [String] ?? []
    let key = names.joined(separator: "\u{0}")
        + "\u{1}\(safe)\u{1}\(rawHTML ?? "")\u{1}\(maxNesting.map(String.init) ?? "")"
        + "\u{1}" + packages.joined(separator: "\u{0}")
    let options: ZMarkOptions
    if let cached = cache[key] {
        options = cached
    } else {
        guard let fresh = try? (safe ? ZMarkOptions.safe() : ZMarkOptions()) else {
            fail("the options object could not be created")
        }
        do {
            if let rawHTML {
                let policies: [String: ZMarkRawHTML] = [
                    "allow": .allow, "escape": .escape, "omit": .omit,
                ]
                guard let policy = policies[rawHTML] else {
                    fail("case \(name): unknown raw HTML policy \(rawHTML)")
                }
                try fresh.setRawHTML(policy)
            }
            if let maxNesting {
                try fresh.setMaxNesting(maxNesting)
            }
        } catch {
            fail("case \(name): \(error)")
        }
        for name in names {
            do {
                try fresh.enable(builtin: name)
            } catch {
                fail("case \(name): \(error)")
            }
        }
        for package in packages {
            // The conformance package's two files, read from the
            // repository (the driver runs from its root) and loaded
            // from memory.
            let directory = "conformance/behavior/\(package)/"
            guard let manifest = try? String(contentsOfFile: directory + "extension.toml",
                                             encoding: .utf8),
                let spec = try? String(contentsOfFile: directory + "spec.md", encoding: .utf8)
            else {
                fail("case \(name): cannot read the package \(package)")
            }
            do {
                try fresh.enable(packageManifest: manifest, spec: spec)
            } catch {
                fail("case \(name): \(error)")
            }
        }
        cache[key] = fresh
        options = fresh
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
        fail("case \(name): \(error)")
    }
    guard let resultData = try? JSONSerialization.data(withJSONObject: record),
        let resultLine = String(data: resultData, encoding: .utf8)
    else {
        fail("case \(name): the result could not be serialized")
    }
    output += resultLine + "\n"
}

do {
    try output.write(to: resultsURL, atomically: true, encoding: .utf8)
} catch {
    FileHandle.standardError.write("ZMarkCross: cannot write \(arguments[2])\n".data(using: .utf8)!)
    exit(2)
}
