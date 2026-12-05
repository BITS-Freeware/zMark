// The cross-binding suite's JavaScript runner: renders the case list
// through the WebAssembly binding and writes one JSON line per case,
// the same shape the Rust reference (`cross_reference`) and the other
// bindings' runners write. The driver (`tools/cross_binding.py`)
// requires every binding's output in every format (HTML, the JSON tree,
// mdast, CommonMark) for every case to match the reference's byte for
// byte.
//
// Usage: node cross.mjs <cases.jsonl> <results.jsonl>
//
// The glue is the checked-in `--target web` build, or the fresh one at
// ZMARK_PKG_DIR; Node has no `fetch` for a sibling file, so the test
// hands `init` the bytes directly, as `run.mjs` does.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const [casesPath, resultsPath] = process.argv.slice(2);
if (!casesPath || !resultsPath) {
  console.error("usage: node cross.mjs <cases.jsonl> <results.jsonl>");
  process.exit(2);
}

const pkgDir =
  process.env.ZMARK_PKG_DIR ??
  join(fileURLToPath(new URL(".", import.meta.url)), "..", "pkg");
const glue = await import(pathToFileURL(join(pkgDir, "zmark.js")).href);
await glue.default({
  module_or_path: readFileSync(join(pkgDir, "zmark_bg.wasm")),
});
const { Document, Options } = glue;

const optionsCache = new Map();

// A conformance package's manifest and spec, read from the repository
// (the driver runs from its root) and loaded from memory.
function packageTexts(name) {
  const dir = join("conformance", "behavior", name);
  return [
    readFileSync(join(dir, "extension.toml"), "utf8"),
    readFileSync(join(dir, "spec.md"), "utf8"),
  ];
}

function optionsFor(names, settings, packages) {
  const key =
    names.join("\u0000") +
    "\u0001" +
    JSON.stringify(settings) +
    "\u0001" +
    packages.join("\u0000");
  let options = optionsCache.get(key);
  if (!options) {
    options = settings.safe ? Options.safe() : new Options();
    if (settings.raw_html !== undefined) options.setRawHtml(settings.raw_html);
    if (settings.max_nesting !== undefined) options.setMaxNesting(settings.max_nesting);
    for (const name of names) {
      options.enableBuiltin(name);
    }
    for (const name of packages) {
      options.enablePackage(...packageTexts(name));
    }
    optionsCache.set(key, options);
  }
  return options;
}

const failures = [];
const lines = readFileSync(casesPath, "utf8").split("\n");
if (lines.at(-1) === "") lines.pop();
const out = lines.map((line) => {
  if (!line) return line;
  const testCase = JSON.parse(line);
  // Every output, from one document (decision 0060).
  const record = { name: testCase.name, html: null, json: null, mdast: null, commonmark: null };
  try {
    const document = Document.parseWith(
      testCase.source,
      optionsFor(
        testCase.options ?? [],
        testCase.settings ?? {},
        testCase.packages ?? [],
      ),
    );
    record.html = document.html();
    record.json = document.json();
    record.mdast = document.mdast();
    record.commonmark = document.commonMark();
    document.free();
  } catch (error) {
    failures.push(`${testCase.name}: ${error.message ?? error}`);
  }
  return JSON.stringify(record);
});

writeFileSync(resultsPath, out.join("\n") + "\n");
if (failures.length > 0) {
  for (const failure of failures) {
    console.error(`cross.mjs: ${failure}`);
  }
  process.exit(1);
}
