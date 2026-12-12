#!/bin/sh
# The checks CI runs (see .github/workflows/ci.yml). Run this before every
# push; CI runs the same script, so local and CI can never drift apart.
set -eu
cd "$(dirname "$0")/.."

# Prefer python3, fall back to python (Windows names it the latter).
# The ABI and format checks and the Python binding gate need it.
if [ -z "${PYTHON:-}" ]; then
    if command -v python3 >/dev/null 2>&1; then
        PYTHON=python3
    elif command -v python >/dev/null 2>&1; then
        PYTHON=python
    else
        echo 'python not found; check.sh needs Python 3.9 or newer' >&2
        exit 1
    fi
fi

echo '== no merge conflict markers =='
# A merge once left its markers in CHANGELOG.md, and nothing noticed:
# Markdown renders them as text. The opening and closing markers fail
# the run in any tracked file; the `=======` between them is also a
# setext heading underline, which test inputs use.
if git grep -n -I -E '^(<<<<<<<|>>>>>>>)( |$)'; then
    echo 'merge conflict markers found' >&2
    exit 1
fi

echo '== cargo fmt =='
cargo fmt --all --check

echo '== cargo clippy =='
cargo clippy --workspace --all-targets --all-features -- -D warnings

echo '== cargo test =='
cargo test --workspace --all-features

echo '== C header is current =='
command -v cbindgen >/dev/null 2>&1 || {
    echo 'cbindgen not found; install it with: cargo install --locked cbindgen@0.29.0' >&2
    exit 1
}
header_tmp=$(mktemp "${TMPDIR:-/tmp}/zmark-header-XXXXXX.h")
trap 'rm -f "$header_tmp"' EXIT
cbindgen --config crates/zmark-ffi/cbindgen.toml --crate zmark-ffi \
    --output "$header_tmp" >/dev/null 2>&1
cmp crates/zmark-ffi/include/zmark.h "$header_tmp" || {
    echo 'crates/zmark-ffi/include/zmark.h is stale; regenerate it with:' >&2
    echo '  cbindgen --config crates/zmark-ffi/cbindgen.toml --crate zmark-ffi --output crates/zmark-ffi/include/zmark.h' >&2
    exit 1
}

echo '== stability promises =='
# The 1.0 freezes (decision 0069): the C header may only add to the
# frozen ABI, and the files that define the tree format, the extension
# world and the conformance kit never change. The checkers' own tests
# run first.
"$PYTHON" -m unittest discover -s tools/tests
"$PYTHON" tools/check_abi.py
"$PYTHON" tools/check_frozen.py
# The Swift package's release manifest, once a release has written it,
# names the workspace version (RELEASING.md).
sh scripts/swift-manifest.sh check

echo '== C ABI tests =='
sh crates/zmark-ffi/c-tests/run.sh

echo '== Swift binding =='
case "$(uname -s)" in
Darwin)
    command -v swift >/dev/null 2>&1 || {
        echo 'swift not found; the Swift binding gate needs the Swift toolchain' >&2
        exit 1
    }
    command -v xcodebuild >/dev/null 2>&1 && xcodebuild -version >/dev/null 2>&1 || {
        echo 'xcodebuild not found; the Swift tests need Xcode (XCTest, WebKit and the' >&2
        echo 'iOS simulator), not only the Command Line Tools (decision 0062)' >&2
        exit 1
    }
    # Builds the full XCFramework — macOS, iOS device and both iOS
    # simulator triples — and assembles it. A staticlib never links, so
    # the iOS slices need no Apple SDK.
    sh bindings/swift/make-xcframework.sh aarch64-apple-darwin \
        aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
    # The XCTest suite (decision 0062): the Swift contract checks, the
    # WebAssembly binding in WKWebView (the contract on the page and in a
    # module Web Worker, and the cross-binding cases against the Swift
    # binding), and the JavaScriptCore WebAssembly probe. First on macOS,
    # then on an iOS simulator: the newest available iPhone.
    (cd bindings/swift && swift test)
    simulator=$(xcrun simctl list devices available --json | "${PYTHON:-python3}" -c '
import json, re, sys
runtimes = json.load(sys.stdin)["devices"]
def version(runtime):
    # com.apple.CoreSimulator.SimRuntime.iOS-26-5 -> (26, 5)
    found = re.search(r"iOS-([0-9-]+)$", runtime)
    return tuple(int(part) for part in found.group(1).split("-")) if found else ()
phones = [
    (version(runtime), device["udid"])
    for runtime, devices in runtimes.items()
    if "iOS" in runtime
    for device in devices
    if device["name"].startswith("iPhone")
]
print(max(phones)[1] if phones else "")
')
    [ -n "$simulator" ] || {
        echo 'no iOS simulator with an iPhone is available; add an iOS runtime in Xcode' >&2
        exit 1
    }
    # Boot the simulator and wait until its first-boot work is done.
    # Left to xcodebuild, the boot overlaps the first test, and WebKit's
    # first web content process sat unresponsive for four minutes of a
    # five-minute deadline.
    xcrun simctl bootstatus "$simulator" -b >/dev/null
    (cd bindings/swift && xcodebuild test -scheme ZMark-Package \
        -destination "platform=iOS Simulator,id=$simulator")
    ;;
*)
    echo 'skipped: the Swift binding needs macOS'
    ;;
