// ?mode=parity|sample&module=html|html-simd.
// Runs in a single-module isolated WKWebView so JSC/B3 tiering and inline
// caches cannot bleed across arms. Uses pure-JS SHA-256 so parity works
// identically on custom URL schemes without requiring secure-context WebCrypto.

const MODULE_PATHS = {
  full: "/pkg/zmark.js",
  html: "/pkg/html/zmark.js",
  "html-simd": "/pkg/html-simd/zmark.js",
};

function repeatTo(chunk, targetBytes) {
  let out = "";
  while (out.length < targetBytes) out += chunk;
  return out.slice(0, targetBytes);
}

function sha256Hex(str) {
  const bytes = new TextEncoder().encode(str);
  const bitLen = bytes.length * 8;
  const paddedLen = (bytes.length + 9 + 63) & ~63;
  const buf = new Uint8Array(paddedLen);
  buf.set(bytes);
  buf[bytes.length] = 0x80;
  const view = new DataView(buf.buffer);
  view.setUint32(paddedLen - 8, Math.floor(bitLen / 0x100000000), false);
  view.setUint32(paddedLen - 4, bitLen >>> 0, false);

  const K = new Uint32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ]);
  let h0 = 0x6a09e667,
    h1 = 0xbb67ae85,
    h2 = 0x3c6ef372,
    h3 = 0xa54ff53a;
  let h4 = 0x510e527f,
    h5 = 0x9b05688c,
    h6 = 0x1f83d9ab,
    h7 = 0x5be0cd19;
  const W = new Uint32Array(64);

  for (let off = 0; off < paddedLen; off += 64) {
    for (let i = 0; i < 16; i += 1) W[i] = view.getUint32(off + i * 4, false);
    for (let i = 16; i < 64; i += 1) {
      const s0 =
        ((W[i - 15] >>> 7) | (W[i - 15] << 25)) ^
        ((W[i - 15] >>> 18) | (W[i - 15] << 14)) ^
        (W[i - 15] >>> 3);
      const s1 =
        ((W[i - 2] >>> 17) | (W[i - 2] << 15)) ^
        ((W[i - 2] >>> 19) | (W[i - 2] << 13)) ^
        (W[i - 2] >>> 10);
      W[i] = (W[i - 16] + s0 + W[i - 7] + s1) >>> 0;
    }
    let a = h0,
      b = h1,
      c = h2,
      d = h3,
      e = h4,
      f = h5,
      g = h6,
      h = h7;
    for (let i = 0; i < 64; i += 1) {
      const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const t1 = (h + S1 + ch + K[i] + W[i]) >>> 0;
      const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (S0 + maj) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }
    h0 = (h0 + a) >>> 0;
    h1 = (h1 + b) >>> 0;
    h2 = (h2 + c) >>> 0;
    h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0;
    h5 = (h5 + f) >>> 0;
    h6 = (h6 + g) >>> 0;
    h7 = (h7 + h) >>> 0;
  }
  return [h0, h1, h2, h3, h4, h5, h6, h7].map((v) => v.toString(16).padStart(8, "0")).join("");
}

