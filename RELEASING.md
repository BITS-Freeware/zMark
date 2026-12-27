# Releasing zMark

This is how a version of zMark reaches crates.io, PyPI, npm, Swift Package Manager and GitHub's releases. Decision 0057 says what publishes where, and decision 0069 says what 1.0 and every later 1.x release promises. The Release workflow publishes to the three registries through trusted publishing, so no registry token is stored anywhere, and it waits for the maintainer's approval first: a published version can be yanked or deprecated, but never replaced.

## Once: the accounts and trusted publishing

Each registry trusts one workflow file, `release.yml`, in one repository, `BITS-Freeware/zMark`, running in one GitHub environment, `release`. Renaming any of the three means changing every registry's settings to match.

- **GitHub:** in the repository's settings, under Environments, create `release`. Add the maintainer as a required reviewer, and limit deployments to tags matching `v*`.
- **crates.io:** an account. In each crate's settings, under Trusted Publishing, add a GitHub publisher: owner `BITS-Freeware`, repository `zMark`, workflow `release.yml`, environment `release`. Every crate the workflow publishes needs it. A crate that has never been published can't have a trusted publisher, so a new crate's first version needs a token (an API token with the `publish-new` scope, limited to that crate, revoked afterwards). `zmark-simd` (decision 0087) joined after 0.3.0-beta.1, so its first version (0.1.0, decision 0106) is published that way: from the tagged commit, `cargo publish -p zmark-simd` with the token, before approving the workflow, which then skips it; then add its trusted publisher. (`zmark-parallel`, decision 0101, currently stays `publish = false` inside the workspace and is excluded from `scripts/package-crates.sh` and `.github/workflows/release.yml`; when graduated to crates.io, publish its first version with a `publish-new` token and add its trusted publisher the same way.) After the first release, add a second owner so the crates never depend on one account.
- **PyPI:** an account with two-factor authentication. In the `zmark` project, under Publishing, add a GitHub publisher with the same owner, repository, workflow and environment.
- **npm:** an account with two-factor authentication, and the `bits-freeware` organization, which owns the `@bits-freeware` scope. In the package's settings, under Trusted Publisher, choose GitHub Actions and enter the same owner, repository, workflow and environment. Then set Publishing access to require two-factor authentication and disallow tokens, so only the workflow can publish.

## 1. Prepare the release on a pull request

1. Set the new version in four places:
   - `version` under `[workspace.package]` in `Cargo.toml`;
   - every `version = "=…"` under `[workspace.dependencies]` in the same file, except `zmark-simd`'s;
   - `version` in `crates/zmark-wasm/npm/package.json`;
   - `ZMARK_VERSION_MAJOR`, `ZMARK_VERSION_MINOR` and `ZMARK_VERSION_PATCH` in `crates/zmark-ffi/src/lib.rs`, then regenerate the header with the command `scripts/check.sh` prints when it is stale.

   `zmark-simd` has its own version, below 1.0.0 (decision 0106). If anything under `crates/zmark-simd/` changed since the last release, raise it in `crates/zmark-simd/Cargo.toml` and in its pin under `[workspace.dependencies]`: the minor number for a breaking change, the patch number otherwise. The Release workflow fails until it is raised (`tools/check_simd_version.py`); run that tool to check first.
2. Run `cargo update --workspace` so `Cargo.lock` agrees.
3. Rebuild the checked-in wasm glue, because `version()` is compiled into both modules. Run this from the repository root with wasm-bindgen-cli 0.2.130 and binaryen's `wasm-opt` version 133 or later; it is the command `scripts/check.sh` prints when the glue is stale:

   ```sh
   sh scripts/build-wasm.sh crates/zmark-wasm/pkg
   ```

4. Move the `[Unreleased]` entries in `CHANGELOG.md` under a heading for the version and today's date.
5. Update `STATUS.md`.
6. Check the version against what changed. From 1.0.0 on, a patch release changes no public API and a minor release only adds (decision 0069). The "Rust API semver" job checks the Rust crates against the last release; `tools/check_abi.py` in `check.sh` checks the C header.
7. Run `scripts/check.sh`, open the pull request, and wait for CI and the Release workflow to pass. The pull request changes `Cargo.toml`, so the Release workflow builds every artifact on it. `check.sh` fails until step 8 is done, because the Swift release manifest still names the previous version.
8. Write the Swift release manifest from this run's XCFramework. Download the `swift-xcframework` artifact of the pull request's Release run, and keep the zip: it is the file the GitHub release attaches in section 3, because a rebuild is not byte for byte the same.

   ```sh
   gh run download <run id> --name swift-xcframework --dir swift-release
   sh scripts/swift-manifest.sh url "$(cat swift-release/checksum.txt)"
   ```

   Commit the new `Package.swift` to the pull request. Its URL points at the release asset that section 3 uploads, and its checksum pins this zip.
9. Merge.

## 2. Tag

Tag the merge commit on `main` and push the tag:

```sh
git tag -a v0.3.0-beta.1 -m "zMark 0.3.0-beta.1" <merge commit>
git push origin v0.3.0-beta.1
```

The tag starts the Release workflow on the tagged commit. It first checks that the tag names the workspace version, then builds and tests every artifact:

