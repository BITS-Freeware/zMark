// Node-specific regression checks for WebAssembly callback lifecycle
// and trigger-line caching:
// - alternating JS trigger hooks do not thrash TextDecoder O(N^2)
// - JS inlineTrigger respects the 4 KiB window on each side
// - JS_HOOKS recycles callbacks on Options.free(), highlighter
//   replacement, and failed enableHost (verified with --expose-gc + WeakRef)
//
// Run with:
//   node --expose-gc crates/zmark-wasm/node-tests/lifecycle.mjs

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const baseDir = process.env.ZMARK_PKG_DIR ?? join(here, "..", "pkg");
const glue = await import(pathToFileURL(join(baseDir, "zmark.js")).href);
await glue.default({ module_or_path: readFileSync(join(baseDir, "zmark_bg.wasm")) });

const { Document, HostExtension, Options, renderHtmlWith } = glue;

let failures = 0;
function check(name, cond, detail = "") {
  if (cond) {
    console.log(`ok - ${name}`);
  } else {
    console.log(`FAIL - ${name}${detail ? ` (${detail})` : ""}`);
    failures += 1;
  }
}

// 1. Alternating JS trigger hooks on a 4,096 B line must decode
//    O(1) times per hook, not O(N^2).
{
  let decodeCalls = 0;
  let decodedBytes = 0;
  const origDecode = TextDecoder.prototype.decode;
  TextDecoder.prototype.decode = function (input, options) {
    decodeCalls += 1;
    if (input && typeof input.byteLength === "number") {
      decodedBytes += input.byteLength;
    }
    return origDecode.call(this, input, options);
  };
  try {
    const opts = new Options();
    opts.enableHost(
      new HostExtension({
        name: "trig-a",
        triggers: ["$"],
        hooks: { inlineTrigger: () => null },
      }),
    );
    opts.enableHost(
      new HostExtension({
        name: "trig-b",
        triggers: ["%"],
        hooks: { inlineTrigger: () => null },
      }),
    );
    const line = "$%".repeat(2048) + "\n";
    decodeCalls = 0;
    decodedBytes = 0;
    renderHtmlWith(line, opts);
    check(
      "alternating JS trigger hooks do not thrash TextDecoder",
      decodeCalls <= 16 && decodedBytes <= 65536,
      `decodeCalls=${decodeCalls}, decodedBytes=${decodedBytes}`,
    );
    opts.free();
  } finally {
    TextDecoder.prototype.decode = origDecode;
  }
}

// 2. JS inlineTrigger respects the 4 KiB window on each side.
{
  const seen = [];
  const opts = new Options();
  opts.enableHost(
    new HostExtension({
      name: "win-js",
      triggers: ["$"],
      hooks: {
        inlineTrigger: (line, col) => {
          seen.push({ len: line.length, col, ch: line[col] });
          return null;
        },
      },
    }),
  );
  renderHtmlWith("a".repeat(5000) + "$\n", opts);
  check(
    "JS inlineTrigger clips lines to at most 4 KiB on each side",
    seen.length === 1 &&
      seen[0].col <= 4096 &&
      seen[0].len - seen[0].col <= 4096 &&
      seen[0].ch === "$",
    JSON.stringify(seen),
  );
  opts.free();
}

// 3. JS_HOOKS releases highlighters, host hooks, and failed
//    enableHost registrations once owners drop (requires --expose-gc).
if (typeof globalThis.gc === "function") {
  const hlRefs = [];
  const hostRefs = [];
  const failRefs = [];

  // Allocate in a helper function so the enclosing async frame does not
  // retain the final loop iteration's local bindings across GC.
  function allocateAndFree() {
    for (let i = 0; i < 50; i += 1) {
      const opts = new Options();
      const payload1 = new Uint8Array(4096);
      const fn1 = () => (payload1[0] ? "" : null);
      hlRefs.push(new WeakRef(fn1));
      opts.setHighlighter(fn1);
      // Replace highlighter: fn1 must be released immediately.
      const payload2 = new Uint8Array(4096);
      const fn2 = () => (payload2[0] ? "" : null);
      hlRefs.push(new WeakRef(fn2));
      opts.setHighlighter(fn2);

      const hostPayload = new Uint8Array(4096);
      const hostFn = () => (hostPayload[0] ? "" : null);
      hostRefs.push(new WeakRef(hostFn));
      const ext = new HostExtension({
        name: `leak-test-${i}`,
        triggers: ["$"],
        hooks: { inlineTrigger: hostFn },
      });
      opts.enableHost(ext);
      // Trigger one parse so TriggerLineCache is populated too, then free.
      const doc = Document.parseWith("hello $ world\n", opts);
      doc.free();
      ext.free();

      // Failed enableHost (duplicate name) must not leak callbacks.
      const failPayload = new Uint8Array(4096);
      const failFn = () => (failPayload[0] ? "" : null);
      failRefs.push(new WeakRef(failFn));
      const dup = new HostExtension({
        name: `leak-test-${i}`,
        hooks: { postProcess: failFn },
      });
      try {
        opts.enableHost(dup);
      } catch {
        // expected duplicate rejection
      }
      dup.free();
      opts.free();
    }
  }

  allocateAndFree();
  await new Promise((r) => setImmediate(r));
  for (let round = 0; round < 6; round += 1) {
    globalThis.gc();
    await new Promise((r) => setTimeout(r, 20));
  }

  const aliveHl = hlRefs.filter((r) => r.deref() !== undefined).length;
  const aliveHost = hostRefs.filter((r) => r.deref() !== undefined).length;
  const aliveFail = failRefs.filter((r) => r.deref() !== undefined).length;
  check(
    "freed highlighters are garbage collected",
    aliveHl === 0,
    `alive=${aliveHl}/${hlRefs.length}`,
  );
  check(
    "freed host hooks are garbage collected",
    aliveHost === 0,
    `alive=${aliveHost}/${hostRefs.length}`,
  );
  check(
    "failed enableHost hooks are garbage collected",
    aliveFail === 0,
    `alive=${aliveFail}/${failRefs.length}`,
  );
} else {
  console.log("note - skipping GC leak check (run with node --expose-gc)");
}

process.exit(failures);
