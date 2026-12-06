// Runs the cross-binding suite's JavaScript runner (`../js-tests/cross.mjs`)
// in Node and writes its results for `tools/cross_binding.py`.
//
// Usage: node cross.mjs <cases.jsonl> <results.jsonl>
//
// The glue is the checked-in `--target web` build, or the fresh one at
// ZMARK_PKG_DIR; Node has no `fetch` for a sibling file, so the driver
// hands `init` the bytes directly, as `run.mjs` does. Conformance
// packages are read from the repository (the driver runs from its root).

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { packagesNamed, runCross } from "../js-tests/cross.mjs";

const [casesPath, resultsPath] = process.argv.slice(2);
if (!casesPath || !resultsPath) {
  console.error("usage: node cross.mjs <cases.jsonl> <results.jsonl>");
  process.exit(2);
}

const pkgDir =
  process.env.ZMARK_PKG_DIR ?? join(fileURLToPath(new URL(".", import.meta.url)), "..", "pkg");
const glue = await import(pathToFileURL(join(pkgDir, "zmark.js")).href);
await glue.default({ module_or_path: readFileSync(join(pkgDir, "zmark_bg.wasm")) });

const casesText = readFileSync(casesPath, "utf8");
const packages = {};
for (const name of packagesNamed(casesText)) {
  const dir = join("conformance", "behavior", name);
  packages[name] = {
    manifest: readFileSync(join(dir, "extension.toml"), "utf8"),
    spec: readFileSync(join(dir, "spec.md"), "utf8"),
  };
}
const { results, failures } = runCross(glue, casesText, packages);
writeFileSync(resultsPath, results);
if (failures.length > 0) {
  for (const failure of failures) {
    console.error(`cross.mjs: ${failure}`);
  }
  process.exit(1);
}
