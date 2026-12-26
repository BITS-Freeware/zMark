// Runs the WebAssembly binding's contract test (`../js-tests/contract.mjs`)
// in Node, without any dependency.
//
// Output: one `ok - description` or `FAIL - description (why)` line per
// check; the exit status is the number of failures.
//
// The glue is the checked-in `--target web` build by default; Node has no
// `fetch` for a sibling file, so the driver hands `init` the bytes directly —
// the same entry point a wasm-only environment uses. ZMARK_PKG_DIR points
// the harness at another glue directory (check.sh uses it to exercise the
// freshly built glue next to the checked-in one).
//
// `node run.mjs html` runs the contract for the page-load HTML module
// (decision 0075), from `pkg/html` or ZMARK_PKG_DIR's `html`.
// `node run.mjs html-simd` runs the contract for the opt-in SIMD HTML
// module, from `pkg/html-simd` or ZMARK_PKG_DIR's `html-simd`.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { runContract } from "../js-tests/contract.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const arg = process.argv[2];
if (
  arg !== undefined &&
  arg !== "full" &&
  arg !== "html" &&
  arg !== "html-simd"
) {
  console.error("usage: node run.mjs [full|html|html-simd]");
  process.exit(2);
}
const module = arg ?? "full";
const baseDir = process.env.ZMARK_PKG_DIR ?? join(here, "..", "pkg");
const pkgDir = module === "full" ? baseDir : join(baseDir, module);
const glue = await import(pathToFileURL(join(pkgDir, "zmark.js")).href);
await glue.default({ module_or_path: readFileSync(join(pkgDir, "zmark_bg.wasm")) });

const packageDir = join(here, "..", "..", "..", "conformance", "behavior", "wiki-links");
const files = {
  wikiLinks: {
    manifest: readFileSync(join(packageDir, "extension.toml"), "utf8"),
    spec: readFileSync(join(packageDir, "spec.md"), "utf8"),
  },
};
const { failures } = runContract(glue, files, (line) => console.log(line), { module });
process.exit(failures.length);
