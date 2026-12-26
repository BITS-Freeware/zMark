// Shipped near-boundary parity suite for `pkg/html-simd` (`renderHtmlWith`
// and `Document.parseWith`), comparing byte-for-byte against scalar `pkg/html`.
//
// Packs UTF-8 input buffers near the upper `WebAssembly.Memory` boundary
// (`minGap <= 64 B`, measured `49 B`) via `dlmalloc` top-chunk packing across
// CommonMark, GFM, tables, multi-byte UTF-8, `67 x '"'`, every length
// `0..=257`, and 64 KiB page-boundary lengths.
//
// Scope note: this is a parity test on the shipped bundle (not a `gap == 0`
// page-cliff overread trap test, because `dlmalloc` top-chunk metadata sits at
// the top of the heap and 16-byte vector overreads of 1-15 B cannot trap at a
// 49 B gap). True exact-page-boundary (`gap == 0`) read-side and write-side
// cliff trap verification lives in standalone `tools/wasm-simd-cliff/run.mjs`,
// keeping the shipped Wasm bundle free of test-only exports.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const baseDir = process.env.ZMARK_PKG_DIR ?? join(here, "..", "pkg");
const htmlDir = join(baseDir, "html");
const simdDir = join(baseDir, "html-simd");

const htmlGlue = await import(pathToFileURL(join(htmlDir, "zmark.js")).href);
await htmlGlue.default({ module_or_path: readFileSync(join(htmlDir, "zmark_bg.wasm")) });

const simdGlue = await import(pathToFileURL(join(simdDir, "zmark.js")).href);
const simdWasm = await simdGlue.default({
  module_or_path: readFileSync(join(simdDir, "zmark_bg.wasm")),
});

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

function makeOptions(glue, mode) {
  const opts = new glue.Options();
  if (mode === "gfm") opts.enableBuiltin("gfm");
  return opts;
}

const htmlCmOpts = makeOptions(htmlGlue, "cm");
const htmlGfmOpts = makeOptions(htmlGlue, "gfm");
const simdCmOpts = makeOptions(simdGlue, "cm");
const simdGfmOpts = makeOptions(simdGlue, "gfm");

// Warm up internal session buffers so `Session` reuses its internal buffers
// without growing memory while scanning inputs packed at the upper page boundary.
simdGlue.renderHtmlWith("# warm\n\n| a | b |\n| - | - |\n| 1 | 2 |\n" + "x".repeat(4096), simdGfmOpts);
htmlGlue.renderHtmlWith("# warm\n\n| a | b |\n| - | - |\n| 1 | 2 |\n" + "x".repeat(4096), htmlGfmOpts);

// Keep base fillers pinned so dlmalloc's free list stays drained and every
// short test input is allocated right at the upper WebAssembly.Memory boundary.
const pinnedFillers = [];

function packToTopWindow(targetWindowBytes) {
  for (let step = 0; step < 512; step += 1) {
    const endBefore = simdWasm.memory.buffer.byteLength;
    const probe = simdWasm.__wbindgen_malloc(16, 1) >>> 0;
    const endNow = simdWasm.memory.buffer.byteLength;
    const avail = endNow - (probe + 16);
    if (avail <= targetWindowBytes && endNow === endBefore) {
      simdWasm.__wbindgen_free(probe, 16, 1);
      return;
    }
    pinnedFillers.push([probe, 16]);
    const want = avail - targetWindowBytes;
    if (want >= 32) {
      const sz = Math.min(want, 32768) & ~7;
      const fp = simdWasm.__wbindgen_malloc(sz, 1) >>> 0;
      pinnedFillers.push([fp, sz]);
    }
  }
}

/**
 * Allocates `bytes.length` near the upper `WebAssembly.Memory` page boundary
 * using legal `__wbindgen_malloc` calls, copies `bytes` there, invokes
 * `simdWasm.renderHtmlWith`, and returns `{ html, gap, memEnd }`.
 */
