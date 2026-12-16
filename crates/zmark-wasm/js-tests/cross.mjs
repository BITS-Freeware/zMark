// The cross-binding suite's JavaScript runner, independent of the
// runtime that runs it: renders the case list through the WebAssembly
// binding and returns one JSON line per case, the same shape the Rust
// reference (`cross_reference`) and the other bindings' runners write.
// The driver (`tools/cross_binding.py`) requires every binding's output
// in every format (HTML, the JSON tree, mdast, CommonMark) for every
// case to match the reference's byte for byte.
//
// Like `contract.mjs`, it uses no API of any one runtime; each driver
// (Node, browsers, Deno, WebKit) reads the cases and the conformance
// packages its own way (decision 0062).

/**
 * The conformance packages the cases name, each as its manifest and
 * spec text, keyed by package name.
 *
 * @param {string} casesText The case list, one JSON object per line.
 * @returns {string[]} The package names, sorted.
 */
export function packagesNamed(casesText) {
  const names = new Set();
  for (const line of casesText.split("\n")) {
    if (!line) continue;
    for (const name of JSON.parse(line).packages ?? []) names.add(name);
  }
  return [...names].sort();
}

/**
 * Renders every case.
 *
 * @param {object} glue The initialized glue module's namespace.
 * @param {string} casesText The case list, one JSON object per line.
 * @param {Record<string, {manifest: string, spec: string}>} packages
 *   The packages `packagesNamed` lists.
 * @returns {{results: string, failures: string[]}} The results, one
 *   JSON line per case, and the cases that threw.
 */
export function runCross(glue, casesText, packages) {
  const { Document, Options } = glue;
  // The page-load HTML module (decision 0075) renders HTML alone and
  // loads no packages: it writes the HTML of every case that names no
  // package, and marks the others skipped.
  const full = typeof Document.prototype.json === "function";
  const optionsCache = new Map();

  function optionsFor(names, settings, packageNames) {
    const key =
      names.join("\u0000") +
      "\u0001" +
      JSON.stringify(settings) +
      "\u0001" +
      packageNames.join("\u0000");
    let options = optionsCache.get(key);
    if (!options) {
      options = settings.safe ? Options.safe() : new Options();
      if (settings.raw_html !== undefined) options.setRawHtml(settings.raw_html);
      if (settings.max_nesting !== undefined) options.setMaxNesting(settings.max_nesting);
      for (const name of names) {
        options.enableBuiltin(name);
      }
      for (const name of packageNames) {
        const texts = packages[name];
        if (!texts) throw new Error(`package ${name} was not supplied`);
        options.enablePackage(texts.manifest, texts.spec);
      }
      optionsCache.set(key, options);
    }
    return options;
  }

  const failures = [];
  const lines = casesText.split("\n");
  if (lines.at(-1) === "") lines.pop();
  const out = lines.map((line) => {
    if (!line) return line;
    const testCase = JSON.parse(line);
    // Every output, from one document (decision 0060).
    const record = { name: testCase.name, html: null, json: null, mdast: null, commonmark: null };
    if (!full && (testCase.packages ?? []).length > 0) {
      return JSON.stringify({ ...record, skipped: "packages" });
    }
    try {
      const document = Document.parseWith(
        testCase.source,
        optionsFor(testCase.options ?? [], testCase.settings ?? {}, testCase.packages ?? []),
      );
      record.html = document.html();
      if (full) {
        record.json = document.json();
        record.mdast = document.mdast();
        record.commonmark = document.commonMark();
      }
      document.free();
    } catch (error) {
      failures.push(`${testCase.name}: ${error.message ?? error}`);
    }
    return JSON.stringify(record);
  });
  return { results: out.join("\n") + "\n", failures };
}
