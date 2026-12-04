# Releasing zMark

This is how a version of zMark reaches crates.io, PyPI, npm and GitHub's releases. Decision 0057 says what publishes where and what a beta promises. The Release workflow publishes to the three registries through trusted publishing, so no registry token is stored anywhere, and it waits for the maintainer's approval first: a published version can be yanked or deprecated, but never replaced.

## Once: the accounts and trusted publishing

Each registry trusts one workflow file, `release.yml`, in one repository, `BITS-Freeware/zMark`, running in one GitHub environment, `release`. Renaming any of the three means changing every registry's settings to match.

- **GitHub:** in the repository's settings, under Environments, create `release`. Add the maintainer as a required reviewer, and limit deployments to tags matching `v*`.
- **crates.io:** an account. In each crate's settings, under Trusted Publishing, add a GitHub publisher: owner `BITS-Freeware`, repository `zMark`, workflow `release.yml`, environment `release`. Every crate the workflow publishes needs it. A crate that has never been published can't have a trusted publisher, so a new crate's first version needs a token (an API token with the `publish-new` scope, limited to that crate, revoked afterwards). After the first release, add a second owner so the crates never depend on one account.
- **PyPI:** an account with two-factor authentication. In the `zmark` project, under Publishing, add a GitHub publisher with the same owner, repository, workflow and environment.
- **npm:** an account with two-factor authentication, and the `bits-freeware` organization, which owns the `@bits-freeware` scope. In the package's settings, under Trusted Publisher, choose GitHub Actions and enter the same owner, repository, workflow and environment. Then set Publishing access to require two-factor authentication and disallow tokens, so only the workflow can publish.

## 1. Prepare the release on a pull request

1. Set the new version in three places:
   - `version` under `[workspace.package]` in `Cargo.toml`;
   - every `version = "=…"` under `[workspace.dependencies]` in the same file;
   - `version` in `crates/zmark-wasm/npm/package.json`.
2. Run `cargo update --workspace` so `Cargo.lock` agrees.
3. Rebuild the checked-in wasm glue, because `version()` is compiled into it. The commands are the ones `scripts/check.sh` prints when the glue is stale. Run them from the repository root with binaryen's `wasm-opt` version 133 or later:

   ```sh
   RUSTFLAGS="--remap-path-prefix=$HOME/.cargo/registry/src/=/cargo/ --remap-path-prefix=$PWD/=" \
       cargo build -p zmark-wasm --target wasm32-unknown-unknown --release --no-default-features
   wasm-bindgen --target web --typescript --out-dir crates/zmark-wasm/pkg --out-name zmark \
       target/wasm32-unknown-unknown/release/zmark_wasm.wasm
   wasm-opt -Oz --enable-bulk-memory --strip-debug \
       -o crates/zmark-wasm/pkg/zmark_bg.wasm crates/zmark-wasm/pkg/zmark_bg.wasm
   ```

4. Move the `[Unreleased]` entries in `CHANGELOG.md` under a heading for the version and today's date.
5. Update `STATUS.md`.
6. Run `scripts/check.sh`, open the pull request, and wait for CI and the Release workflow to pass. The pull request changes `Cargo.toml`, so the Release workflow builds every artifact on it.
7. Merge.

## 2. Tag

Tag the merge commit on `main` and push the tag:

```sh
git tag -a v0.3.0-beta.1 -m "zMark 0.3.0-beta.1" <merge commit>
git push origin v0.3.0-beta.1
```

The tag starts the Release workflow on the tagged commit. It first checks that the tag names the workspace version, then builds and tests every artifact:

| Artifact | What it holds |
| --- | --- |
| `crates` | the eleven `.crate` files |
| `wheel-*` | one Python wheel each for Linux x86_64, Linux aarch64, macOS universal2 and Windows x86_64 |
| `sdist` | the Python source distribution |
| `npm` | the npm tarball |
| `c-library-*` | `zmark.h` and the static and dynamic libraries, for Linux, macOS and Windows |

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

   Create a release from the tag, and mark it a pre-release while the version is a beta. Paste the version's changelog section as its notes. Attach the `c-library-*` archives, zipped one per platform, and the wheels, sdist and npm tarball for anyone who installs from files.

## 4. Check

From a machine with none of the build tools installed:

```sh
cargo install zmark-cli --version 0.3.0-beta.1 && zmark --version
python -m pip install --pre zmark && python -c "import zmark; print(zmark.version())"
npm install @bits-freeware/zmark@beta
```

Then note the release in `STATUS.md`'s log.

## If something is wrong

Never delete or re-tag a published version. Signed in to each registry's website, yank the broken crate versions on crates.io, yank the release in the PyPI project's settings, and deprecate the npm version in the package's settings (or `npm deprecate @bits-freeware/zmark@<version> "<reason>"` from a signed-in machine). Then release the fix as the next version.
