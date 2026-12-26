// The browser side of the browser suites: loads the glue the way a page
// does, with `init()` fetching the module over HTTP next to `zmark.js`,
// then runs the runtime-neutral contract or cross-binding suite. The
// page (`index.html`) and the module Web Worker (`worker.mjs`) both
// call `run`, so the two contexts run the same code.

import { runContract } from "/js-tests/contract.mjs";
import { packagesNamed, runCross } from "/js-tests/cross.mjs";

const MODULE_PATHS = {
  full: "/pkg/zmark.js",
  html: "/pkg/html/zmark.js",
  "html-simd": "/pkg/html-simd/zmark.js",
};

async function text(path) {
  const response = await fetch(path);
  if (!response.ok) throw new Error(`${path}: HTTP ${response.status}`);
  return response.text();
}

async function packageTexts(name) {
  return {
    manifest: await text(`/conformance/${name}/extension.toml`),
    spec: await text(`/conformance/${name}/spec.md`),
  };
}

/**
 * Runs one suite on one module (`full`, `html`, or `html-simd`).
 *
 * @param {"contract" | "cross"} suite
 * @param {"full" | "html" | "html-simd"} [moduleName]
 * @returns {Promise<object>} For the contract, its lines and failures;
 *   for the cross-binding suite, its results and failures.
 */
export async function run(suite, moduleName = "full") {
  const entry = MODULE_PATHS[moduleName];
  if (!entry) throw new Error(`unknown module: ${moduleName}`);
  const glue = await import(entry);
  await glue.default();
  if (suite === "contract") {
    const lines = [];
    const files = { wikiLinks: await packageTexts("wiki-links") };
    const { failures } = runContract(glue, files, (line) => lines.push(line), {
      module: moduleName,
    });
    return { lines, failures };
  }
  const casesText = await text("/cases.jsonl");
  const packages = {};
  for (const name of packagesNamed(casesText)) {
    packages[name] = await packageTexts(name);
  }
  return runCross(glue, casesText, packages);
}