esac

echo '== wasm binding =='
command -v wasm-bindgen >/dev/null 2>&1 || {
    echo 'wasm-bindgen not found; install it with: cargo install --locked wasm-bindgen-cli@0.2.130' >&2
    exit 1
}
command -v node >/dev/null 2>&1 || {
    echo 'node not found; the wasm binding tests need Node' >&2
    exit 1
}
rustup target list --installed | grep -q wasm32-unknown-unknown || {
    echo 'the wasm32-unknown-unknown target is missing; add it with: rustup target add wasm32-unknown-unknown' >&2
    exit 1
}
# Built without the `highlight` feature: the syntect pack is ~1.5 MiB of
# tables and would blow decision 0029's page-load budget fourfold
# (decision 0044); the wasm module ships without the engine and a page
# wanting highlighting registers a JS host hook instead. The rlib
# host-side tests still run with default features, where the engine is.
cargo build -p zmark-wasm --target wasm32-unknown-unknown --release --no-default-features
command -v wasm-opt >/dev/null 2>&1 || {
    echo "wasm-opt not found; install binaryen (brew install binaryen on macOS," >&2
    echo "apt-get install binaryen on Debian/Ubuntu, or the release tarball from" >&2
    echo "https://github.com/WebAssembly/binaryen/releases on Windows) — decision 0029" >&2
    exit 1
}
pkg_tmp=$(mktemp -d "${TMPDIR:-/tmp}/zmark-pkg-XXXXXX")
trap 'rm -rf "$pkg_tmp" "$header_tmp"' EXIT
wasm-bindgen --target web --typescript \
    --out-dir "$pkg_tmp" --out-name zmark \
    target/wasm32-unknown-unknown/release/zmark_wasm.wasm >/dev/null 2>&1
# Post-process with binaryen: -Oz optimizes, --strip-debug drops the wasm
# name section (97 KiB of function names that only aid stack traces). This
# is the same order wasm-pack uses: bindgen first, wasm-opt second, so the
# shipped artifact — and the one every size number below measures — is the
# optimized module. Regenerate the checked-in pkg/ the same way.
wasm-opt -Oz --enable-bulk-memory --strip-debug \
    -o "$pkg_tmp/zmark_bg.opt.wasm" "$pkg_tmp/zmark_bg.wasm"
mv "$pkg_tmp/zmark_bg.opt.wasm" "$pkg_tmp/zmark_bg.wasm"
# The JS glue and TypeScript types are text and identical on every machine;
# the .wasm itself is not (rustc embeds platform-specific paths in panic
# locations), so its behavior is pinned by running the harness against it
# instead of comparing bytes. Both runs matter: the fresh glue proves the
# current source behaves, the checked-in glue proves the committed artifact
# does — a stale pkg/ fails its own run the moment a fix changes behavior.
pkg_stale=0
for glue_file in zmark.js zmark.d.ts zmark_bg.wasm.d.ts; do
    cmp "crates/zmark-wasm/pkg/$glue_file" "$pkg_tmp/$glue_file" || pkg_stale=1
done
[ "$pkg_stale" -eq 0 ] || {
    echo 'crates/zmark-wasm/pkg/ is stale; regenerate it with (the remap keeps' >&2
    echo 'the build machine'"'"'s paths out of the committed module):' >&2
    echo '  RUSTFLAGS="--remap-path-prefix=$HOME/.cargo/registry/src/=/cargo/" cargo build -p zmark-wasm --target wasm32-unknown-unknown --release --no-default-features' >&2
    echo '  wasm-bindgen --target web --typescript --out-dir crates/zmark-wasm/pkg --out-name zmark target/wasm32-unknown-unknown/release/zmark_wasm.wasm' >&2
    echo '  wasm-opt -Oz --enable-bulk-memory --strip-debug -o crates/zmark-wasm/pkg/zmark_bg.wasm crates/zmark-wasm/pkg/zmark_bg.wasm' >&2
    exit 1
}
# The size budget from decision 0029: the .wasm stays under 1 MiB raw
# and 400 KiB gzipped (amended in m7-5 when the host-extension callback
# surface joined the module, in 0.3.0 when the editor built-ins did,
# in M17 when the manifest parser did, in M18 when the JSON, mdast
# and CommonMark exporters did, and in M20 when the deep-nesting fixes
# made them iterative; see decisions 0029, 0059 and 0060), the
# transfer size an editor's page load pays.
wasm_bytes=$(wc -c < "$pkg_tmp/zmark_bg.wasm" | tr -d ' ')
gzip_bytes=$(gzip -9 -c "$pkg_tmp/zmark_bg.wasm" | wc -c | tr -d ' ')
[ "$wasm_bytes" -le 1048576 ] || {
    echo "the wasm is $wasm_bytes bytes; decision 0029's budget is 1048576 raw" >&2
    exit 1
}
[ "$gzip_bytes" -le 442368 ] || {
    echo "the gzipped wasm is $gzip_bytes bytes; decision 0029's budget is 442368" >&2
    exit 1
}
ZMARK_PKG_DIR="$pkg_tmp" node crates/zmark-wasm/node-tests/run.mjs
node crates/zmark-wasm/node-tests/run.mjs
# The npm package is made from the checked-in glue: pack it, install the
# tarball into an empty project, import it by name and run the contract
# test against it (decision 0057).
rm -rf target/npm
sh scripts/pack-npm.sh crates/zmark-wasm/pkg target/npm >/dev/null

