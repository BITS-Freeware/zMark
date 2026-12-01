# Releasing zMark

This is how a version of zMark reaches crates.io, PyPI, npm and GitHub's releases. Decision 0057 says what publishes where and what a beta promises. Publishing uses the maintainer's accounts, and every release needs the maintainer's go-ahead: a published version can be yanked or deprecated, but never replaced.

## Once: the accounts

- **crates.io:** an account, and an API token with the `publish-new` and `publish-update` scopes, limited to `zmark-*` crates. After the first release, add a second owner so the crates never depend on one account.
- **PyPI:** an account with two-factor authentication, and an API token. After the first upload, scope the token to the `zmark` project, or set up trusted publishing.
- **npm:** an account with two-factor authentication, and the `bits-freeware` organization, which owns the `@bits-freeware` scope.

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

The tag starts the Release workflow again, now on the tagged commit. Wait for it to pass, then download its artifacts:

```sh
gh run download <run id> --dir release-artifacts
```

The artifacts are:

| Artifact | What it holds |
| --- | --- |
| `crates` | the ten `.crate` files |
| `wheel-*` | one Python wheel each for Linux x86_64, Linux aarch64, macOS universal2 and Windows x86_64 |
| `sdist` | the Python source distribution |
| `npm` | the npm tarball |
| `c-library-*` | `zmark.h` and the static and dynamic libraries, for Linux, macOS and Windows |

## 3. Publish

Publish in this order. Each step reads the artifact the workflow built and tested, except crates.io, which builds from the tagged source.

1. **crates.io**, from a clean checkout of the tag. cargo publishes the crates in dependency order:

   ```sh
   git checkout v0.3.0-beta.1
   cargo publish --workspace --dry-run \
       --exclude zmark-bench --exclude zmark-html --exclude zmark-python \
       --exclude zmark-wasm --exclude zmark-writer
   cargo publish --workspace \
       --exclude zmark-bench --exclude zmark-html --exclude zmark-python \
       --exclude zmark-wasm --exclude zmark-writer
   ```

   The excluded crates are the ones `scripts/package-crates.sh` skips.

2. **PyPI**, the four wheels and the sdist together:

   ```sh
   python -m pip install twine
   python -m twine check release-artifacts/wheel-*/*.whl release-artifacts/sdist/*.tar.gz
   python -m twine upload release-artifacts/wheel-*/*.whl release-artifacts/sdist/*.tar.gz
   ```

3. **npm.** A scoped package is private unless published with `--access public`. A beta goes out under the `beta` dist-tag, so `npm install @bits-freeware/zmark` without a tag never picks it:

   ```sh
   npm publish release-artifacts/npm/bits-freeware-zmark-0.3.0-beta.1.tgz --access public --tag beta
   ```

   The release after the betas is published with `--tag latest`.

4. **GitHub release.** Create a release from the tag, and mark it a pre-release while the version is a beta. Paste the version's changelog section as its notes. Attach the `c-library-*` archives, zipped one per platform, and the wheels, sdist and npm tarball for anyone who installs from files.

## 4. Check

From a machine with none of the build tools installed:

```sh
cargo install zmark-cli --version 0.3.0-beta.1 && zmark --version
python -m pip install --pre zmark && python -c "import zmark; print(zmark.version())"
npm install @bits-freeware/zmark@beta
```

Then note the release in `STATUS.md`'s log.

## If something is wrong

Never delete or re-tag a published version. Yank the broken crate (`cargo yank --version …`), yank the PyPI release in the project's settings, and deprecate the npm version (`npm deprecate @bits-freeware/zmark@<version> "<reason>"`). Then release the fix as the next version.
