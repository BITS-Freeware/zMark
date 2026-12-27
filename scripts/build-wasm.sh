#!/bin/sh
# Builds the three WebAssembly modules into OUT_DIR (decisions 0029, 0075,
# 0104, and 0105):
#
# - OUT_DIR/           the full module: every binding feature, packages,
#                      host extensions, persistent B-tree `IncrementalDoc` and
#                      legacy `Document.update`, every output format, and the
#                      baseline-compat native-gfm one-call fast path (zero
#                      simd128 opcodes);
# - OUT_DIR/html/      the page-load module: Markdown to HTML with the
#                      built-in extensions, options and limits, problems and
#                      a highlighter callback, SIMD-free at under half the
#                      size;
# - OUT_DIR/html-simd/ opt-in SIMD + Stage-1 HTML module: identical JS/TS
#                      API to html/, compiled with wasm32 simd128, stage1,
#                      native-gfm, and _no-fused for browsers/WKWebView
#                      supporting WebAssembly SIMD (Safari/WKWebView 16.4+,
#                      Chrome 91+, Firefox 89+, Node 16+, Deno).
#
# Each is cargo, then wasm-bindgen, then binaryen's wasm-opt, the order
# wasm-pack uses, so every size check measures the module that ships.
# None has the `highlight` feature: the syntect pack is ~1.5 MiB of
# tables (decision 0044); a page that wants highlighting sets a
# highlighter callback. The path remaps keep the build machine's paths
# out of the module's panic locations.
#
# check.sh builds into a temporary directory and compares the glue with
# the checked-in crates/zmark-wasm/pkg; regenerate that directory with
#
#     sh scripts/build-wasm.sh crates/zmark-wasm/pkg
#
# Needs wasm-bindgen-cli 0.2.130, binaryen's wasm-opt version 133 or
# later, and the wasm32-unknown-unknown target.
set -eu
out=$1
# An older wasm-opt makes larger modules than the ones that ship, so the
# size budgets would measure modules nobody gets.
binaryen_version=$(wasm-opt --version | sed -n 's/^wasm-opt version \([0-9][0-9]*\).*/\1/p')
[ "${binaryen_version:-0}" -ge 133 ] || {
    echo "wasm-opt is $(wasm-opt --version); version 133 or later is needed:" >&2
    echo "  https://github.com/WebAssembly/binaryen/releases" >&2
    exit 1
}
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
cargo_home=${CARGO_HOME:-$HOME/.cargo}
if command -v cygpath >/dev/null 2>&1; then
    remap_root="$(cygpath -w "$root")\\"
    remap_cargo="$(cygpath -w "$cargo_home/registry/src")\\"
else
    remap_root="$root/"
    remap_cargo="$cargo_home/registry/src/"
fi
rustflags="--remap-path-prefix=$remap_cargo=/cargo/ --remap-path-prefix=$remap_root="
wasm="${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/zmark_wasm.wasm"

build() {
    dir=$1
    features=$2
    extra_rustflags=$3
    extra_optflags=$4
    # Keep profile.release.opt-level = 3 globally so zmark-core, zmark-simd,
    # zmark-incremental, zmark-ext, dlmalloc, and hashbrown stay at -O3;
    # shrink only cold glue, loader, exporter, and TOML crates.
    RUSTFLAGS="$rustflags $extra_rustflags" cargo build -q -p zmark-wasm --target wasm32-unknown-unknown \
        --release --no-default-features --features "$features" \
        --config 'profile.release.package.zmark-wasm.opt-level="z"' \
        --config 'profile.release.package.zmark-ffi.opt-level="z"' \
        --config 'profile.release.package.zmark-ext-loader.opt-level="z"' \
        --config 'profile.release.package.zmark-writer.opt-level="z"' \
        --config 'profile.release.package.zmark-mdast.opt-level="z"' \
        --config 'profile.release.package.zmark-json.opt-level="z"' \
        --config 'profile.release.package.toml.opt-level="z"' \
        --config 'profile.release.package.toml_datetime.opt-level="z"' \
        --config 'profile.release.package.toml_parser.opt-level="z"' \
        --config 'profile.release.package.serde_spanned.opt-level="z"' \
        --config 'profile.release.package.winnow.opt-level="z"'
    mkdir -p "$dir"
    rm -f "$dir/zmark.js" "$dir/zmark.d.ts" "$dir/zmark_bg.wasm" "$dir/zmark_bg.wasm.d.ts"
    wasm-bindgen --target web --typescript --out-dir "$dir" --out-name zmark "$wasm"
    # -Oz optimizes for size; --strip-debug drops the name section
    # (about 100 KiB of function names that only aid stack traces).
    # shellcheck disable=SC2086
    wasm-opt -Oz --enable-bulk-memory $extra_optflags --strip-debug \
        -o "$dir/zmark_bg.opt.wasm" "$dir/zmark_bg.wasm"
    mv "$dir/zmark_bg.opt.wasm" "$dir/zmark_bg.wasm"
}

build "$out" full "" ""
build "$out/html" "" "" ""
build "$out/html-simd" html-simd "-C target-feature=+simd128" "--enable-simd"
