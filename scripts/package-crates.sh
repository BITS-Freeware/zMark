#!/bin/sh
# Packages every crate published to crates.io and builds each one from
# its package, against the other crates' packages, the way crates.io
# users will build it (decision 0057). check.sh and the release
# workflow both run it. The .crate files land in target/package/.
#
# The crates that are not published (`publish = false` in their
# manifests) are skipped by name, and the list below must match the
# manifests: cargo refuses to package a crate marked unpublished.
#
# Cargo verifies each package against the others as registry crates,
# and it treats a registry crate as never changing: it keeps the
# sources it extracted (under CARGO_HOME) and the build it compiled
# (under the target directory) for every later run at the same version
# number. Once a crate changes after its version was set, a second run
# would verify against the first run's crates. So the zMark crates at
# this version, and zmark-simd at its own (decision 0105), are removed
# from the extracted sources first, and the packages build in a target
# directory of their own, emptied first. A fresh checkout in CI has
# neither, so this changes nothing there.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
simd_version=$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/zmark-simd/Cargo.toml | head -n 1)
for extracted in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/zmark-*-"$version" \
    "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/zmark-simd-"$simd_version"; do
    if [ -d "$extracted" ]; then
        rm -rf "$extracted"
    fi
done
verify=target/package-verify
rm -rf "$verify"
cargo package --workspace --allow-dirty --target-dir "$verify" \
    --exclude zmark-bench \
    --exclude zmark-html \
    --exclude zmark-parallel \
    --exclude zmark-python \
    --exclude zmark-testing \
    --exclude zmark-wasm
mkdir -p target/package
rm -f target/package/*.crate
cp "$verify"/package/*.crate target/package/
ext_crate="target/package/zmark-ext-$version.crate"
[ -f "$ext_crate" ] || {
    echo "missing $ext_crate" >&2
    exit 1
}
tar -xOf "$ext_crate" "zmark-ext-$version/LICENSE-UNICODE" | cmp -s - tools/data/UNICODE-LICENSE-V3.txt || {
    echo "$ext_crate is missing LICENSE-UNICODE matching tools/data/UNICODE-LICENSE-V3.txt" >&2
    exit 1
}
