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

echo '== cargo test, default features =='
# zmark-parallel turns on stage1, native-gfm, and simd for the whole
# workspace, so the run above takes the native fast paths (decisions
# 0099 and 0100). This run tests the path that a default build, the C
# interface, and WebAssembly take.
cargo test -p zmark-core -p zmark-ext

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
    # A simulator that starts for the first time keeps every core busy for
    # about ten minutes, and nothing that must load a page in time can run
    # beside it. The builds that come first can, so it starts now; no
    # check that measures time comes between here and the wait below.
    sh scripts/ios-simulator.sh boot >/dev/null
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
    simulator=$(sh scripts/ios-simulator.sh settle)
    (cd bindings/swift && swift test)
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
command -v wasm-opt >/dev/null 2>&1 || {
    echo "wasm-opt not found; install binaryen 133 or later (brew install binaryen" >&2
    echo "on macOS, or the release tarball from" >&2
    echo "https://github.com/WebAssembly/binaryen/releases elsewhere) — decision 0029" >&2
    exit 1
}
# All three modules — full, page-load HTML (decision 0075), and opt-in
# SIMD HTML in html-simd/ — built exactly as the checked-in pkg/ is
# built: see scripts/build-wasm.sh, which also explains the features
# left out.
pkg_tmp=$(mktemp -d "${TMPDIR:-/tmp}/zmark-pkg-XXXXXX")
trap 'rm -rf "$pkg_tmp" "$header_tmp"' EXIT
sh scripts/build-wasm.sh "$pkg_tmp" >/dev/null
# The JS glue and TypeScript types are text and identical on every machine;
# the .wasm itself is not (rustc embeds platform-specific paths in panic
# locations), so its behavior is pinned by running the harness against it
# instead of comparing bytes. Both runs matter: the fresh glue proves the
# current source behaves, the checked-in glue proves the committed artifact
# does — a stale pkg/ fails its own run the moment a fix changes behavior.
pkg_stale=0
for glue_file in \
    zmark.js zmark.d.ts zmark_bg.wasm.d.ts \
    html/zmark.js html/zmark.d.ts html/zmark_bg.wasm.d.ts \
    html-simd/zmark.js html-simd/zmark.d.ts html-simd/zmark_bg.wasm.d.ts
do
    cmp -s "crates/zmark-wasm/pkg/$glue_file" "$pkg_tmp/$glue_file" || pkg_stale=1
done
[ "$pkg_stale" -eq 0 ] || {
    echo 'crates/zmark-wasm/pkg/ is stale; regenerate it with:' >&2
    echo '  sh scripts/build-wasm.sh crates/zmark-wasm/pkg' >&2
    exit 1
}
# The size budgets, the transfer size a page load pays. The full module
# stays under decision 0029's 1,440 KiB raw and 592 KiB gzipped (amended
# in m7-5 when the host-extension callback surface joined the module, in
# 0.3.0 when the editor built-ins did, in M17 when the manifest parser
# did, in M18 when the JSON, mdast and CommonMark exporters did, in M20
# when the deep-nesting fixes made them iterative, in M31 when GFM
# rendered from the inline scan, and in decision 0105 when persistent
# B-tree `IncrementalDoc` joined the default full module; see decisions
# 0029, 0059, 0060, 0092 and 0105). The HTML module stays under 448 KiB
# raw and 192 KiB gzipped (decision 0075). The opt-in SIMD HTML module
# stays under 640 KiB raw and 252 KiB gzipped (decision 0104).
check_budget() {
    module=$1
    raw_budget=$2
    gzip_budget=$3
    wasm_bytes=$(wc -c < "$module" | tr -d ' ')
    gzip_bytes=$(gzip -9 -c "$module" | wc -c | tr -d ' ')
    [ "$wasm_bytes" -le "$raw_budget" ] || {
        echo "$module is $wasm_bytes bytes; its budget is $raw_budget raw" >&2
        exit 1
    }
    [ "$gzip_bytes" -le "$gzip_budget" ] || {
        echo "$module is $gzip_bytes bytes gzipped; its budget is $gzip_budget" >&2
        exit 1
    }
}
check_budget "$pkg_tmp/zmark_bg.wasm" 1474560 606208
check_budget "$pkg_tmp/html/zmark_bg.wasm" 458752 196608
check_budget "$pkg_tmp/html-simd/zmark_bg.wasm" 655360 258048

