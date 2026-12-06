#!/bin/sh
# Writes and checks the release manifest of the Swift package (decision
# 0069): Package.swift at the repository root, the file Swift Package
# Manager reads when an app adds this repository at a version tag. Its
# binary target is the CZMark.xcframework.zip attached to that version's
# GitHub release, pinned by checksum; its Swift target is the binding in
# bindings/swift/Sources/ZMark. The binding's development package,
# bindings/swift/Package.swift, builds the library from source instead.
#
#   swift-manifest.sh url CHECKSUM    write Package.swift for the
#                                     workspace version (RELEASING.md)
#   swift-manifest.sh path DIR        print the same manifest with the
#                                     binary target at a local path, for
#                                     the release workflow's test
#   swift-manifest.sh check           check that Package.swift, when
#                                     present, is what `url` writes for
#                                     the workspace version
set -eu
cd "$(dirname "$0")/.."

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
repository=https://github.com/BITS-Freeware/zMark

manifest() {
    binary=$1
    cat <<EOF
// swift-tools-version:5.9
import PackageDescription

// The ZMark Swift package at version $version. The C library comes
// prebuilt as CZMark.xcframework, attached to this version's GitHub
// release and pinned by its checksum; the Swift binding builds from
// bindings/swift/Sources/ZMark. scripts/swift-manifest.sh writes this
// file in each release's pull request (RELEASING.md): edit the script,
// not this file. The development package, bindings/swift, builds the
// library from source.
let package = Package(
    name: "ZMark",
    platforms: [.macOS(.v12), .iOS(.v13)],
    products: [
        .library(name: "ZMark", targets: ["ZMark"])
    ],
    targets: [
$binary
        .target(
            name: "ZMark",
            dependencies: ["CZMark"],
            path: "bindings/swift/Sources/ZMark"
        ),
    ]
)
EOF
}

url_target() {
    cat <<EOF
        .binaryTarget(
            name: "CZMark",
            url: "$repository/releases/download/v$version/CZMark.xcframework.zip",
            checksum: "$1"
        ),
EOF
}

case ${1:-} in
url)
    checksum=${2:?usage: swift-manifest.sh url CHECKSUM}
    printf '%s' "$checksum" | grep -Eq '^[0-9a-f]{64}$' || {
        echo "the checksum must be 64 lowercase hex digits, as swift package compute-checksum prints it" >&2
        exit 1
    }
    manifest "$(url_target "$checksum")" >Package.swift
    echo "wrote Package.swift for $version"
    ;;
path)
    dir=${2:?usage: swift-manifest.sh path DIR}
    manifest "$(printf '        .binaryTarget(name: "CZMark", path: "%s"),' "$dir")"
    ;;
check)
    if [ ! -f Package.swift ]; then
        echo 'no release manifest yet: Package.swift is written for the first 1.x release'
        exit 0
    fi
    checksum=$(sed -n 's/.*checksum: "\([0-9a-f]*\)".*/\1/p' Package.swift)
    expected=$(manifest "$(url_target "$checksum")")
    if [ "$(cat Package.swift)" != "$expected" ]; then
        echo "Package.swift is not the release manifest for $version." >&2
        echo "Write it from the release pull request's XCFramework (RELEASING.md):" >&2
        echo "  sh scripts/swift-manifest.sh url <checksum>" >&2
        exit 1
    fi
    echo "Package.swift is the release manifest for $version"
    ;;
*)
    echo 'usage: swift-manifest.sh url CHECKSUM | path DIR | check' >&2
    exit 1
    ;;
esac
