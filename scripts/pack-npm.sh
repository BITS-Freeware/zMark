#!/bin/sh
# Packs the npm package `@bits-freeware/zmark` from a directory of wasm
# glue (the output of wasm-bindgen and wasm-opt, such as
# crates/zmark-wasm/pkg) and the package files in crates/zmark-wasm/npm,
# then checks the tarball: its version matches the workspace's, and a
# project that installs it can import it by name, load the module and
# pass the binding's contract test. check.sh and the release workflow
# both run it (decision 0057).
#
# Usage: scripts/pack-npm.sh GLUE_DIR OUT_DIR
# Prints the tarball's path on the last line.
set -eu
glue=$1
out=$2
root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
work=$(mktemp -d "${TMPDIR:-/tmp}/zmark-npm-XXXXXX")
trap 'rm -rf "$work"' EXIT

cargo_version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | head -n 1)
# Relative to the root: on Windows, Git Bash converts a path argument
# for Node but not a path inside a script.
npm_version=$(cd "$root" && node -p "require('./crates/zmark-wasm/npm/package.json').version")
[ "$cargo_version" = "$npm_version" ] || {
    echo "crates/zmark-wasm/npm/package.json has version $npm_version; the workspace is $cargo_version" >&2
    exit 1
}

mkdir "$work/stage"
cp "$glue/zmark.js" "$glue/zmark.d.ts" "$glue/zmark_bg.wasm" "$glue/zmark_bg.wasm.d.ts" "$work/stage/"
cp "$root/crates/zmark-wasm/npm/package.json" "$root/crates/zmark-wasm/npm/README.md" "$work/stage/"
cp "$root/LICENSE-APACHE" "$root/LICENSE-MIT" "$work/stage/"
tarball=$(cd "$work/stage" && npm pack --silent --pack-destination "$out")
tarball="$out/$tarball"

# Install the tarball into an empty project, the way a user gets it,
# and import it by its package name.
mkdir -p "$work/project/node_modules/@bits-freeware/zmark"
tar -xzf "$tarball" -C "$work/project/node_modules/@bits-freeware/zmark" --strip-components=1
printf '{"type": "module"}\n' > "$work/project/package.json"
cat > "$work/project/smoke.mjs" <<'SMOKE'
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import init, { renderHtml, version } from "@bits-freeware/zmark";

const require = createRequire(import.meta.url);
const wasm = require.resolve("@bits-freeware/zmark/zmark_bg.wasm");
await init({ module_or_path: readFileSync(wasm) });
const html = renderHtml("Hello, *world*!");
if (html !== "<p>Hello, <em>world</em>!</p>\n") {
  console.error(`unexpected HTML: ${JSON.stringify(html)}`);
  process.exit(1);
}
const expected = JSON.parse(readFileSync(require.resolve("@bits-freeware/zmark/package.json"), "utf8")).version;
if (version() !== expected) {
  console.error(`version() is ${version()}; the package is ${expected}`);
  process.exit(1);
}
SMOKE
(cd "$work/project" && node smoke.mjs)
ZMARK_PKG_DIR="$work/project/node_modules/@bits-freeware/zmark" \
    node "$root/crates/zmark-wasm/node-tests/run.mjs" >/dev/null
echo "$tarball"
