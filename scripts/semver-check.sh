#!/bin/sh
# The Rust API promise (decision 0069): from 1.0.0 on, every published
# library crate follows semantic versioning. cargo-semver-checks builds
# the crates' rustdoc at a baseline release and as they stand, and
# fails when the version in Cargo.toml does not allow what changed: a
# breaking change needs a new major version, an addition a new minor
# one. Items marked #[doc(hidden)] are outside the promise and the
# check.
#
# The baseline is the newest stable release tag (vMAJOR.MINOR.PATCH,
# 1.0.0 or later) reachable from HEAD, or the git revision given as the
# first argument. Before v1.0.0 is tagged there is nothing to compare
# with, and the check says so and passes.
#
# CI runs this as its own job (.github/workflows/ci.yml, "Rust API
# semver"), because it needs the full history and a second build of
# every crate.
set -eu
cd "$(dirname "$0")/.."

command -v cargo-semver-checks >/dev/null 2>&1 || {
    echo 'cargo-semver-checks not found; install it with: cargo install --locked cargo-semver-checks@0.52.0' >&2
    exit 1
}

baseline=${1:-}
if [ -z "$baseline" ]; then
    baseline=$(git tag --list 'v*' --merged HEAD --sort=-v:refname |
        grep -E '^v[1-9][0-9]*\.[0-9]+\.[0-9]+$' | head -n 1 || true)
fi
if [ -z "$baseline" ]; then
    echo 'no stable release tag (v1.0.0 or later) is reachable from HEAD yet:'
    echo 'the Rust API promise starts with v1.0.0, so there is nothing to compare'
    exit 0
fi

# The published library crates: what the release workflow publishes,
# less the CLI, which has no library API.
packages=$(cargo metadata --no-deps --format-version 1 | "${PYTHON:-python3}" -c '
import json, sys
for package in json.load(sys.stdin)["packages"]:
    published = package.get("publish") != []
    library = any(kind in ("lib", "rlib") for target in package["targets"] for kind in target["kind"])
    if published and library:
        print(package["name"])
')
args=""
for package in $packages; do
    args="$args --package $package"
done

echo "checking the published crates against $baseline:" $packages
# shellcheck disable=SC2086
cargo semver-checks check-release --baseline-rev "$baseline" $args
