// The cross-binding suite's Swift runner: renders the case list through
// the Swift binding (`ZMarkChecks.crossResults`) and writes one JSON line
// per case for the driver (`tools/cross_binding.py`), which requires
// every output in every format to match the core's byte for byte.
//
// Usage: ZMarkCross <cases.jsonl> <results.jsonl>
//
// Conformance packages are read from the repository; the driver runs
// from its root.

import Foundation
import ZMarkChecks

func fail(_ message: String, status: Int32) -> Never {
    FileHandle.standardError.write("ZMarkCross: \(message)\n".data(using: .utf8)!)
    exit(status)
}

let arguments = CommandLine.arguments
if arguments.count == 4 && arguments[1] == "--incremental" {
    guard let cases = try? String(contentsOfFile: arguments[2], encoding: .utf8) else {
        fail("cannot read \(arguments[2])", status: 2)
    }
    do {
        let results = try crossIncrementalResults(cases: cases)
        try results.write(toFile: arguments[3], atomically: true, encoding: .utf8)
    } catch {
        fail("\(error)", status: 1)
    }
    exit(0)
}
guard arguments.count == 3 else {
    fail("usage: ZMarkCross [--incremental] <cases.jsonl> <results.jsonl>", status: 2)
}
guard let cases = try? String(contentsOfFile: arguments[1], encoding: .utf8) else {
    fail("cannot read \(arguments[1])", status: 2)
}
var packages: [String: PackageTexts] = [:]
for name in packagesNamed(cases) {
    let directory = "conformance/behavior/\(name)/"
    guard let manifest = try? String(contentsOfFile: directory + "extension.toml", encoding: .utf8),
        let spec = try? String(contentsOfFile: directory + "spec.md", encoding: .utf8)
    else {
        fail("cannot read the package \(name)", status: 1)
    }
    packages[name] = PackageTexts(manifest: manifest, spec: spec)
}
do {
    let results = try crossResults(cases: cases, packages: packages)
    try results.write(toFile: arguments[2], atomically: true, encoding: .utf8)
} catch {
    fail("\(error)", status: 1)
}
