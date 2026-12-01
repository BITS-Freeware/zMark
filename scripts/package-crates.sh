#!/bin/sh
# Packages every crate published to crates.io and builds each one from
# its package, against the other crates' packages, the way crates.io
# users will build it (decision 0057). check.sh and the release
# workflow both run it. The .crate files land in target/package/.
#
# The crates that are not published (`publish = false` in their
# manifests) are skipped by name, and the list below must match the
# manifests: cargo refuses to package a crate marked unpublished.
set -eu
cd "$(dirname "$0")/.."
cargo package --workspace --allow-dirty \
    --exclude zmark-bench \
    --exclude zmark-html \
    --exclude zmark-python \
    --exclude zmark-wasm \
    --exclude zmark-writer
