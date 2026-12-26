// Differential fuzz-seed & deterministic-document replay between scalar
// `pkg/html` and SIMD `pkg/html-simd`, asserting 100% SHA-256 HTML parity.
//
// Replays every checked-in file under `fuzz/seeds/` plus deterministic
// CommonMark, GFM, table, multi-byte UTF-8, `67 x '"'`, long-run, and
// edge-delimiter documents across `renderHtmlWith` and `Document.parseWith`.

import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..", "..", "..");
const baseDir = process.env.ZMARK_PKG_DIR ?? join(here, "..", "pkg");
const htmlDir = join(baseDir, "html");
const simdDir = join(baseDir, "html-simd");

const htmlGlue = await import(pathToFileURL(join(htmlDir, "zmark.js")).href);
await htmlGlue.default({ module_or_path: readFileSync(join(htmlDir, "zmark_bg.wasm")) });

const simdGlue = await import(pathToFileURL(join(simdDir, "zmark.js")).href);
await simdGlue.default({ module_or_path: readFileSync(join(simdDir, "zmark_bg.wasm")) });

function sha256(str) {
  return createHash("sha256").update(str, "utf8").digest("hex");
}

function walkFiles(dir, acc = []) {
  for (const entry of readdirSync(dir).sort()) {
    const full = join(dir, entry);
    const st = statSync(full);
    if (st.isDirectory()) {
      walkFiles(full, acc);
    } else if (st.isFile()) {
      acc.push(full);
    }
  }
  return acc;
}

function makeConfigs(glue) {
  const cmAllow = new glue.Options();
  const gfmAllow = new glue.Options();
  gfmAllow.enableBuiltin("gfm");

  const gfmEscape = new glue.Options();
  gfmEscape.enableBuiltin("gfm");
  gfmEscape.setRawHtml("escape");

  const gfmOmit = new glue.Options();
  gfmOmit.enableBuiltin("gfm");
  gfmOmit.setRawHtml("omit");

  const safeGfm = glue.Options.safe();
  safeGfm.enableBuiltin("gfm");

  return [
    ["cm-allow", cmAllow],
    ["gfm-allow", gfmAllow],
    ["gfm-escape", gfmEscape],
    ["gfm-omit", gfmOmit],
    ["safe-gfm", safeGfm],
  ];
}

const htmlConfigs = makeConfigs(htmlGlue);
const simdConfigs = makeConfigs(simdGlue);

let failures = 0;
let comparisons = 0;

function assertParity(label, input, cfgIdx, checkDoc = false) {
  const [cfgName, hOpts] = htmlConfigs[cfgIdx];
  const [, sOpts] = simdConfigs[cfgIdx];

  const hHtml = htmlGlue.renderHtmlWith(input, hOpts);
  const sHtml = simdGlue.renderHtmlWith(input, sOpts);
  const hHash = sha256(hHtml);
  const sHash = sha256(sHtml);
  comparisons += 1;

  if (hHash !== sHash || hHtml !== sHtml) {
    failures += 1;
    if (failures <= 10) {
      console.error(`FAIL - renderHtmlWith mismatch on ${label} [${cfgName}]`);
      console.error(`  html sha256:      ${hHash} (len=${hHtml.length})`);
      console.error(`  html-simd sha256: ${sHash} (len=${sHtml.length})`);
    }
  }

  if (checkDoc) {
    const hDoc = htmlGlue.Document.parseWith(input, hOpts);
    const sDoc = simdGlue.Document.parseWith(input, sOpts);
    const hdHtml = hDoc.html();
    const sdHtml = sDoc.html();
    hDoc.free();
    sDoc.free();
    const hdHash = sha256(hdHtml);
    const sdHash = sha256(sdHtml);
    comparisons += 1;
    if (hdHash !== sdHash || hdHtml !== sdHtml) {
      failures += 1;
      if (failures <= 10) {
        console.error(`FAIL - Document.parseWith mismatch on ${label} [${cfgName}]`);
        console.error(`  html sha256:      ${hdHash} (len=${hdHtml.length})`);
        console.error(`  html-simd sha256: ${sdHash} (len=${sdHtml.length})`);
      }
    }
  }
}

// 1. Replay all checked-in fuzz seeds under `fuzz/seeds/`.
const seedsRoot = join(repo, "fuzz", "seeds");
const seedFiles = walkFiles(seedsRoot);
if (seedFiles.length === 0) {
  console.error("FAIL - no seed files found under fuzz/seeds/");
  process.exit(1);
}

