# 0057 — The beta release: version, packages and what it promises

## Context

Nothing from zMark has been published. Versions 0.1.0 and 0.2.0 are
git tags, and the maintainer chose to publish nothing until a real
beta (M15). The engine reaches users through four registries: Rust
crates on crates.io, the Python binding on PyPI, the WebAssembly
binding on npm and, later, the Swift package. The C library reaches
them as prebuilt files.

The workspace was not ready for any of them:

- Its crates depended on each other by bare paths, which crates.io
  rejects.
- No crate had a README, keywords, categories or license texts of its
  own.
- The Python package had no license, README or project links.
- The npm package had no manifest. Its name, `@bits-freeware/zmark`,
  was chosen on 2026-11-28 because `zmark` is taken on npm.
- Nothing built the release artifacts, or checked them, before a
  release needed them.

## Decision

**The version.** The first public release is `0.3.0-beta.1`. Each
registry spells it its own way:

| Registry | Version | How users get it |
| --- | --- | --- |
| crates.io | `0.3.0-beta.1` | `zmark-core = "0.3.0-beta.1"`; cargo never picks a pre-release on its own |
| PyPI | `0.3.0b1` (maturin converts it) | `pip install --pre zmark` |
| npm | `0.3.0-beta.1`, published with the `beta` dist-tag | `npm install @bits-freeware/zmark@beta` |

Later betas count up (`beta.2`, `b2`). The release after the betas
is `0.3.0`. Version 1.0 comes when the roadmap says so.

**What publishes:**

- **crates.io:** ten crates. `zmark-core`, `zmark-ext`,
  `zmark-ext-loader`, `zmark-incremental`, `zmark-highlight`,
  `zmark-mdast`, `zmark-json`, `zmark-spec-harness`, `zmark-ffi` and
  `zmark-cli`, which installs the `zmark` binary. They depend on each
  other at the exact workspace version through
  `[workspace.dependencies]`, so one release is one consistent set.
  Each crate carries its README, keywords, categories and both license
  texts. Two crates leave their Node fixture generators out of the
  package.
- **Not on crates.io:**
  - `zmark-python` and `zmark-wasm`, which ship as the PyPI and npm
    packages.
  - `zmark-bench`.
  - `zmark-html`, which has no code (decision 0039).
  - `zmark-writer`. It knows only the core node kinds, so it would
    rewrite a GFM document into one with a different meaning. It
    publishes once the writer handles the built-ins.
- **PyPI:** `zmark`, as stable-ABI wheels for Linux (x86_64 and
  aarch64, manylinux2014), macOS (universal2) and Windows (x86_64),
  plus an sdist for every other platform.
- **npm:** `@bits-freeware/zmark`, packed from the checked-in glue in
  `crates/zmark-wasm/pkg` with the manifest and README in
  `crates/zmark-wasm/npm`. It is an ES module with TypeScript types
  and no dependencies.
- **C:** the header and the static and dynamic libraries for Linux,
  macOS and Windows, as release files.
- **Swift:** not yet. The package needs an XCFramework that is built,
  never committed, so a git tag alone cannot serve it. Until binary
  distribution is planned, Swift users build it with
  `bindings/swift/make-xcframework.sh`.

**How it is checked.** `scripts/check.sh` packages the ten crates and
builds each one from its package against the others' packages
(`scripts/package-crates.sh`). It also builds the Python sdist. It
packs the npm tarball, installs it into an empty project, imports it
by name, and runs the binding's contract test against the installed
copy (`scripts/pack-npm.sh`). The new release workflow builds every
artifact:

- the crates;
- the four wheels, each installed and run through the contract suite
  on its own platform;
- the sdist, built from source by pip and run through the same suite;
- the npm tarball;
- the C libraries.

The workflow runs on a version tag, and on any pull request that
changes the packaging. It keeps read-only permissions and publishes
nothing.

**Who publishes.** Publishing uses the maintainer's accounts and
needs the maintainer's go-ahead each time. `RELEASING.md` gives the steps in order.

**What the beta promises.** During the betas:

- The HTML output is stable. It changes only to fix a bug, and every
  such change is in the changelog. CommonMark output stays byte for
  byte the specification's.
- The JSON tree format stays `zmark/tree@1`, and the extension format
  stays version 1. Both change only in ways that existing documents
  and packages still read.
- The C ABI only grows. No entry point changes its signature or
  meaning, and no status code is reused.
- The Rust, JavaScript and Python APIs may still change between
  betas. Every change is in the changelog, with how to move to it.

## Consequences

- One version number lives in three files: `workspace.package` and
  `[workspace.dependencies]` in `Cargo.toml`, and
  `crates/zmark-wasm/npm/package.json`. The wasm module also embeds it
  through `version()`, so the checked-in glue is rebuilt with each
  bump. Cargo refuses a mismatched dependency version. The npm script
  refuses a manifest whose version differs from the workspace's, and
  the smoke test refuses glue whose `version()` differs from the
  manifest's.
- `check.sh` takes about two minutes longer, for building the packaged
  crates.
- The JavaScript method `enable_builtin` became `enableBuiltin`, like
  every other method of the binding. Nothing had been published, so
  nothing breaks.
- The CLI's `format` subcommand, which M8 listed, does not exist and
  is not in the beta. It waits for the extension-aware writer.
- crates.io lets a version be yanked but never deleted, and so do
  PyPI and npm after their short grace periods. A broken beta is fixed
  by the next beta, never by replacing a published one.

## Amendment (2026-12-03): trusted publishing

`0.3.0-beta.1` was published by hand with an API token for each
registry. That kept three long-lived secrets that can publish zMark,
and the release workflow could not show which build a published file
came from.

From the next release, the Release workflow publishes. On a version
tag, and only after every build job has passed, three publish jobs
upload the artifacts the workflow built and tested: the crates (built
from the tagged source, as before), the wheels and sdist, and the npm
tarball. Each registry trusts the workflow through OpenID Connect,
configured on crates.io, PyPI and npm for `release.yml` in
`BITS-Freeware/zMark` and the `release` environment, so no registry
token is stored anywhere. The changes to the decision above:

- **The workflow publishes.** "It keeps read-only permissions and
  publishes nothing" no longer holds. The workflow stays read-only,
  and only the three publish jobs gain `id-token: write`, which lets
  them ask GitHub for the token the registries exchange for a
  short-lived publish token. No job can write to the repository.
- **Who publishes.** The maintainer's go-ahead is now the approval of
  the `release` environment, which has the maintainer as its required
  reviewer and accepts only `v*` tags. The workflow first checks that
  the tag names the workspace version.
- **Provenance.** npm records provenance and PyPI stores attestations
  for each upload, both naming the workflow run that built the files.
- **Re-runs.** Each job skips what the version already published, so a
  job that fails partway is re-run, never finished by hand.
- **Exceptions.** A crate's very first version still needs a token,
  because a trusted publisher is set on an existing crate. The GitHub
  release stays a maintainer's step, so the workflow keeps no
  permission to write to the repository.

Once the registries trust the workflow, the three tokens used for
`0.3.0-beta.1` are revoked. `RELEASING.md` gives the setup and the
steps.