echo '== Python binding =='
command -v maturin >/dev/null 2>&1 || {
    echo 'maturin not found; install it with: cargo install --locked maturin@1.16.0' >&2
    exit 1
}
# Build the wheel exactly as pip users receive it, install it into a
# throwaway venv, and run the contract suite against the installed
# package — not a source-tree import (decision 0034).
rm -rf target/wheels target/py-venv
(cd crates/zmark-python && maturin build --release --out ../../target/wheels) >/dev/null
# The sdist is what pip builds from where no wheel fits; making it checks
# the package metadata and that every crate the binding needs is in it.
# The release workflow builds from it and runs the contract suite.
rm -rf target/sdist
(cd crates/zmark-python && maturin sdist --out ../../target/sdist) >/dev/null
"$PYTHON" -m venv target/py-venv
if [ -x target/py-venv/Scripts/python.exe ]; then
    venv_python=target/py-venv/Scripts/python.exe
else
    venv_python=target/py-venv/bin/python
fi
"$venv_python" -m pip install --quiet --no-index --find-links target/wheels zmark
"$venv_python" -m unittest discover -s crates/zmark-python/tests

echo '== browsers and Deno =='
# The WebAssembly binding where it runs (decision 0062): Deno with no
# permissions on every platform, and Chromium, Firefox and WebKit
# through Playwright on Linux, on the page and in a module Web Worker.
# On macOS the Swift tests above run the same suites in WKWebView.
(cd tools/deno-tests && npm ci --no-audit --no-fund --loglevel=error)
node tools/deno-tests/run.mjs contract npm
browser_args=""
case "$(uname -s)" in
Linux)
    # The browsers themselves: npx playwright install --with-deps
    # chromium firefox webkit, from tools/browser-tests.
    (cd tools/browser-tests && npm ci --no-audit --no-fund --loglevel=error)
    node tools/browser-tests/run.mjs contract
    browser_args="--browser chromium --browser firefox --browser webkit"
    ;;
*)
    echo 'skipped: the Playwright browser suites run on Linux'
    ;;
esac

echo '== cross-binding =='
# Every binding renders the checked-in case list (the spec's 652
# examples and every built-in extension's spec, `tools/gen_cross_cases.py`)
# through its own surface, and the outputs must match the core's byte
# for byte (TESTING.md, "Cross-binding").
"$PYTHON" tools/gen_cross_cases.py --check
cargo build --release -p zmark-ffi --bin cross_reference
ref_bin=target/release/cross_reference
[ -f "$ref_bin" ] || ref_bin=target/release/cross_reference.exe
cross_args="--reference $ref_bin --node node --python $venv_python --deno npm $browser_args"
case "$(uname -s)" in
Darwin)
    # The Swift gate above built the contract runner; the cross runner
    # is a separate executable target, so build it here. A fresh runner
    # has nothing in .build yet — `swift run ZMarkContract` builds
    # only the product it runs.
    (cd bindings/swift && swift build --product ZMarkCross)
    cross_args="$cross_args --swift bindings/swift/.build/debug/ZMarkCross"
    ;;
esac
# shellcheck disable=SC2086
"$PYTHON" tools/cross_binding.py $cross_args

echo '== binding parity =='
# Every C entry point has a counterpart in every binding, or a stated
# reason it needs none, and docs/bindings.md is the table it generates
# (decision 0060).
"$PYTHON" tools/parity.py --check

echo '== conformance kit =='
sh conformance/run.sh

echo '== cargo doc =='
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --all-features --no-deps

echo '== cargo deny =='
cargo deny check

echo '== crates.io packages =='
sh scripts/package-crates.sh

echo 'all checks passed'
