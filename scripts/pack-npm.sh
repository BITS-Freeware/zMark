#!/bin/sh
# Packs the npm package `@bits-freeware/zmark` from a directory of wasm
# glue (scripts/build-wasm.sh's output, such as crates/zmark-wasm/pkg:
# the full module, the page-load HTML module in html/ [decision 0075],
# and the opt-in SIMD HTML module in html-simd/) and the package files
# in crates/zmark-wasm/npm, then checks the tarball: its version matches
# the workspace's, LICENSE-UNICODE matches tools/data/UNICODE-LICENSE-V3.txt,
# and a project that installs it can import it by name, load each module,
# and pass the binding's contract test across all three entry points
# (`@bits-freeware/zmark`, `@bits-freeware/zmark/html`, and
# `@bits-freeware/zmark/html-simd`). check.sh and the release workflow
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
mkdir "$work/stage/html"
cp "$glue/html/zmark.js" "$glue/html/zmark.d.ts" "$glue/html/zmark_bg.wasm" \
    "$glue/html/zmark_bg.wasm.d.ts" "$work/stage/html/"
mkdir "$work/stage/html-simd"
cp "$glue/html-simd/zmark.js" "$glue/html-simd/zmark.d.ts" "$glue/html-simd/zmark_bg.wasm" \
    "$glue/html-simd/zmark_bg.wasm.d.ts" "$work/stage/html-simd/"
cp "$root/crates/zmark-wasm/npm/package.json" "$root/crates/zmark-wasm/npm/README.md" "$work/stage/"
cp "$root/LICENSE-APACHE" "$root/LICENSE-MIT" "$work/stage/"
cp "$root/tools/data/UNICODE-LICENSE-V3.txt" "$work/stage/LICENSE-UNICODE"
tarball=$(cd "$work/stage" && npm pack --silent --pack-destination "$out")
tarball="$out/$tarball"

# Install the tarball into an empty project, the way a user gets it,
# and import it by its package name.
mkdir -p "$work/project/node_modules/@bits-freeware/zmark"
tar -xzf "$tarball" -C "$work/project/node_modules/@bits-freeware/zmark" --strip-components=1
cmp -s "$work/project/node_modules/@bits-freeware/zmark/LICENSE-UNICODE" \
    "$root/tools/data/UNICODE-LICENSE-V3.txt" || {
    echo "npm tarball is missing LICENSE-UNICODE matching tools/data/UNICODE-LICENSE-V3.txt" >&2
    exit 1
}
printf '{"type": "module"}\n' > "$work/project/package.json"
cat > "$work/project/smoke.mjs" <<'SMOKE'
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import init, { IncrementalDoc, renderHtml, version } from "@bits-freeware/zmark";
import initHtml, * as html from "@bits-freeware/zmark/html";
import initHtmlSimd, * as htmlSimd from "@bits-freeware/zmark/html-simd";

const require = createRequire(import.meta.url);
const expected = JSON.parse(readFileSync(require.resolve("@bits-freeware/zmark/package.json"), "utf8")).version;
for (const [name, start, glue, wasmPath] of [
  ["@bits-freeware/zmark", init, { renderHtml, version }, "@bits-freeware/zmark/zmark_bg.wasm"],
  ["@bits-freeware/zmark/html", initHtml, html, "@bits-freeware/zmark/html/zmark_bg.wasm"],
  ["@bits-freeware/zmark/html-simd", initHtmlSimd, htmlSimd, "@bits-freeware/zmark/html-simd/zmark_bg.wasm"],
]) {
  await start({ module_or_path: readFileSync(require.resolve(wasmPath)) });
  const out = glue.renderHtml("Hello, *world*!");
  if (out !== "<p>Hello, <em>world</em>!</p>\n") {
    console.error(`${name}: unexpected HTML: ${JSON.stringify(out)}`);
    process.exit(1);
  }
  if (glue.version() !== expected) {
    console.error(`${name}: version() is ${glue.version()}; the package is ${expected}`);
    process.exit(1);
  }
}
const incDoc = new IncrementalDoc("Hello *world*\n");
const rep = incDoc.applyEditUtf16(6, 13, "**zMark**");
if (rep.newRevision !== 1 || incDoc.html() !== "<p>Hello <strong>zMark</strong></p>\n") {
  console.error("@bits-freeware/zmark: unexpected IncrementalDoc output");
  process.exit(1);
}
incDoc.free();
SMOKE
(cd "$work/project" && node smoke.mjs)
ZMARK_PKG_DIR="$work/project/node_modules/@bits-freeware/zmark" \
    node "$root/crates/zmark-wasm/node-tests/run.mjs" >/dev/null
ZMARK_PKG_DIR="$work/project/node_modules/@bits-freeware/zmark" \
    node "$root/crates/zmark-wasm/node-tests/run.mjs" html >/dev/null
ZMARK_PKG_DIR="$work/project/node_modules/@bits-freeware/zmark" \
    node "$root/crates/zmark-wasm/node-tests/run.mjs" html-simd >/dev/null
echo "$tarball"
