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
# The packages build in a target directory of their own, emptied first.
# Cargo builds them as registry crates, and it never rebuilds a registry
# crate at a version it has built before, so a shared target directory
# would verify each crate against the zMark crates of an earlier run at
# the same version number, not against these.
set -eu
cd "$(dirname "$0")/.."
verify=target/package-verify
rm -rf "$verify"
cargo package --workspace --allow-dirty --target-dir "$verify" \
    --exclude zmark-bench \
    --exclude zmark-html \
    --exclude zmark-python \
    --exclude zmark-wasm
mkdir -p target/package
rm -f target/package/*.crate
cp "$verify"/package/*.crate target/package/
