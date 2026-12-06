import Foundation

/// The repository this test file sits in. The tests read the checked-in
/// WebAssembly build, the runtime-neutral suites, the conformance
/// packages and the case list from it, which works on the iOS simulator
/// too: a simulator process reads the host's file system.
enum Repository {
    static let root: URL = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()  // Tests/ZMarkTests
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // bindings/swift
        .deletingLastPathComponent()  // bindings
        .deletingLastPathComponent()  // the repository

    static func url(_ path: String) -> URL {
        root.appendingPathComponent(path)
    }

    static func text(_ path: String) throws -> String {
        try String(contentsOf: url(path), encoding: .utf8)
    }
}