function buildCases(specTxt) {
  const prosePara =
    "When writing software with wide adoption, we want predictable performance without surprises: " +
    "every word flows cleanly across lines, whether on desktop browsers or mobile webviews, " +
    "with zero markup triggers in sight and normal punctuation like commas, colons: and periods.\n\n";
  const prose64k = repeatTo(prosePara, 65536);

  let tablesBuf = "";
  for (let t = 0; t < 16; t += 1) {
    tablesBuf += "| Col A | Col B | Col C | Col D | Col E | Col F |\n";
    tablesBuf += "|:---|:---:|---:|:---|:---:|---:|\n";
    for (let r = 0; r < 60; r += 1) {
      tablesBuf += `| item_${t}_${r} | value_${r * 3} | 1234.${r} | alpha beta | *em* | \`code\` |\n`;
    }
    tablesBuf += "\n";
  }
  const tables64k = tablesBuf.slice(0, 65536);

  let tablesPlainBuf = "";
  for (let t = 0; t < 16; t += 1) {
    tablesPlainBuf += "| Name | Status | Latency | Region | Owner | Notes |\n";
    tablesPlainBuf += "| :--- | :---: | ---: | :--- | :---: | ---: |\n";
    for (let r = 0; r < 65; r += 1) {
      tablesPlainBuf += `| service_${t}_${r} | healthy | ${r}.42ms | us-east-1 | team-core | ok |\n`;
    }
    tablesPlainBuf += "\n";
  }
  const tablesPlain64k = tablesPlainBuf.slice(0, 65536);

  const gfmChunk =
    "- [x] Review ~~deprecated~~ endpoint at https://example.com/docs/v2 and contact alice@example.com\n" +
    "- [ ] Visit www.example.org/status or ping bob.smith@example.org about ~~old~~ <script>bad()</script> tags\n";
  const gfmMark64k = repeatTo(gfmChunk, 65536);

  const lqChunk =
    "> First level quote with some *emphasis* and a [link](https://example.com).\n" +
    "> > Second level quote with `inline code` and plain words.\n" +
    ">\n" +
    "- First item in a list\n" +
    "  - Nested item with **bold** text\n" +
    "  - Another nested item\n" +
    "- Second item with continuation\n" +
    "  line right underneath\n\n";
  const listsQuotes64k = repeatTo(lqChunk, 65536);

  const short1k = repeatTo(
    "Hello **world**, check https://example.com and ~~old~~ `code` with *emphasis*.\n\n",
    1024,
  );

  return [
    { name: "spec_cm", mode: "cm", text: specTxt, iters: 32 },
    { name: "spec_gfm", mode: "gfm", text: specTxt, iters: 32 },
    { name: "prose_64k_cm", mode: "cm", text: prose64k, iters: 600 },
    { name: "prose_64k_gfm", mode: "gfm", text: prose64k, iters: 600 },
    { name: "tables_64k_gfm", mode: "gfm", text: tables64k, iters: 100 },
    { name: "tables_plain_64k_gfm", mode: "gfm", text: tablesPlain64k, iters: 120 },
    { name: "gfm_mark_64k_gfm", mode: "gfm", text: gfmMark64k, iters: 80 },
    { name: "lists_quotes_64k_cm", mode: "cm", text: listsQuotes64k, iters: 120 },
    { name: "lists_quotes_64k_gfm", mode: "gfm", text: listsQuotes64k, iters: 120 },
    { name: "short_1k_gfm", mode: "gfm", text: short1k, iters: 3200 },
  ];
}

async function main() {
  const params = new URLSearchParams(location.search);
  const mode = params.get("mode") ?? "sample";
  const moduleName = params.get("module") ?? "html";
  const entry = MODULE_PATHS[moduleName];
  if (!entry) throw new Error(`unknown module: ${moduleName}`);

  const specResp = await fetch("/spec/spec.txt");
  if (!specResp.ok) throw new Error(`/spec/spec.txt: HTTP ${specResp.status}`);
  const specTxt = await specResp.text();
  const cases = buildCases(specTxt);

  const glue = await import(entry);
  await glue.default();
  const cmOpts = new glue.Options();
  const gfmOpts = new glue.Options();
  gfmOpts.enableBuiltin("gfm");

  try {
    if (mode === "parity") {
      const hashes = {};
      for (const c of cases) {
        const opts = c.mode === "gfm" ? gfmOpts : cmOpts;
        hashes[c.name] = sha256Hex(glue.renderHtmlWith(c.text, opts));
      }
      return { hashes, userAgent: navigator.userAgent };
    }

    const encoder = new TextEncoder();
    for (const c of cases) {
      const opts = c.mode === "gfm" ? gfmOpts : cmOpts;
      const warm = Math.max(8, Math.floor(c.iters / 2));
      for (let i = 0; i < warm; i += 1) glue.renderHtmlWith(c.text, opts);
    }

    const sample = {};
    const elapsed_ms = {};
    for (const c of cases) {
      const opts = c.mode === "gfm" ? gfmOpts : cmOpts;
      const bytes = encoder.encode(c.text).length;
      const t0 = performance.now();
      let acc = 0;
      for (let i = 0; i < c.iters; i += 1) {
        acc += glue.renderHtmlWith(c.text, opts).length;
      }
      const dtMs = performance.now() - t0;
      if (acc === 0) throw new Error(`empty output on ${c.name}`);
      elapsed_ms[c.name] = Number(dtMs.toFixed(3));
      sample[c.name] = ((bytes * c.iters) / (1024 * 1024)) / (dtMs / 1000);
    }
    return { sample, elapsed_ms };
  } finally {
    cmOpts.free();
    gfmOpts.free();
  }
}

main().then(
  (result) => {
    window.zmarkOutcome = { result };
  },
  (error) => {
    window.zmarkOutcome = { error: String(error?.stack ?? error) };
  },
);
