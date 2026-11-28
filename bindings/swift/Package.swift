// swift-tools-version:5.9
import PackageDescription

// The Swift binding over the zmark C ABI. CZMark is the hand-assembled
// XCFramework the make-xcframework.sh script builds from zmark-ffi's
// static library and the generated header; it is never committed.
//
// The contract suite is a plain executable (ZMarkContract), not an
// XCTest target: the Command Line Tools alone do not ship XCTest.framework,
// and the C and Node contract suites are plain executables too.
let package = Package(
    name: "ZMark",
    platforms: [.macOS(.v12), .iOS(.v13)],
    products: [
        .library(name: "ZMark", targets: ["ZMark"])
    ],
    targets: [
        .binaryTarget(name: "CZMark", path: "CZMark.xcframework"),
        .target(name: "ZMark", dependencies: ["CZMark"]),
        .executableTarget(name: "ZMarkContract", dependencies: ["ZMark"]),
        .executableTarget(name: "ZMarkCross", dependencies: ["ZMark"]),
        .executableTarget(name: "ZMarkHostNotes", dependencies: ["ZMark"]),
    ]
)
