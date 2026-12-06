// Runs the WebAssembly binding's suites in Deno with no permissions
// granted (decision 0062): no file system, no network, no environment,
// standing in for an edge runtime. Node prepares a directory of plain
// ES modules (the glue, the runtime-neutral suites, and the module's
// bytes and the suites' inputs as string constants), and Deno runs it
// with `--no-prompt` and no `--allow-*` flag, so any API that needs a
// permission throws.
//
//   node tools/deno-tests/run.mjs contract DENO
//     Prints one line per check; the exit status is Deno's, the number
//     of failures.
//   node tools/deno-tests/run.mjs cross DENO CASES RESULTS
//     Writes the cross-binding results for `tools/cross_binding.py`.
//
// DENO is a deno executable, or `npm` for the one `npm ci` in this
// directory installs at the version `package.json` pins.
//
// ZMARK_PKG_DIR points at another glue directory, as for Node.

import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..", "..");
const pkgDir = resolve(process.env.ZMARK_PKG_DIR ?? join(repo, "crates", "zmark-wasm", "pkg"));
const suites = join(repo, "crates", "zmark-wasm", "js-tests");

/** The deno executable `npm ci` installed for this platform. */
function npmDeno() {
  const scope = join(here, "node_modules", "@deno");
  const name = process.platform === "win32" ? "deno.exe" : "deno";
  const found = existsSync(scope)
    ? readdirSync(scope)
        .map((entry) => join(scope, entry, name))
        .find((path) => existsSync(path))
    : undefined;
  if (!found) {
    console.error("no deno under tools/deno-tests/node_modules; run `npm ci` in tools/deno-tests");
    process.exit(2);
  }
  return found;
}

function packageTexts(name) {
  const dir = join(repo, "conformance", "behavior", name);
  return {
    manifest: readFileSync(join(dir, "extension.toml"), "utf8"),
    spec: readFileSync(join(dir, "spec.md"), "utf8"),
  };
}

const MAIN = {
  contract: `import init, * as glue from "./zmark.js";
import { runContract } from "./contract.mjs";
import { files, wasm } from "./inputs.mjs";
const granted = ["read", "write", "net", "env", "run", "ffi", "sys"].filter(
  (name) => Deno.permissions.querySync({ name }).state === "granted",
);
if (granted.length > 0) {
  console.error(\`Deno was granted \${granted.join(", ")}; the suite must run with none\`);
  Deno.exit(100);
}
await init({ module_or_path: Uint8Array.from(atob(wasm), (c) => c.charCodeAt(0)) });
const { failures } = runContract(glue, files, (line) => console.log(line));
Deno.exit(failures.length);
`,
  cross: `import init, * as glue from "./zmark.js";
import { runCross } from "./cross.mjs";
import { cases, packages, wasm } from "./inputs.mjs";
const granted = ["read", "write", "net", "env", "run", "ffi", "sys"].filter(
  (name) => Deno.permissions.querySync({ name }).state === "granted",
);
if (granted.length > 0) {
  console.error(\`Deno was granted \${granted.join(", ")}; the suite must run with none\`);
  Deno.exit(100);
}
await init({ module_or_path: Uint8Array.from(atob(wasm), (c) => c.charCodeAt(0)) });
const { results, failures } = runCross(glue, cases, packages);
for (const failure of failures) console.error(failure);
await Deno.stdout.write(new TextEncoder().encode(results));
Deno.exit(failures.length > 0 ? 1 : 0);
`,
};

const [suite, deno, casesPath, resultsPath] = process.argv.slice(2);
const usage = "usage: run.mjs contract DENO | run.mjs cross DENO CASES RESULTS";
if (!(suite in MAIN) || !deno || (suite === "cross") !== (resultsPath !== undefined)) {
  console.error(usage);
  process.exit(2);
}

const work = mkdtempSync(join(tmpdir(), "zmark-deno-"));
try {
  copyFileSync(join(pkgDir, "zmark.js"), join(work, "zmark.js"));
  copyFileSync(join(suites, "contract.mjs"), join(work, "contract.mjs"));
  copyFileSync(join(suites, "cross.mjs"), join(work, "cross.mjs"));
  const inputs = {
    wasm: readFileSync(join(pkgDir, "zmark_bg.wasm")).toString("base64"),
    files: { wikiLinks: packageTexts("wiki-links") },
  };
  if (suite === "cross") {
    const { packagesNamed } = await import(pathToFileURL(join(suites, "cross.mjs")).href);
    inputs.cases = readFileSync(casesPath, "utf8");
    inputs.packages = Object.fromEntries(
      packagesNamed(inputs.cases).map((name) => [name, packageTexts(name)]),
    );
  }
  writeFileSync(
    join(work, "inputs.mjs"),
    Object.entries(inputs)
      .map(([name, value]) => `export const ${name} = ${JSON.stringify(value)};\n`)
      .join(""),
  );
  writeFileSync(join(work, "main.mjs"), MAIN[suite]);
  // A path relative to where Node started still names the same file
  // from the work directory.
  const program = deno === "npm" ? npmDeno() : /[\\/]/.test(deno) ? resolve(deno) : deno;
  const run = spawnSync(
    program,
    ["run", "--no-prompt", "--no-config", "--no-lock", "--no-remote", join(work, "main.mjs")],
    {
      cwd: work,
      encoding: "utf8",
      maxBuffer: 1 << 30,
      stdio: ["ignore", suite === "cross" ? "pipe" : "inherit", "inherit"],
    },
  );
  if (run.error) throw run.error;
  if (suite === "cross" && run.status === 0) writeFileSync(resultsPath, run.stdout);
  process.exitCode = run.status ?? 1;
} finally {
  rmSync(work, { recursive: true, force: true });
}