function renderAtUpperMemoryBoundary(bytes, simdOpts) {
  const len = bytes.length;
  const localFillers = [];
  let ptr = 0;
  let gap = Infinity;
  let memEnd = simdWasm.memory.buffer.byteLength;

  try {
    const alignedLen = Math.max(8, (len + 7) & ~7);
    if (len <= 512) {
      packToTopWindow(alignedLen + 80);
    }

    // Fine-pack the last few dozen bytes so `memEnd - (ptr + len) <= 64`.
    for (let attempt = 0; attempt < 8; attempt += 1) {
      const endBefore = simdWasm.memory.buffer.byteLength;
      const candidate = simdWasm.__wbindgen_malloc(len, 1) >>> 0;
      const endAfter = simdWasm.memory.buffer.byteLength;
      const candidateGap = endAfter - (candidate + len);
      if (candidateGap <= 64) {
        ptr = candidate;
        gap = candidateGap;
        memEnd = endAfter;
        break;
      }
      if (endAfter === endBefore && candidateGap > 64 && candidateGap <= 4096) {
        // Free `candidate` back into dlmalloc's top chunk, consume the excess
        // slack with a single filler, then allocate `len` near the top boundary.
        simdWasm.__wbindgen_free(candidate, len, 1);
        const pad = Math.max(8, (candidateGap - 64) & ~7);
        const fp = simdWasm.__wbindgen_malloc(pad, 1) >>> 0;
        localFillers.push([fp, pad]);
      } else {
        ptr = candidate;
        gap = candidateGap;
        memEnd = endAfter;
        break;
      }
    }

    if (ptr === 0) {
      ptr = simdWasm.__wbindgen_malloc(len, 1) >>> 0;
      memEnd = simdWasm.memory.buffer.byteLength;
      gap = memEnd - (ptr + len);
    }

    if (len > 0) {
      new Uint8Array(simdWasm.memory.buffer, ptr, len).set(bytes);
    }

    const ret = simdWasm.renderHtmlWith(ptr, len, simdOpts.__wbg_ptr);
    // `renderHtmlWith` takes ownership of `(ptr, len)` and frees it inside Rust.
    ptr = 0;
    const outPtr = ret[0] >>> 0;
    const outLen = ret[1] >>> 0;
    const isErr = ret[3];
    if (isErr) {
      throw new Error(`renderHtmlWith returned wasm error (code=${ret[2]})`);
    }
    try {
      const outBytes = new Uint8Array(simdWasm.memory.buffer, outPtr, outLen);
      return { html: decoder.decode(outBytes), gap, memEnd };
    } finally {
      simdWasm.__wbindgen_free(outPtr, outLen, 1);
    }
  } finally {
    if (ptr !== 0) {
      simdWasm.__wbindgen_free(ptr, len, 1);
    }
    for (let i = localFillers.length - 1; i >= 0; i -= 1) {
      simdWasm.__wbindgen_free(localFillers[i][0], localFillers[i][1], 1);
    }
  }
}

function buildUtf8Markdown(targetBytes, variant) {
  const pieces =
    variant === "table"
      ? ["| a | b |\n| - | - |\n| ", "x\\|y", " | ", "~~z~~", " |\n", "é", "中", "😀", "\"&<>"]
      : variant === "utf8"
        ? ["é", "Ω", "中", "✓", "😀", "🚀", "&", "<", ">", "\"", "*a*", "~~b~~", "www.example.com "]
        : ["word ", "*em* ", "**b** ", "`c` ", "~~d~~ ", "www.example.com ", "a@example.com ", "\"&<>", "\n"];
  let out = "";
  let byteLen = 0;
  let idx = 0;
  while (byteLen < targetBytes) {
    const rem = targetBytes - byteLen;
    const next = pieces[idx % pieces.length];
    idx += 1;
    const nextLen = Buffer.byteLength(next, "utf8");
    if (nextLen <= rem) {
      out += next;
      byteLen += nextLen;
    } else {
      const pad = rem >= 4 ? "😀" : rem === 3 ? "中" : rem === 2 ? "é" : "a";
      out += pad;
      byteLen += Buffer.byteLength(pad, "utf8");
    }
  }
  return out;
}

let failures = 0;
let checks = 0;
let minGap = Infinity;
let nearBoundaryHits = 0;

