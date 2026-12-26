// Compiles and executes the standalone `wasm32+simd128` end-of-linear-memory
// page-boundary cliff harness (`tools/wasm-simd-cliff`) in Node across BOTH
// `--release` and `debug` (dev, with overflow-checks and debug assertions)
// profiles.
//
// Proves without adding a single byte to shipped `pkg/` bundles:
// 1. Reading OR writing 1 byte past `memory_size(0) * 65536` traps with
//    `WebAssembly.RuntimeError` matching `/memory access out of bounds/i`.
// 2. Every `zmark-simd` `wasm32+simd128` function agrees with its scalar
//    reference across all 258 x 16 = 4,128 read-cliff length/alignment pairs
//    (`0..=257`, `0..16`, with 128-byte pre-poison guards), mask-output
//    truncation/sentinel checks, full `from` sweeps, 64-byte-multiple
//    `escape_html_into` branch checks, and the `CliffAlloc` write-side
//    destination cliff matrix.

import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..", "..");
const manifest = join(here, "Cargo.toml");
const targetDir = process.env.CARGO_TARGET_DIR
  ? resolve(process.env.CARGO_TARGET_DIR)
  : join(repo, "target");

const rustflags = [process.env.RUSTFLAGS ?? "", "-C target-feature=+simd128"]
  .filter(Boolean)
  .join(" ");

const OOB_MESSAGE_RE = /memory access out of bounds/i;

// Isolated raw WebAssembly probe module importing the harness's live linear
// memory (`env.mem`) and exporting:
//   - `read(addr: i32) -> i32`:  (i32.load8_u (local.get 0))
//   - `write(addr: i32) -> ()`:  (i32.store8 (local.get 0) (i32.const 42))
// Keeps intentional OOB trap controls strictly at the Wasm ISA level rather
// than invoking trapping Rust volatile pointer accesses inside the harness.
const ISOLATED_OOB_PROBE_WASM = new Uint8Array([
  // magic + version 1
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
  // type section (id=1): 2 func types
  //   type 0: (i32) -> (i32)
  //   type 1: (i32) -> ()
  0x01, 0x0a, 0x02, 0x60, 0x01, 0x7f, 0x01, 0x7f, 0x60, 0x01, 0x7f, 0x00,
  // import section (id=2): 1 import: "env"."mem" (memory 1)
  0x02, 0x0c, 0x01, 0x03, 0x65, 0x6e, 0x76, 0x03, 0x6d, 0x65, 0x6d, 0x02, 0x00, 0x01,
  // function section (id=3): 2 funcs -> [type 0, type 1]
  0x03, 0x03, 0x02, 0x00, 0x01,
  // export section (id=7): "read" -> func 0, "write" -> func 1
  0x07, 0x10, 0x02, 0x04, 0x72, 0x65, 0x61, 0x64, 0x00, 0x00, 0x05, 0x77, 0x72, 0x69, 0x74, 0x65,
  0x00, 0x01,
  // code section (id=10):
  //   body 0 (7 B): 0 locals, local.get 0, i32.load8_u align=0 offset=0, end
  //   body 1 (9 B): 0 locals, local.get 0, i32.const 42, i32.store8 align=0 offset=0, end
  0x0a, 0x13, 0x02, 0x07, 0x00, 0x20, 0x00, 0x2d, 0x00, 0x00, 0x0b, 0x09, 0x00, 0x20, 0x00, 0x41,
  0x2a, 0x3a, 0x00, 0x00, 0x0b,
]);

if (!WebAssembly.validate(ISOLATED_OOB_PROBE_WASM)) {
  console.error("FAIL - isolated OOB probe Wasm module failed WebAssembly.validate()");
  process.exit(1);
}

function verifySimdOpcodes(profileName, wasmPath) {
  // Verify the compiled harness actually contains simd128 opcodes when wasm-opt is available.
  // Strip the target_features custom section first so binaryen's default feature
  // detection cannot re-enable simd behind --disable-simd.
  const stripDir = mkdtempSync(join(tmpdir(), "zmark-cliff-check-"));
  try {
    const stripped = join(stripDir, "stripped.wasm");
    const stripRes = spawnSync("wasm-opt", ["--strip-target-features", wasmPath, "-o", stripped], {
      encoding: "utf8",
    });
    if (!stripRes.error && stripRes.status === 0) {
      const optCheck = spawnSync(
        "wasm-opt",
        ["--all-features", "--disable-simd", "--disable-relaxed-simd", "-o", "/dev/null", stripped],
        { encoding: "utf8" },
      );
      if (optCheck.status === 0) {
        console.error(
          `FAIL - [${profileName}] wasm-simd-cliff binary unexpectedly passed --disable-simd (no simd128 opcodes emitted)`,
        );
        process.exit(1);
      }
      console.log(`ok - [${profileName}] wasm-simd-cliff binary contains simd128 instructions`);
    }
  } finally {
    rmSync(stripDir, { recursive: true, force: true });
  }
}