# Enforce zero simd128 opcodes in both baseline-compatible bundles
# (./ and ./html) and verify ./html-simd actively emits simd128.
# Strip the target_features custom section before --disable-simd so
# binaryen 133's default feature detection cannot re-enable SIMD.
check_simd_policy() {
    module=$1
    expect=$2
    stripped="$pkg_tmp/simd-check-stripped.wasm"
    wasm-opt --strip-target-features "$module" -o "$stripped"
    disable_ok=0
    if wasm-opt --all-features --disable-simd --disable-relaxed-simd -o /dev/null "$stripped" 2>/dev/null; then
        disable_ok=1
    fi
    rm -f "$stripped"
    simd_hits=$(wasm-opt --enable-simd --enable-bulk-memory --print "$module" | awk '
        /^[[:space:]]*\(data[[:space:]]/ { next }
        /(v128\.|i8x16\.|i16x8\.|i32x4\.|i64x2\.|f32x4\.|f64x2\.|\(local[^)]*v128|\(param[^)]*v128|\(result[^)]*v128|\(global[^)]*v128)/ { hits++ }
        END { print hits + 0 }
    ')
    if [ "$expect" = "zero" ]; then
        if [ "$disable_ok" -ne 1 ] || [ "$simd_hits" -ne 0 ]; then
            echo "$module must contain zero simd128 instructions (disable_ok=$disable_ok, wat_hits=$simd_hits)" >&2
            exit 1
        fi
        if wasm-opt --print-features "$module" 2>/dev/null | grep -qx -- '--enable-simd'; then
            echo "$module target_features unexpectedly advertises --enable-simd" >&2
            exit 1
        fi
    else
        wasm-opt --enable-simd --enable-bulk-memory -o /dev/null "$module" 2>/dev/null || {
            echo "$module failed wasm-opt --enable-simd validation" >&2
            exit 1
        }
        wasm-opt --print-features "$module" 2>/dev/null | grep -qx -- '--enable-simd' || {
            echo "$module target_features is missing --enable-simd" >&2
            exit 1
        }
        if [ "$disable_ok" -ne 0 ] || [ "$simd_hits" -le 0 ]; then
            echo "$module must contain simd128 instructions (disable_ok=$disable_ok, wat_hits=$simd_hits)" >&2
            exit 1
        fi
    fi
}
check_simd_policy "$pkg_tmp/zmark_bg.wasm" zero
check_simd_policy "$pkg_tmp/html/zmark_bg.wasm" zero
check_simd_policy "$pkg_tmp/html-simd/zmark_bg.wasm" nonzero
check_simd_policy "crates/zmark-wasm/pkg/zmark_bg.wasm" zero
check_simd_policy "crates/zmark-wasm/pkg/html/zmark_bg.wasm" zero
check_simd_policy "crates/zmark-wasm/pkg/html-simd/zmark_bg.wasm" nonzero

ZMARK_PKG_DIR="$pkg_tmp" node crates/zmark-wasm/node-tests/run.mjs
ZMARK_PKG_DIR="$pkg_tmp" node crates/zmark-wasm/node-tests/run.mjs html
ZMARK_PKG_DIR="$pkg_tmp" node crates/zmark-wasm/node-tests/run.mjs html-simd
node crates/zmark-wasm/node-tests/run.mjs
node crates/zmark-wasm/node-tests/run.mjs html
node crates/zmark-wasm/node-tests/run.mjs html-simd

# Wasm SIMD soundness cliff suite (direct zmark_simd + shipped html-simd),
# differential fuzz replay (html-simd vs scalar html), and 32-mask GFM
# torture parity across all three bundles.
node tools/wasm-simd-cliff/run.mjs
ZMARK_PKG_DIR="$pkg_tmp" node crates/zmark-wasm/node-tests/wasm-simd-cliff.mjs
node crates/zmark-wasm/node-tests/wasm-simd-cliff.mjs
ZMARK_PKG_DIR="$pkg_tmp" node crates/zmark-wasm/node-tests/wasm-diff-replay.mjs
node crates/zmark-wasm/node-tests/wasm-diff-replay.mjs
ZMARK_PKG_DIR="$pkg_tmp" node crates/zmark-wasm/node-tests/gfm-32mask.mjs
node crates/zmark-wasm/node-tests/gfm-32mask.mjs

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
cargo build --release -p zmark-ffi --features cross-reference --bin cross_reference
ref_bin="${CARGO_TARGET_DIR:-target}/release/cross_reference"
[ -f "$ref_bin" ] || ref_bin="${CARGO_TARGET_DIR:-target}/release/cross_reference.exe"
cross_args="--reference $ref_bin --node node --python $venv_python --deno npm $browser_args"
inc_cross_args="--reference $ref_bin --node node --python $venv_python"
case "$(uname -s)" in
Darwin)
    # The Swift gate above built the contract runner; the cross runner
    # is a separate executable target, so build it here. A fresh runner
    # has nothing in .build yet — `swift run ZMarkContract` builds
    # only the product it runs.
    (cd bindings/swift && swift build --product ZMarkCross)
    cross_args="$cross_args --swift bindings/swift/.build/debug/ZMarkCross"
    inc_cross_args="$inc_cross_args --swift bindings/swift/.build/debug/ZMarkCross"
    ;;
esac
# shellcheck disable=SC2086
"$PYTHON" tools/cross_binding.py $cross_args
# shellcheck disable=SC2086
"$PYTHON" tools/cross_incremental.py $inc_cross_args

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
