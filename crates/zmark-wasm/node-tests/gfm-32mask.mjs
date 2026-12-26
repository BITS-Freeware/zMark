// 32-mask GFM torture parity suite across ALL THREE Wasm bundles:
// `./` (full), `./html`, and `./html-simd`.
//
// Exercises every `2^5 = 32` subset of the 5 GFM extensions
// (`tables`, `strikethrough`, `autolink`, `tasklist`, `tagfilter`), plus
// `mask 31` vs `enableBuiltin("gfm")`, asserting byte-for-byte identical
// HTML across all three bundles on a rich torture corpus.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const baseDir = process.env.ZMARK_PKG_DIR ?? join(here, "..", "pkg");

const GFM_EXTS = ["tables", "strikethrough", "autolink", "tasklist", "tagfilter"];

async function loadBundle(dir) {
  const glue = await import(pathToFileURL(join(dir, "zmark.js")).href);
  await glue.default({ module_or_path: readFileSync(join(dir, "zmark_bg.wasm")) });
  return glue;
}

const fullGlue = await loadBundle(baseDir);
const htmlGlue = await loadBundle(join(baseDir, "html"));
const simdGlue = await loadBundle(join(baseDir, "html-simd"));

const bundles = [
  ["full", fullGlue],
  ["html", htmlGlue],
  ["html-simd", simdGlue],
];

const CORPUS = [
  [
    "all-5-combined",
    [
      "# GFM Torture ~~head~~ www.example.com",
      "",
      "| Feature | Link | Strikethrough | Raw | Escaped |",
      "|:---|:---:|---:|:---|:---|",
      "| - [x] cell | https://example.com/a(b) | ~~gone~~ ~one~ | <script>x</script> | a\\|b\\\\|c |",
      "| alice@example.com | www.example.org/p. | ~~~triple~~~ | <title>t</title><b>ok</b> | `" +
        '"'.repeat(67) +
        "` |",
      "",
      "- [x] Done ~~old~~ at https://example.com/done and alice@example.com <iframe src=\"x\">",
      "- [ ] Todo ~single~ www.example.com/todo <textarea>a</textarea> & <noembed>b</noembed>",
      "- [X] Uppercase X with [~~link~~](https://example.com) and é中😀 " + "a".repeat(70) + " ~~tail~~",
      "",
      "> Quoted ~~strike~~ and bob.smith+tag@example.org",
      "> | q1 | q2 |",
      "> | - | - |",
      "> | <xmp>bad</xmp> | <style>s</style> |",
      "",
      "<plaintext>raw</plaintext> <noframes>nf</noframes> <div>kept</div>",
      "",
    ].join("\n"),
  ],
  [
    "strike-and-autolink-edge",
    [
      "~a~ ~~b~~ ~~~c~~~ ~~~~d~~~~",
      "~~a *b* ~~c~~ d~~ and [~~x~~](/u) and ~~[y](/v)~~",
      "www.example.com_ http://example.com/a_b https://example.com/a&amp; www.example.com).",
      "alice@example.com. bob@example.co.uk- bad@localhost &#64;example.com",
      "~~www.example.com~~ and ~alice@example.com~ and **~~bold~~**",
      "a\u0000b\rc\r\n" + '"'.repeat(67) + " é中😀",
      "",
    ].join("\n"),
  ],
  [
    "tables-and-tasks-nested",
    [
      "- [ ] Outer task",
      "  - [x] Inner task with table:",
      "",
      "    | K | V |",
      "    | - | - |",
      "    | k1\\|k2 | ~~v1~~ www.example.com |",
      "    | " + "x".repeat(63) + "é | <script>alert(1)</script> |",
      "",
      "- plain item [ ] not a task",
      "- [x]tight-no-space",
      "- [x] valid task with `code | pipe` and ~~del~~",
      "",
    ].join("\n"),
  ],
  [
    "tagfilter-policies",
    [
      "<title>a</title><textarea>b</textarea><style>c</style><xmp>d</xmp>",
      "<iframe>e</iframe><noembed>f</noembed><noframes>g</noframes><script>h</script><plaintext>i",
      "<TITLE>A</TITLE> <ScRiPt>B</ScRiPt> <b>kept</b> <span data-x=\"1\">ok</span>",
      "",
    ].join("\n"),
  ],
];