function verifyCase(label, source, mode) {
  const htmlOpts = mode === "gfm" ? htmlGfmOpts : htmlCmOpts;
  const simdOpts = mode === "gfm" ? simdGfmOpts : simdCmOpts;
  const expected = htmlGlue.renderHtmlWith(source, htmlOpts);
  const bytes = encoder.encode(source);
  const { html: gotBoundary, gap } = renderAtUpperMemoryBoundary(bytes, simdOpts);
  const gotApi = simdGlue.renderHtmlWith(source, simdOpts);
  const doc = simdGlue.Document.parseWith(source, simdOpts);
  const gotDoc = doc.html();
  doc.free();

  checks += 1;
  if (gap < minGap) minGap = gap;
  if (gap <= 64) nearBoundaryHits += 1;

  if (gotBoundary !== expected || gotApi !== expected || gotDoc !== expected) {
    failures += 1;
    if (failures <= 5) {
      console.error(`FAIL - ${label} (${mode}, len=${bytes.length}, gap=${gap})`);
      console.error(`  expected: ${JSON.stringify(expected.slice(0, 160))}`);
      console.error(`  boundary: ${JSON.stringify(gotBoundary.slice(0, 160))}`);
      console.error(`  api:      ${JSON.stringify(gotApi.slice(0, 160))}`);
    }
  }
}

// 1. Exact-capacity `67 x '"'` + multi-byte UTF-8 64-byte seam cases.
verifyCase("67x quote CM", '"'.repeat(67), "cm");
verifyCase("67x quote GFM", '"'.repeat(67), "gfm");
verifyCase("67x quote in table", `| a |\n| - |\n| ${'"'.repeat(67)} |\n`, "gfm");
for (const mb of ["é", "中", "😀"]) {
  for (let prefix = 60; prefix <= 66; prefix += 1) {
    const s = "a".repeat(prefix) + mb + '"'.repeat(67) + " & <tag>\n";
    verifyCase(`utf8-seam-${Buffer.byteLength(mb)}b-${prefix}`, s, "cm");
    verifyCase(`utf8-seam-${Buffer.byteLength(mb)}b-${prefix}`, s, "gfm");
  }
}

// 2. Every length `0..=257` across CM, GFM, tables, and multi-byte UTF-8.
for (let len = 0; len <= 257; len += 1) {
  verifyCase(`len-${len}-cm`, buildUtf8Markdown(len, "cm"), "cm");
  verifyCase(`len-${len}-gfm`, buildUtf8Markdown(len, "cm"), "gfm");
  verifyCase(`len-${len}-table`, buildUtf8Markdown(len, "table"), "gfm");
  verifyCase(`len-${len}-utf8`, buildUtf8Markdown(len, "utf8"), "gfm");
}

// 3. Large documents straddling 64 KiB WebAssembly page boundaries.
for (const len of [65520, 65535, 65536, 65537, 65552]) {
  const tableRow = "| alpha \\| beta | ~~strike~~ | www.example.com | \"&<>\" |\n";
  const tableHeader = "| A | B | C | D |\n| - | - | - | - |\n";
  const bigTable = (tableHeader + tableRow.repeat(Math.ceil(len / tableRow.length))).slice(0, len);
  verifyCase(`page-boundary-table-${len}`, bigTable, "gfm");
  verifyCase(`page-boundary-cm-${len}`, buildUtf8Markdown(len, "utf8"), "cm");
}

for (let i = pinnedFillers.length - 1; i >= 0; i -= 1) {
  simdWasm.__wbindgen_free(pinnedFillers[i][0], pinnedFillers[i][1], 1);
}
htmlCmOpts.free();
htmlGfmOpts.free();
simdCmOpts.free();
simdGfmOpts.free();

if (nearBoundaryHits < 258 || minGap > 64) {
  console.error(
    `FAIL - failed to pack >=258 inputs within 64 B of WebAssembly.Memory upper boundary (minGap=${minGap}, hits=${nearBoundaryHits})`,
  );
  process.exit(1);
}

if (failures > 0) {
  console.error(`FAIL - ${failures} of ${checks} html-simd near-boundary parity checks failed`);
  process.exit(1);
}

console.log(
  `ok - html-simd renderHtmlWith near-boundary parity suite passed (${checks} cases, minGap=${minGap}B to WebAssembly.Memory end, ${nearBoundaryHits} packed <=64B)`,
);