| Artifact | What it holds |
| --- | --- |
| `crates` | the twelve `.crate` files |
| `wheel-*` | one Python wheel each for Linux x86_64, Linux aarch64, macOS universal2 and Windows x86_64 |
| `sdist` | the Python source distribution |
| `npm` | the npm tarball |
| `c-library-*` | `zmark-<version>-<platform>.tar.gz` for Linux x86_64 and aarch64, macOS universal and Windows x86_64: `zmark.h`, the static and shared libraries, `zmark.pc` for `pkg-config`, and the licenses |
| `swift-xcframework` | `CZMark.xcframework.zip` and its checksum; this run's copy is not the one that ships (step 1.8) |

## 3. Publish

1. **Approve.** When every build job has passed, the three publish jobs wait in the `release` environment. Open the workflow run, choose Review deployments, select `release` and approve. Nothing is uploaded before this.
2. **The workflow publishes:**
   - **crates.io:** every published crate, built from the tagged source, in dependency order. The token is minted for the job and revoked when it ends.
   - **PyPI:** the four wheels and the sdist, with attestations.
   - **npm:** the tarball, with provenance. A pre-release goes out under the dist-tag its label names (`0.3.0-beta.1` under `beta`), so `npm install @bits-freeware/zmark` without a tag never picks it; a release goes out under `latest`.

   Each job skips what this version already published, so if one fails, fix the cause and re-run it.
3. **GitHub release.** Download the artifacts:

   ```sh
   gh run download <run id> --dir release-artifacts
   ```

   Create a release from the tag, and mark it a pre-release while the version is a beta. Paste the version's changelog section as its notes. Attach:
   - `CZMark.xcframework.zip` from the release pull request's run (step 1.8), under exactly that name, because `Package.swift` points at it;
   - the four `zmark-<version>-<platform>.tar.gz` C library archives, as they are;
   - the wheels, sdist and npm tarball, for anyone who installs from files.

   Then check that the attached zip is the one the manifest pins:

   ```sh
   curl -sSLO https://github.com/BITS-Freeware/zMark/releases/download/v<version>/CZMark.xcframework.zip
   swift package compute-checksum CZMark.xcframework.zip   # must equal the checksum in Package.swift
   ```

## 4. Check

From a machine with none of the build tools installed:

```sh
cargo install zmark-cli --version 0.3.0-beta.1 && zmark --version
python -m pip install --pre zmark && python -c "import zmark; print(zmark.version())"
npm install @bits-freeware/zmark@beta
```

On a Mac, make an empty package that depends on `https://github.com/BITS-Freeware/zMark` at the new version, `import ZMark`, and run it: Swift Package Manager downloads the XCFramework and checks its checksum. For the C library, unpack an archive and build against it with `PKG_CONFIG_PATH=<unpacked>/lib/pkgconfig pkg-config --cflags --libs zmark`.

Open every page in [docs/web-pages.md](docs/web-pages.md) and bring any that still describes the version before up to date.

Then note the release in `STATUS.md`'s log.

## The Swift Package Index, once

After the first 1.x release, the package can be listed on the Swift Package Index, where Swift developers look for packages: submit the repository URL through the index's "Add a Package" form, which opens a pull request on its package list. The index reads the root `Package.swift` at each version tag and builds it for the platforms it supports. Listing is an outward step and waits for the maintainer's go-ahead, like a release.

## If something is wrong

Never delete or re-tag a published version. Signed in to each registry's website, yank the broken crate versions on crates.io, yank the release in the PyPI project's settings, and deprecate the npm version in the package's settings (or `npm deprecate @bits-freeware/zmark@<version> "<reason>"` from a signed-in machine). Then release the fix as the next version.

## Release cadence

- **Patch releases** (1.x.y) carry bug fixes only. One follows a fix that users would notice, without waiting for anything else, usually within a week of the fix merging.
- **Minor releases** (1.x.0) carry additions: new API, new extensions, new hooks, a newer CommonMark or GFM specification. They ship when a milestone is done, not on a calendar.
- **A major release** (2.0.0) happens only when a promise of decision 0069 has to break. The previous minor release deprecates what goes, with the replacement in place, and the changelog says how to move.

Every release goes through this file, and every publish waits for the maintainer's approval.

## Security fixes

Reports arrive privately, as `SECURITY.md` asks. For a confirmed vulnerability:

1. Fix it in a private fork from the repository's draft security advisory, so the fix is not public before the release. The regression test lands with it.
2. Release the fix as a patch release of every supported release line at the same time, through the usual steps. The changelog entry says what was fixed without giving a reproduction.
3. Publish the advisory once the packages are live, and ask GitHub for a CVE from it. For the Rust crates, also send it to the RustSec advisory database.

The aim is a released fix within 14 days of a confirmed report, sooner when the problem is being exploited.

## Support window

- The newest minor release of the current major version gets every fix.
- The minor release before it gets security fixes for three months after the newer one ships.
- When 2.0.0 ships, the last 1.x minor release gets security fixes for twelve months.
- The 0.x betas are unsupported once 1.0.0 ships.
- The minimum supported Rust version rises only in a minor release, to a version at least six months old (decision 0069).
