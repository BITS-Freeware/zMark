// The browser side of the browser suites: loads the glue the way a page
// does, with `init()` fetching the module over HTTP next to `zmark.js`,
// then runs the runtime-neutral contract or cross-binding suite. The
// page (`index.html`) and the module Web Worker (`worker.mjs`) both
// call `run`, so the two contexts run the same code.

import { runContract } from "/js-tests/contract.mjs";
import { packagesNamed, runCross } from "/js-tests/cross.mjs";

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
 * Runs one suite.
 *
 * @param {"contract" | "cross"} suite
 * @returns {Promise<object>} For the contract, its lines and failures;
 *   for the cross-binding suite, its results and failures.
 */
export async function run(suite) {
  const glue = await import("/pkg/zmark.js");
  await glue.default();
  if (suite === "contract") {
    const lines = [];
    const files = { wikiLinks: await packageTexts("wiki-links") };
    const { failures } = runContract(glue, files, (line) => lines.push(line));
    return { lines, failures };
  }
  const casesText = await text("/cases.jsonl");
  const packages = {};
  for (const name of packagesNamed(casesText)) {
    packages[name] = await packageTexts(name);
  }
  return runCross(glue, casesText, packages);
}
