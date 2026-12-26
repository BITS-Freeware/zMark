#!/bin/sh
# Builds the Swift package's binary release (decision 0069) on macOS:
# CZMark.xcframework with a universal macOS slice (arm64 and x86_64),
# the iOS device slice and the universal iOS simulator slice, zipped as
# Swift Package Manager downloads it, with the checksum the release
# manifest pins.
#
#   swift-xcframework.sh OUT_DIR
#
# writes OUT_DIR/CZMark.xcframework.zip and OUT_DIR/checksum.txt. It
# then lays out a package the way the release manifest does, with the
# binary target unpacked from the zip, and builds and runs an app that
# depends on it, for Apple silicon and for Intel, so the archive is
# proven before a release attaches it. The app for the machine it is on
# also runs.
set -eu
cd "$(dirname "$0")/.."
root=$(pwd)

out=${1:?usage: swift-xcframework.sh OUT_DIR}
[ "$(uname -s)" = Darwin ] || {
    echo 'the XCFramework is built on macOS: it needs lipo, ditto and swift' >&2
    exit 1
}

sh bindings/swift/make-xcframework.sh aarch64-apple-darwin x86_64-apple-darwin \
    aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios

mkdir -p "$out"
out=$(cd "$out" && pwd)
zip="$out/CZMark.xcframework.zip"
rm -f "$zip"
# ditto is how Apple's tools zip a framework: it keeps the bundle's
# structure and leaves out the resource forks other zips add.
(cd bindings/swift && ditto -c -k --sequesterRsrc --keepParent CZMark.xcframework "$zip")
checksum=$(swift package compute-checksum "$zip")
printf '%s\n' "$checksum" >"$out/checksum.txt"
echo "built $zip, checksum $checksum"

# The test: the release manifest's layout with a local binary target,
# and an app that adds the package and renders through it.
work=$(mktemp -d "${TMPDIR:-/tmp}/zmark-swift-XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/zmark/bindings/swift/Sources" "$work/app/Sources/App"
cp -R bindings/swift/Sources/ZMark "$work/zmark/bindings/swift/Sources/"
# The development package sits inside the release one in the
# repository, so it does in the test too.
cp bindings/swift/Package.swift "$work/zmark/bindings/swift/"
(cd "$work/zmark" && ditto -x -k "$zip" .)
cmp -s "$work/zmark/CZMark.xcframework/LICENSE-UNICODE" \
    "$root/tools/data/UNICODE-LICENSE-V3.txt" || {
    echo "$zip is missing CZMark.xcframework/LICENSE-UNICODE matching tools/data/UNICODE-LICENSE-V3.txt" >&2
    exit 1
}
sh scripts/swift-manifest.sh path CZMark.xcframework >"$work/zmark/Package.swift"
cat >"$work/app/Package.swift" <<'EOF'
// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "App",
    platforms: [.macOS(.v12)],
    dependencies: [.package(path: "../zmark")],
    targets: [
        .executableTarget(name: "App", dependencies: [.product(name: "ZMark", package: "zmark")])
    ]
)
EOF
cat >"$work/app/Sources/App/main.swift" <<'EOF'
import ZMark

let html = try renderHTML("*hi*")
guard html == "<p><em>hi</em></p>\n" else {
    fatalError("unexpected output: \(html)")
}
print("zmark \(zmarkVersion()) renders through the release package")
EOF
(
    cd "$work/app"
    for arch in arm64 x86_64; do
        echo "building the app for $arch"
        swift build --configuration release --arch "$arch"
    done
    echo 'running the app'
    swift run --configuration release App
)
cd "$root"
