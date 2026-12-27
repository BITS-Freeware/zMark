# 0106 — Internals outside the 1.0 promise: `zmark-simd` and `_` features

## Context

Every zMark crate shared one version, `[workspace.package]` in
`Cargo.toml`, and `zmark-simd` was published with the others
(decision 0087). From 1.0.0 on, every published library crate follows
semantic versioning (decision 0069), so `zmark-simd` would freeze its
API at 1.0.0 with the rest.

Its API is not one to freeze. It is the vector code `zmark-core`
cannot hold, shaped by what the core needs from release to release:
decision 0103 replaced `Stage1Block` with `classify_tile_64` and
`TileMasksMut`, and running the fast pipeline everywhere after 1.0.0
will ask for more such changes. Under one shared version, each would
take every crate to 2.0.0, or the crate would break its promise.
Nothing outside zMark needs it: `zmark-core` does not expose its types,
and its README sends readers to `zmark-core`'s `simd` feature.

Cargo's own rules give a crate below 1.0.0 room for this: from `0.1.x`
to `0.2.0` is a breaking change, and a dependent that asked for `0.1`
never gets it.

Five Cargo features have the same standing: in `zmark-core`,
`no-fused` for the `html-simd` module's size, `raw-def-labels` for
`zmark-mdast`, `deferred-close` for `zmark-ext-loader`'s block
containers, and `incremental-seam`, also in `zmark-ext`, for
`zmark-incremental`'s two-phase parse (decision 0105); and in
`zmark-incremental`, `panic-test-hook`, which `zmark-ffi`'s tests use
to panic in the middle of an edit. A
feature is public API in Cargo's terms: once 1.0.0 is on crates.io,
anyone can turn one on, and removing it would break their build.
`cargo-semver-checks` checks every feature except those named as
unstable or private, with a leading `_` or an `unstable-` prefix.

## Decision

- **`zmark-simd` has its own version, below 1.0.0,** starting at
  `0.1.0`, its first on crates.io. A release that breaks its API raises
  the minor number; any other change to it raises the patch number. The
  semver promise of decision 0069 holds for it as for every published
  crate, in Cargo's terms for a `0.x` version, and the "Rust API
  semver" job checks it the same way.
- **`zmark-core` pins it exactly** (`=0.1.0` under
  `[workspace.dependencies]`), so each `zmark-core` release builds with
  the `zmark-simd` it was tested with.
- **A release gives it a new version whenever it changed.** crates.io
  keeps a version's code for good, so a changed crate published under
  its old version would never reach users: the release workflow would
  skip it as already published, and `zmark-core` would build against
  the old code. `scripts/check-simd-version.sh` fails a release, on its
  pull request and on its tag, when anything under `crates/zmark-simd/`
  changed since the previous release tag and its version did not.
  Between releases it passes.
- **The release workflow publishes each crate at its own version,**
  read from the crate's manifest, and skips one that crates.io already
  has, as it did before.
- **An internal feature's name starts with `_`:** `_no-fused`,
  `_raw-def-labels`, `_deferred-close`, `_incremental-seam`, and
  `_panic-test-hook`. Such a feature is internal to zMark's own crates,
  outside the semver promise, and may change or go in any release; the
  manifests and `zmark-core`'s README say so, and `cargo-semver-checks`
  leaves it out of its check.

## Consequences

- A release has two versions to set: the workspace version, and
  `zmark-simd`'s when it changed (`RELEASING.md`, section 1).
- `zmark-simd` can follow the core's needs after 1.0.0 without a 2.0.0
  for every crate.
- Decision 0087's "published with the others" now means in the same
  release workflow, at its own version.
- A crate outside the workspace that turns on an `_` feature takes
  what comes. The workspace's own crates turn them on as before.