function assertOobTrap(profileName, probeName, fn) {
  let trapped = false;
  let trapMessage = "";
  try {
    fn();
  } catch (error) {
    if (error instanceof WebAssembly.RuntimeError) {
      trapped = true;
      trapMessage = error.message;
    } else {
      throw error;
    }
  }
  if (!trapped) {
    console.error(
      `FAIL - [${profileName}] ${probeName}() did not trap at WebAssembly.Memory upper boundary`,
    );
    process.exit(1);
  }
  if (!OOB_MESSAGE_RE.test(trapMessage)) {
    console.error(
      `FAIL - [${profileName}] ${probeName}() trapped with unexpected message (not OOB): ${trapMessage}`,
    );
    process.exit(1);
  }
  console.log(`ok - [${profileName}] ${probeName}() trapped as expected (${trapMessage})`);
}

async function runProfile(profile) {
  const args = [
    "build",
    "-q",
    "--manifest-path",
    manifest,
    "--target",
    "wasm32-unknown-unknown",
    "--target-dir",
    targetDir,
  ];
  if (profile.cargoFlag) {
    args.push(profile.cargoFlag);
  }

  const build = spawnSync("cargo", args, {
    cwd: repo,
    env: { ...process.env, RUSTFLAGS: rustflags },
    stdio: "inherit",
  });
  if (build.error) throw build.error;
  if (build.status !== 0) {
    console.error(
      `FAIL - [${profile.name}] cargo build tools/wasm-simd-cliff exited ${build.status}`,
    );
    process.exit(build.status ?? 1);
  }

  const wasmPath = join(
    targetDir,
    "wasm32-unknown-unknown",
    profile.dir,
    "zmark_wasm_simd_cliff.wasm",
  );

  verifySimdOpcodes(profile.name, wasmPath);

  const bytes = readFileSync(wasmPath);
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const {
    memory,
    init_cliff,
    cliff_pages,
    run_cliff_suite,
    last_pairs,
    last_exact_cliff,
    last_checks,
    last_cliff_reallocs,
  } = instance.exports;

  const pages = init_cliff();
  if (pages <= 0 || pages !== cliff_pages()) {
    console.error(`FAIL - [${profile.name}] init_cliff() returned ${pages}`);
    process.exit(1);
  }
  const memEnd = pages * 65536;
  if (memory.buffer.byteLength !== memEnd) {
    console.error(
      `FAIL - [${profile.name}] memory byteLength ${memory.buffer.byteLength} != ${memEnd}`,
    );
    process.exit(1);
  }
  console.log(`ok - [${profile.name}] cliff page armed at ${pages} pages (${memEnd} bytes)`);

  // Instantiate the isolated Wasm-level probe module against the harness's live
  // memory so intentional OOB traps never execute inside the Rust instance.
  const { instance: probeInstance } = await WebAssembly.instantiate(ISOLATED_OOB_PROBE_WASM, {
    env: { mem: memory },
  });
  const { read: probeRead, write: probeWrite } = probeInstance.exports;

  // Positive in-bounds control on the exact last valid byte of the cliff page.
  probeRead(memEnd - 1);
  assertOobTrap(profile.name, "isolated_oob_read", () => probeRead(memEnd));
  assertOobTrap(profile.name, "isolated_oob_write", () => probeWrite(memEnd));

  const t0 = performance.now();
  const checks = run_cliff_suite();
  const dtMs = (performance.now() - t0).toFixed(1);
  const pairs = last_pairs();
  const exactCliff = last_exact_cliff();
  const recorded = last_checks();
  const cliffReallocs = last_cliff_reallocs();

  if (
    pairs !== 258 * 16 ||
    exactCliff !== 258 ||
    checks !== recorded ||
    checks === 0 ||
    cliffReallocs === 0
  ) {
    console.error(
      `FAIL - [${profile.name}] unexpected cliff counts: pairs=${pairs} exactCliff=${exactCliff} checks=${checks} recorded=${recorded} cliffReallocs=${cliffReallocs}`,
    );
    process.exit(1);
  }
  console.log(
    `ok - [${profile.name}] zmark_simd wasm32+simd128 cliff suite passed (${pairs} length/alignment pairs, ${exactCliff} exact-cliff lengths, ${checks} assertions, ${cliffReallocs} write-cliff reallocs in ${dtMs}ms)`,
  );
}

const profiles = [
  { name: "release", cargoFlag: "--release", dir: "release" },
  { name: "debug", cargoFlag: null, dir: "debug" },
];

for (const profile of profiles) {
  await runProfile(profile);
}