function makeMaskOptions(glue, mask, rawHtml) {
  const opts = new glue.Options();
  for (let bit = 0; bit < GFM_EXTS.length; bit += 1) {
    if ((mask & (1 << bit)) !== 0) {
      opts.enableBuiltin(GFM_EXTS[bit]);
    }
  }
  if (rawHtml !== "allow") {
    opts.setRawHtml(rawHtml);
  }
  return opts;
}

let failures = 0;
let checks = 0;
const maskAllOutputs = new Array(32);

for (let mask = 0; mask < 32; mask += 1) {
  const names = GFM_EXTS.filter((_, bit) => (mask & (1 << bit)) !== 0);
  const label = `mask=${mask.toString(2).padStart(5, "0")}[${names.join(",") || "none"}]`;

  for (const rawHtml of ["allow", "escape"]) {
    const optsPerBundle = bundles.map(([, glue]) => makeMaskOptions(glue, mask, rawHtml));
    let combinedForMask = "";

    for (const [docName, doc] of CORPUS) {
      const rendered = bundles.map(([, glue], idx) => glue.renderHtmlWith(doc, optsPerBundle[idx]));
      const parsed = bundles.map(([, glue], idx) => {
        const d = glue.Document.parseWith(doc, optsPerBundle[idx]);
        const h = d.html();
        d.free();
        return h;
      });
      checks += 1;

      const ref = rendered[0];
      if (rawHtml === "allow") combinedForMask += ref;
      const allEqual =
        rendered[1] === ref &&
        rendered[2] === ref &&
        parsed[0] === ref &&
        parsed[1] === ref &&
        parsed[2] === ref;
      if (!allEqual) {
        failures += 1;
        if (failures <= 10) {
          console.error(`FAIL - ${label} rawHtml=${rawHtml} doc=${docName}`);
          console.error(`  full render:      ${JSON.stringify(rendered[0].slice(0, 180))}`);
          console.error(`  html render:      ${JSON.stringify(rendered[1].slice(0, 180))}`);
          console.error(`  html-simd render: ${JSON.stringify(rendered[2].slice(0, 180))}`);
          console.error(`  full doc:         ${JSON.stringify(parsed[0].slice(0, 180))}`);
          console.error(`  html doc:         ${JSON.stringify(parsed[1].slice(0, 180))}`);
          console.error(`  html-simd doc:    ${JSON.stringify(parsed[2].slice(0, 180))}`);
        }
      }
    }

    if (rawHtml === "allow") {
      maskAllOutputs[mask] = combinedForMask;
    }

    // Verify mask 31 (all 5 enabled individually) matches `enableBuiltin("gfm")`.
    if (mask === 31) {
      const gfmOpts = bundles.map(([, glue]) => {
        const o = new glue.Options();
        o.enableBuiltin("gfm");
        if (rawHtml !== "allow") o.setRawHtml(rawHtml);
        return o;
      });
      for (const [docName, doc] of CORPUS) {
        const ref = fullGlue.renderHtmlWith(doc, optsPerBundle[0]);
        for (let idx = 0; idx < bundles.length; idx += 1) {
          const [bName, glue] = bundles[idx];
          const got = glue.renderHtmlWith(doc, gfmOpts[idx]);
          checks += 1;
          if (got !== ref) {
            failures += 1;
            console.error(
              `FAIL - mask=11111 vs gfm bundle mismatch in ${bName} rawHtml=${rawHtml} doc=${docName}`,
            );
          }
        }
      }
      for (const o of gfmOpts) o.free();
    }

    for (const o of optsPerBundle) o.free();
  }
}

// Sanity check: toggling each individual GFM extension bit from mask 0 must
// visibly change rendered output on the corpus, proving non-vacuous coverage.
for (let bit = 0; bit < GFM_EXTS.length; bit += 1) {
  if (maskAllOutputs[1 << bit] === maskAllOutputs[0]) {
    failures += 1;
    console.error(`FAIL - torture corpus did not exercise extension ${GFM_EXTS[bit]}`);
  }
}

if (failures > 0) {
  console.error(`FAIL - ${failures} failures across 32-mask GFM torture parity`);
  process.exit(1);
}

console.log(
  `ok - 32-mask GFM torture parity passed across full, html, and html-simd (${checks} cross-bundle checks, all 5 extensions verified active)`,
);