const decoder = new TextDecoder("utf-8", { fatal: false });
for (const file of seedFiles) {
  const rel = relative(repo, file);
  const text = decoder.decode(readFileSync(file));
  // Every seed in CM and GFM; also check raw-html escape on `to_html`/`safe_preset`.
  assertParity(rel, text, 0, false);
  assertParity(rel, text, 1, false);
  if (rel.includes("safe_preset") || rel.includes("to_html")) {
    assertParity(rel, text, 2, false);
    assertParity(rel, text, 4, false);
  }
}

// 2. Deterministic generated corpus: CM, GFM, tables, multi-byte UTF-8,
//    `67 x '"'`, long runs, and edge delimiters.
const generated = [
  ["quotes-67", '"'.repeat(67)],
  ["quotes-67-table", `| h1 | h2 |\n| - | - |\n| ${'"'.repeat(67)} | ${"&<>".repeat(30)} |\n`],
  ["entities-and-specials", "& < > \" &amp; &lt; &gt; &quot; &#64; &#126;\n".repeat(40)],
  [
    "multibyte-seams",
    ["é", "Ω", "中", "✓", "😀", "🚀"]
      .flatMap((ch) =>
        [60, 61, 62, 63, 64, 65].map((n) => "x".repeat(n) + ch + " *em* ~~del~~ www.example.com \"&<>\"\n"),
      )
      .join("\n"),
  ],
  [
    "gfm-tables-pipes",
    "| Col 1 | Col 2 | Col 3 |\n" +
      "|:------|:-----:|------:|\n" +
      "| a\\|b | a\\\\|b | a\\\\\\|b |\n" +
      "| `code|pipe` | ~~strike\\|pipe~~ | www.example.com/a\\|b |\n" +
      "| " +
      "p".repeat(70) +
      "\\|" +
      "q".repeat(70) +
      " | <script>x</script> | alice@example.com |\n",
  ],
  [
    "edge-delimiters",
    [
      "~a~ ~~b~~ ~~~c~~~ ~~~~d~~~~\n",
      "~~a *b* _c_ **d** __e__~~\n",
      "[~~inner~~](https://example.com/(a)_(b)) and www.example.com/foo_bar.\n",
      "- [x] task ~~one~~ alice@example.com\n- [ ] task two <title>t</title>\n",
      "a\u0000b\rc\r\nd\n",
      "w".repeat(129) + ".example.com " + ":".repeat(65) + "//example.com\n",
      "\\".repeat(130) + "|\n",
    ].join("\n"),
  ],
  [
    "long-prose-32k",
    "When writing portable Markdown parsers, predictable output matters across every ISA and browser engine.\n\n".repeat(
      320,
    ),
  ],
  [
    "long-gfm-32k",
    "- [x] Check ~~old~~ https://example.com/p and alice@example.com with <iframe>x</iframe>\n".repeat(380),
  ],
];

// Deterministic PRNG synthetic Markdown documents mixing triggers across lengths 1..257 and 1024..4096.
let state = 0x5EED_C0DE_1234_5678n;
function nextRand() {
  state ^= state << 13n;
  state &= (1n << 64n) - 1n;
  state ^= state >> 7n;
  state ^= state << 17n;
  state &= (1n << 64n) - 1n;
  return Number(state & 0xFFFF_FFFFn);
}
const tokens = [
  "word", " ", "\n", "\r\n", "\r", "\u0000", "|", "\\|", "\\\\|", "~~", "~",
  "*", "**", "_", "`", "```", "[", "]", "(", ")", "!", "&", "<", ">", "\"",
  "<script>", "<title>", "<div>", "www.example.com", "https://example.com/a",
  "alice@example.com", "- [x] ", "- [ ] ", "> ", "# ", "é", "中", "😀",
];
for (let i = 0; i < 120; i += 1) {
  const count = i < 80 ? (i + 1) * 3 : 200 + (i - 80) * 15;
  let doc = "";
  for (let j = 0; j < count; j += 1) {
    doc += tokens[nextRand() % tokens.length];
  }
  generated.push([`prng-${i}`, doc]);
}

for (const [name, doc] of generated) {
  for (let c = 0; c < htmlConfigs.length; c += 1) {
    assertParity(`gen:${name}`, doc, c, c <= 1);
  }
}

for (const [, opts] of htmlConfigs) opts.free();
for (const [, opts] of simdConfigs) opts.free();

if (failures > 0) {
  console.error(`FAIL - ${failures} SHA-256 mismatches across ${comparisons} differential comparisons`);
  process.exit(1);
}

console.log(
  `ok - wasm differential fuzz replay passed (${seedFiles.length} fuzz seeds + ${generated.length} generated docs = ${comparisons} SHA-256 parity checks, 0 mismatches)`,
);
