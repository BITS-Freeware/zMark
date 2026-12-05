// swift-tools-version:5.9
import PackageDescription

// The Swift binding over the zmark C ABI. CZMark is the hand-assembled
// XCFramework the make-xcframework.sh script builds from zmark-ffi's
// static library and the generated header; it is never committed.
//
// The contract checks live in ZMarkChecks, with the Swift side of the
// cross-binding suite. Two runners share them: the ZMarkContract
// executable, which needs only the Command Line Tools, and the
// ZMarkTests XCTest suite, which also runs the WebAssembly binding in
// WKWebView and probes JavaScriptCore, on macOS and on the iOS
// simulator (decision 0062).
let package = Package(
    name: "ZMark",
    platforms: [.macOS(.v12), .iOS(.v13)],
    products: [
        .library(name: "ZMark", targets: ["ZMark"])
    ],
    targets: [
        .binaryTarget(name: "CZMark", path: "CZMark.xcframework"),
        .target(name: "ZMark", dependencies: ["CZMark"]),
        .target(name: "ZMarkChecks", dependencies: ["ZMark"]),
        .executableTarget(name: "ZMarkContract", dependencies: ["ZMarkChecks"]),
        .executableTarget(name: "ZMarkCross", dependencies: ["ZMarkChecks"]),
        .executableTarget(name: "ZMarkHostNotes", dependencies: ["ZMark"]),
        .testTarget(name: "ZMarkTests", dependencies: ["ZMarkChecks"]),
    ]
)
