// Runs the WebAssembly binding's suites in real browser engines through
// Playwright (decision 0062): Chromium, Firefox and WebKit, each loading
// the glue as a page does, over HTTP, with `init()` fetching the module.
//
//   node tools/browser-tests/run.mjs contract [--module full|html|html-simd] [ENGINE...]
//     Runs the contract suite in each engine (all three by default),
//     across all three modules (`full`, `html`, `html-simd`) by default,
//     on the page and in a module Web Worker. Prints one line per check,
//     prefixed with the engine, context, and module; the exit status is
//     the number of failures.
//   node tools/browser-tests/run.mjs cross [--module full|html|html-simd] ENGINE CASES RESULTS
//     Runs the cross-binding suite in ENGINE's module Web Worker and
//     writes its results, for `tools/cross_binding.py`.
//
// ZMARK_PKG_DIR points at another glue directory, as for the Node
// drivers. The server serves only the glue, the runtime-neutral suites,
// the conformance packages, the case list and the harness page.

import { createReadStream, statSync } from "node:fs";
import { writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { dirname, extname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

import { chromium, firefox, webkit } from "playwright";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..", "..");
const ENGINES = { chromium, firefox, webkit };
const ALL_MODULES = ["full", "html", "html-simd"];
const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".ts": "text/plain; charset=utf-8",
  ".toml": "text/plain; charset=utf-8",
  ".md": "text/plain; charset=utf-8",
  ".jsonl": "text/plain; charset=utf-8",
};

/** Serves the routes the harness needs on a free local port. */
async function serve(casesPath) {
  const roots = {
    "/pkg/": resolve(process.env.ZMARK_PKG_DIR ?? join(repo, "crates", "zmark-wasm", "pkg")),
    "/js-tests/": join(repo, "crates", "zmark-wasm", "js-tests"),
    "/conformance/": join(repo, "conformance", "behavior"),
    "/harness/": join(here, "page"),
  };
  const server = createServer((request, response) => {
    const path = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
    let file = null;
    if (path === "/cases.jsonl" && casesPath) {
      file = resolve(casesPath);
    } else {
      for (const [prefix, root] of Object.entries(roots)) {
        if (path.startsWith(prefix)) {
          const candidate = resolve(root, path.slice(prefix.length));
          if (candidate.startsWith(root + sep)) file = candidate;
        }
      }
    }
    let size = -1;
    try {
      size = file === null ? -1 : statSync(file).isFile() ? statSync(file).size : -1;
    } catch {
      size = -1;
    }
    if (size < 0) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, {
      "content-type": TYPES[extname(file)] ?? "application/octet-stream",
      "content-length": size,
    });
    createReadStream(file).pipe(response);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return { server, origin: `http://127.0.0.1:${server.address().port}` };
}

/** Runs one suite in one engine, context, and module and returns its outcome. */
async function outcome(engine, origin, suite, context, moduleName) {
  const browser = await ENGINES[engine].launch();
  try {
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", (error) => errors.push(String(error)));
    await page.goto(
      `${origin}/harness/index.html?suite=${suite}&context=${context}&module=${encodeURIComponent(moduleName)}`,
    );
    await page.waitForFunction(() => window.zmarkOutcome !== undefined, null, {
      timeout: 300_000,
    });
    const result = await page.evaluate(() => window.zmarkOutcome);
    if (errors.length > 0 && result.error === undefined) {
      result.error = errors.join("\n");
    }
    return result;
  } finally {
    await browser.close();
  }
}

async function contract(engines, modules) {
  const { server, origin } = await serve(null);
  let failures = 0;
  try {
    for (const engine of engines) {
      for (const moduleName of modules) {
        for (const context of ["page", "worker"]) {
          const label = `${engine} ${context} (${moduleName})`;
          const { result, error } = await outcome(engine, origin, "contract", context, moduleName);
          if (error !== undefined) {
            console.log(`FAIL - ${label}: the suite did not run (${error})`);
            failures += 1;
            continue;
          }
          for (const line of result.lines) console.log(`${label}: ${line}`);
          failures += result.failures.length;
          console.log(
            `${label}: ${result.lines.length - result.failures.length} of ${result.lines.length} checks pass`,
          );
        }
      }
    }
  } finally {
    server.close();
  }
  return failures;
}

async function cross(engine, casesPath, resultsPath, moduleName) {
  const { server, origin } = await serve(casesPath);
  try {
    const { result, error } = await outcome(engine, origin, "cross", "worker", moduleName);
    if (error !== undefined) {
      console.error(`browser-tests: ${engine} (${moduleName}): ${error}`);
      return 1;
    }
    await writeFile(resultsPath, result.results);
    for (const failure of result.failures) {
      console.error(`browser-tests: ${engine} (${moduleName}): ${failure}`);
    }
    return result.failures.length > 0 ? 1 : 0;
  } finally {
    server.close();
  }
}

const rawArgs = process.argv.slice(2);
let selectedModule = null;
const positional = [];
for (let i = 0; i < rawArgs.length; i += 1) {
  if (rawArgs[i] === "--module") {
    selectedModule = rawArgs[i + 1];
    i += 1;
  } else {
    positional.push(rawArgs[i]);
  }
}
if (selectedModule !== null && !ALL_MODULES.includes(selectedModule)) {
  console.error(`unknown module ${selectedModule}; the modules are ${ALL_MODULES.join(", ")}`);
  process.exit(2);
}

const [suite, ...rest] = positional;
let status;
if (suite === "contract") {
  const engines = rest.length > 0 ? rest : Object.keys(ENGINES);
  const unknown = engines.filter((engine) => !(engine in ENGINES));
  if (unknown.length > 0) {
    console.error(`unknown engine ${unknown.join(", ")}; the engines are ${Object.keys(ENGINES).join(", ")}`);
    process.exit(2);
  }
  const modules = selectedModule ? [selectedModule] : ALL_MODULES;
  status = await contract(engines, modules);
} else if (suite === "cross" && rest.length === 3 && rest[0] in ENGINES) {
  status = await cross(rest[0], rest[1], rest[2], selectedModule ?? "full");
} else {
  console.error(
    "usage: run.mjs contract [--module full|html|html-simd] [ENGINE...] | run.mjs cross [--module full|html|html-simd] ENGINE CASES RESULTS",
  );
  status = 2;
}
process.exit(status);
