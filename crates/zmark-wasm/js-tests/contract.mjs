// The WebAssembly binding's contract test, independent of the runtime
// that runs it: the same byte-exact HTML, problem reporting, and error
// behavior the Rust tests (`crates/zmark-ffi/tests/safe.rs`) and the C
// test (`crates/zmark-ffi/c-tests/`) pin, asserted through the
// JavaScript glue so the bindings cannot quietly diverge.
//
// It uses no API of any one runtime: no file system, no network, no
// timers, no Node globals. Each driver loads the glue its own way,
// initializes it, reads the one conformance package the contract
// needs, and calls `runContract` (decision 0062):
//
// - Node: `node-tests/run.mjs`;
// - browsers, on the page and in a module Web Worker:
//   `tools/browser-tests/run.mjs` through Playwright;
// - Deno with no permissions: `tools/deno-tests/run.mjs`;
// - WebKit on Apple platforms: the Swift package's `ZMarkWebKitTests`.
//
// Each check reports one `ok - description` or `FAIL - description
// (why)` line through `log`.

/**
 * Runs every contract check.
 *
 * @param {object} glue The initialized glue module's namespace.
 * @param {{wikiLinks: {manifest: string, spec: string}}} files The
 *   conformance kit's `wiki-links` package, as text.
 * @param {(line: string) => void} log Receives one line per check.
 * @param {{module?: "full" | "html" | "html-simd"}} [which] Which module `glue` is:
 *   the full one (the default) or one of the page-load HTML modules (`html`
 *   or `html-simd`).
 * @returns {{checks: number, failures: string[]}}
 */
export function runContract(glue, files, log, { module = "full" } = {}) {
  const { Document, Options, render, renderHtml, renderHtmlWith, renderWith, version } = glue;
  const failures = [];
  let checks = 0;
  // The page-load HTML modules (`pkg/html/` and `pkg/html-simd/`, decisions
  // 0075 and 0104) leave out the full module's packages, exporters, host
  // extensions, legacy update, and persistent `IncrementalDoc` surface.
  const full = module === "full";

  function check(description, condition, why) {
    checks += 1;
    if (condition) {
      log(`ok - ${description}`);
    } else {
      const reason = why === undefined ? "" : ` (${why})`;
      log(`FAIL - ${description}${reason}`);
      failures.push(description);
    }
  }

  function deepEqual(actual, expected) {
    return JSON.stringify(actual) === JSON.stringify(expected);
  }


  check("the version reads", typeof version() === "string" && version().length > 0);

  // The HTML module has exactly the HTML surface: the full module's
  // other entry points are absent, not present and failing.
  const fullOnly = [
    glue.HostExtension,
    glue.UpdatedDocument,
    glue.IncrementalDoc,
    glue.IncrementalSnapshot,
    glue.applyHtmlPatches,
    render,
    renderWith,
    Document.prototype.update,
    Document.prototype.updateInPlace,
    Document.prototype.changedSpans,
    Document.prototype.changedSpansUtf16,
    Document.prototype.json,
    Document.prototype.mdast,
    Document.prototype.commonMark,
    Options.prototype.enablePackage,
    Options.prototype.enableHost,
  ];
  check(
    full ? "the full module has every entry point" : "the HTML module leaves out the full module's entry points",
    fullOnly.every((entry) => (typeof entry === "function") === full),
    fullOnly.map((entry) => typeof entry).join(","),
  );

  check(
    "a heading renders byte for byte",
    renderHtml("# hi\n") === "<h1>hi</h1>\n",
    JSON.stringify(renderHtml("# hi\n")),
  );

  check(
    "inline markup renders byte for byte",
    renderHtml("*a* **b** `c`\n") ===
      "<p><em>a</em> <strong>b</strong> <code>c</code></p>\n",
    JSON.stringify(renderHtml("*a* **b** `c`\n")),
  );

  check(
    "plain rendering leaves strikethrough literal",
    renderHtml("~~gone~~\n") === "<p>~~gone~~</p>\n",
    JSON.stringify(renderHtml("~~gone~~\n")),
  );

  const gfm = new Options();
  check(
    "an unknown extension throws with the valid names",
    (() => {
      try {
        new Options().enableBuiltin("nope");
        return false;
      } catch (error) {
        return (
          error instanceof Error &&
          error.message.startsWith("unknown extension `nope`")
        );
      }
    })(),
  );

  check(
    "enableBuiltin accepts a valid name twice",
    (() => {
      gfm.enableBuiltin("gfm");
      gfm.enableBuiltin("gfm");
      return true;
    })(),
  );

  check(
    "the gfm bundle enables strikethrough",
    renderHtmlWith("~~gone~~\n", gfm) === "<p><del>gone</del></p>\n",
    JSON.stringify(renderHtmlWith("~~gone~~\n", gfm)),
  );

  check(
    "a table renders byte for byte",
    renderHtmlWith("| a | b |\n| --- | --- |\n| 1 | 2 |\n", gfm) ===
      "<table>\n<thead>\n<tr>\n<th>a</th>\n<th>b</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</tbody>\n</table>\n",
    JSON.stringify(renderHtmlWith("| a | b |\n| --- | --- |\n| 1 | 2 |\n", gfm)),
  );

  check(
    "a tasklist item renders the checkbox",
    renderHtmlWith("- [x] done\n", gfm) ===
      '<ul>\n<li><input type="checkbox" checked="" disabled="" /> done</li>\n</ul>\n',
    JSON.stringify(renderHtmlWith("- [x] done\n", gfm)),
  );

  const document = Document.parseWith("~~x~~ [a][nope]\n", gfm);
  check(
    "the document keeps rendering the same bytes",
    document.html() === "<p><del>x</del> [a][nope]</p>\n" &&
      document.html() === document.html(),
    JSON.stringify(document.html()),
  );

  const problems = document.problems();
  // The problem's span is the paragraph's: its last content byte, before
  // the final newline — the reference rule core/tests/problems.rs pins.
  check(
    "one broken reference is one problem",
    problems.length === 1 &&
      problems[0].message ===
        "no link reference definition for 'nope'" &&
      problems[0].start === 0 &&
      problems[0].end === "~~x~~ [a][nope]".length,
    JSON.stringify(problems),
  );

  check(
    "a defined reference leaves no problems",
    Document.parse("[text][ref]\n\n[ref]: https://example.com/x\n", null).problems()
      .length === 0,
  );

  check(
    "a chain of broken groups reports each distinct label",
    deepEqual(
      Document.parse("[a][b][c]\n", null)
        .problems()
        .map((problem) => problem.message),
      [
        "no link reference definition for 'b'",
        "no link reference definition for 'c'",
      ],
    ),
  );

  check(
    "a NUL byte renders as the replacement character",
    renderHtml("a\u0000b\n") === "<p>a\uFFFDb</p>\n",
    JSON.stringify(renderHtml("a\u0000b\n")),
  );

  check(
    "an empty document parses and renders empty",
    Document.parse("", null).html() === "",
  );

  // ---------------------------------------------------------------------------
  // Host extensions: JavaScript callbacks through the safe module — the same
  // nine contract checks the Swift and Python bindings run, so the tier-3
  // surface is one contract reached three ways.
  // ---------------------------------------------------------------------------
  if (full) {
    const { HostExtension } = glue;

    const notes = new HostExtension({
      name: "notes",
      kinds: { note: { container: true, attrs: ["class"] } },
      hooks: {
        blockStartLook: (line) => line.startsWith(":::"),
        blockStart: (line) =>
          line.slice(3).trim() === "note"
            ? { consume: "whole_line", kind: "note", attrs: { class: "tip" } }
            : null,
        blockContinue: (line) =>
          line.trim() === ":::" ? { consume: "close_line" } : { consume: ["columns", 0] },
        render: (kind, attrs, children) =>
          kind === "note" && attrs.class === "tip"
            ? `<aside class="tip">${children}</aside>\n`
            : null,
      },
    });
    const notesOptions = new Options();
    notesOptions.enableHost(notes);
    check(
      "host extension renders a fenced block through the hooks",
      renderHtmlWith(":::note\nhello *world*\n:::\n", notesOptions) ===
        '<aside class="tip"><p>hello <em>world</em></p>\n</aside>\n',
      JSON.stringify(renderHtmlWith(":::note\nhello *world*\n:::\n", notesOptions)),
    );

    const signs = new HostExtension({
      name: "signs",
      kinds: { sign: { container: true } },
      hooks: {
        blockStart: (line) =>
          line.startsWith("%%%") ? { consume: "whole_line", kind: "sign" } : null,
        blockContinue: (line) =>
          line.startsWith("%%%") ? { consume: "close_line" } : { consume: ["columns", 0] },
        blockClose: () => '<hr class="sign">\n',
      },
    });
    const signsOptions = new Options();
    signsOptions.enableHost(signs);
    check(
      "host block close owns the whole output",
      renderHtmlWith("%%%\nhidden\n%%%\n", signsOptions) === '<hr class="sign">\n',
      JSON.stringify(renderHtmlWith("%%%\nhidden\n%%%\n", signsOptions)),
    );

    const todos = new HostExtension({
      name: "todos",
      hooks: {
        blockStartLook: (line) => line.startsWith("TODO: "),
        blockStart: (line) =>
          line.startsWith("TODO: ")
            ? { consume: ["claim", 6], kind: "", attrs: { "data-todo": true } }
            : null,
        renderOverride: (kind, attrs, children) => {
          if (kind !== "item" || attrs["data-todo"] !== true) return null;
          let html = '<div class="todo">';
          for (const piece of children) html += piece;
          return `${html}</div>`;
        },
      },
    });
    const todosOptions = new Options();
    todosOptions.enableHost(todos);
    check(
      "host claim renders through the override",
      renderHtmlWith("- TODO: buy milk\n", todosOptions) ===
        '<ul>\n<div class="todo">buy milk</div></ul>\n',
      JSON.stringify(renderHtmlWith("- TODO: buy milk\n", todosOptions)),
    );

    const checkClaim = new HostExtension({
      name: "check-claim",
      hooks: {
        blockStart: (line) =>
          line.startsWith("✓ ")
            ? { consume: ["claim", 4], attrs: { "data-checked": true } }
            : null,
        renderOverride: (kind, attrs, children) => {
          if (kind !== "item" || attrs["data-checked"] !== true) return null;
          return `<li class="checked">${children.join("")}</li>\n`;
        },
      },
    });
    const checkClaimOptions = new Options();
    checkClaimOptions.enableHost(checkClaim);
    check(
      "host claim omits kind and consumes UTF-8 bytes",
      renderHtmlWith("- ✓ rest\n", checkClaimOptions) ===
        '<ul>\n<li class="checked">rest</li>\n</ul>\n',
      JSON.stringify(renderHtmlWith("- ✓ rest\n", checkClaimOptions)),
    );

    const marks = new HostExtension({
      name: "marks",
      kinds: { mark: { inline_text: true } },
      triggers: ["="],
      hooks: {
        inlineTrigger: () => "mark",
        render: (kind, attrs, children) =>
          kind === "mark" ? `<mark>${children}</mark>` : null,
      },
    });
    const marksOptions = new Options();
    marksOptions.enableHost(marks);
    check(
      "host inline trigger tags and renders a run",
      renderHtmlWith("a ==bold== b\n", marksOptions) === "<p>a <mark>bold</mark> b</p>\n",
      JSON.stringify(renderHtmlWith("a ==bold== b\n", marksOptions)),
    );
    check(
      "an unmatched trigger run stays text",
      renderHtmlWith("a ==x b\n", marksOptions) === "<p>a ==x b</p>\n",
      JSON.stringify(renderHtmlWith("a ==x b\n", marksOptions)),
    );

    const refs = new HostExtension({
      name: "refs",
      kinds: { "note-ref": { inline_text: true } },
      hooks: {
        inlineBracket: (content) =>
          content === "note" ? { kind: "note-ref", end: 4294967295, attrs: {} } : null,
        render: (kind, attrs, children) =>
          kind === "note-ref" ? '<a class="note-ref">' + children + "</a>" : null,
      },
    });
    const refsOptions = new Options();
    refsOptions.enableHost(refs);
    check(
      "host bracket claims an unmatched group",
      renderHtmlWith("see [note] here\n", refsOptions) ===
        '<p>see <a class="note-ref">note</a> here</p>\n',
      JSON.stringify(renderHtmlWith("see [note] here\n", refsOptions)),
    );

    const zones = new HostExtension({
      name: "zones",
      hooks: { postProcess: (text) => text.replaceAll("GMT", "UTC") },
    });
    const zonesOptions = new Options();
    zonesOptions.enableHost(zones);
    const zonesSource = "Time GMT, see `GMT` code\n\n    GMT in code\n";
    check(
      "host post-process rewrites text but not code",
      renderHtmlWith(zonesSource, zonesOptions) ===
        "<p>Time UTC, see <code>GMT</code> code</p>\n<pre><code>GMT in code\n</code></pre>\n",
      JSON.stringify(renderHtmlWith(zonesSource, zonesOptions)),
    );

    const boom = new HostExtension({
      name: "boom",
      hooks: {
        postProcess: () => {
          throw new Error("host callback exploded");
        },
      },
    });
    const boomOptions = new Options();
    boomOptions.enableHost(boom);
    const boomDocument = Document.parseWith("hello GMT\n", boomOptions);
    check(
      "a failing host hook declines the parse",
      boomDocument.html() === "<p>hello GMT</p>\n",
      JSON.stringify(boomDocument.html()),
    );
    const boomProblems = boomDocument.problems();
    check(
      "a failing host hook latches one problem",
      boomProblems.length === 1,
      JSON.stringify(boomProblems),
    );
    check(
      "the latched message names the extension and the error",
      boomProblems[0].message === "extension 'boom': Error: host callback exploded",
      JSON.stringify(boomProblems[0].message),
    );
    check("host errors carry no span", boomProblems[0].start === 0);

    const rejects = (spec, within) => {
      const options = new Options();
      try {
        options.enableHost(new HostExtension(spec));
        return false;
      } catch (error) {
        return String(error.message).includes(within);
      }
    };
    const manyTriggers = [];
    for (let code = 33; manyTriggers.length < 33 && code < 127; code += 1) {
      const text = String.fromCharCode(code);
      if (!"\\`&<*_[]!".includes(text)) manyTriggers.push(text);
    }
    check(
      "host extension validation rejects bad declared data",
      rejects({ name: "Bad Name" }, "host extension:") &&
        rejects({ name: "tables" }, "reserved for a built-in") &&
        rejects({ name: "ok", kinds: { Nope: {} } }, 'host extension kind "Nope":') &&
        rejects(
          { name: "ok", kinds: { fine: { attrs: ["bad name"] } } },
          'attribute "bad name":',
        ) &&
        rejects({ name: "ok", triggers: manyTriggers }, "host extension triggers:"),
    );

    const dupOptions = new Options();
    dupOptions.enableHost(new HostExtension({ name: "dup" }));
    let dupRejected = false;
    try {
      dupOptions.enableHost(new HostExtension({ name: "dup" }));
    } catch (error) {
      dupRejected = String(error.message).includes("already registered");
    }
    check("a duplicate host extension name is rejected", dupRejected);

    // The generic hooks (decision 0061): a trigger claims a whole span,
    // renderKind renders core and extension kinds or declines, the begin
    // and suffix hooks bracket every render, and an extension claims a
    // front matter delimiter. Offsets cross in UTF-16 code units.
    const collected = [];
    const site = new HostExtension({
      name: "site",
      kinds: { variable: ["name"] },
      triggers: ["{"],
      frontMatter: "+++",
      renderKinds: ["variable", "link", "paragraph"],
      hooks: {
        inlineTrigger: (line, column) => {
          const rest = line.slice(column);
          const end = rest.indexOf("}}");
          if (!rest.startsWith("{{") || end < 0) return null;
          return { kind: "variable", take: end + 2, attrs: { name: rest.slice(2, end) } };
        },
        renderKind: (kind, attrs, children) => {
          if (kind === "variable") {
            collected.push(attrs.name);
            return `<var>${attrs.name}</var>`;
          }
          if (kind === "link" && attrs.destination.endsWith(".md")) {
            const text = children.map(([, html]) => html).join("");
            return `<a href="/p/${attrs.destination.slice(0, -3)}">${text}</a>`;
          }
          if (kind === "paragraph" && children.length === 1) {
            const [childKind, html] = children[0];
            if (childKind === "text" && html.startsWith("/")) {
              return `<div data-embed="${html}"></div>\n`;
            }
          }
          return null;
        },
        beginRender: () => {
          collected.length = 0;
        },
        documentSuffix: () => (collected.length ? `<!-- ${collected.length} -->\n` : null),
      },
    });
    const siteOptions = new Options();
    siteOptions.enableHost(site);
    const siteSource =
      "+++\na = 1\n+++\nHi 😀 {{usér}} [a](x.md) [b](y.html) {{site}}\n\n/Folder/Doc\n";
    const siteExpected =
      '<p>Hi 😀 <var>usér</var> <a href="/p/x">a</a> <a href="y.html">b</a> ' +
      '<var>site</var></p>\n<div data-embed="/Folder/Doc"></div>\n<!-- 2 -->\n';
    for (const round of [1, 2]) {
      const html = renderHtmlWith(siteSource, siteOptions);
      check(
        `one host extension uses every generic hook (render ${round})`,
        html === siteExpected,
        JSON.stringify(html),
      );
    }
    check(
      "the suffix declines when nothing was collected",
      renderHtmlWith("plain {x}\n", siteOptions) === "<p>plain {x}</p>\n",
      JSON.stringify(renderHtmlWith("plain {x}\n", siteOptions)),
    );
    for (const bad of [{ renderKinds: ["Link"] }, { renderKinds: ["document"] }, { frontMatter: "- -" }]) {
      let refused = false;
      try {
        new Options().enableHost(
          new HostExtension({ name: "bad", ...bad, hooks: { renderKind: () => null } }),
        );
      } catch {
        refused = true;
      }
      check(`invalid generic-hook data is refused: ${JSON.stringify(bad)}`, refused);
    }

    // A trigger opens a bracket whose content spans lines and keeps
    // its inline markup (decision 0082); `open` counts UTF-16 units.
    const inlineNotes = new HostExtension({
      name: "inline-notes",
      kinds: { note: [] },
      triggers: ["^"],
      renderKinds: ["note"],
      hooks: {
        inlineTrigger: (line, column) =>
          line.startsWith("^[", column) ? { kind: "note", open: 2 } : null,
        renderKind: (kind, attrs, children) =>
          `<aside>${children.map(([, html]) => html).join("")}</aside>`,
      },
    });
    const inlineNotesOptions = new Options();
    inlineNotesOptions.enableHost(inlineNotes);
    const notesHtml = renderHtmlWith("😀 ^[line one\nline two *em* [^1]] here\n", inlineNotesOptions);
    check(
      "a trigger's bracket keeps inline children across lines",
      notesHtml === "<p>😀 <aside>line one\nline two <em>em</em> [^1]</aside> here</p>\n",
      JSON.stringify(notesHtml),
    );
    let bothRefused = false;
    try {
      const both = new Options();
      both.enableHost(
        new HostExtension({
          name: "both",
          kinds: { note: [] },
          triggers: ["^"],
          hooks: { inlineTrigger: () => ({ kind: "note", open: 2, take: 2 }) },
        }),
      );
      const document = Document.parseWith("^[a]\n", both);
      bothRefused = document.problems().some((problem) => /both `take` and `open`/.test(problem.message));
    } catch (error) {
      bothRefused = /both `take` and `open`/.test(String(error));
    }
    check("a trigger claim with both take and open is refused", bothRefused);

    // A trigger that declines leaves emphasis around its byte as plain
    // CommonMark has it (decision 0083).
    const declining = new Options();
    declining.enableHost(
      new HostExtension({ name: "declines", triggers: ["^", "$"], hooks: { inlineTrigger: () => null } }),
    );
    const declinedHtml = renderHtmlWith("_a ^_ b and *c $* d\n", declining);
    check(
      "a declined trigger keeps plain emphasis flanking",
      declinedHtml === "<p><em>a ^</em> b and <em>c $</em> d</p>\n",
      JSON.stringify(declinedHtml),
    );

    // What a step over the whole rendered document needs (decision
    // 0081): each node's span in UTF-16 code units, slots a hook leaves
    // that fillSlot fills once the render is over, and a render started
    // from inside a hook, with other options or the same ones.
    const spanSource = "ü 😀 `x`\n\n# Café {{name}} #\n";
    const spans = [];
    const spanOptions = new Options();
    spanOptions.enableHost(
      new HostExtension({
        name: "spans",
        renderKinds: ["code_span", "heading"],
        hooks: {
          renderKind: (kind, attrs, children, [start, end]) => {
            spans.push([kind, spanSource.slice(start, end)]);
            return null;
          },
        },
      }),
    );
    renderHtmlWith(spanSource, spanOptions);
    check(
      "renderKind gets each node's span in UTF-16 code units",
      deepEqual(spans, [
        ["code_span", "`x`"],
        ["heading", "# Café {{name}} #"],
      ]),
      JSON.stringify(spans),
    );

    let counted = 0;
    const countOptions = new Options();
    countOptions.enableHost(
      new HostExtension({
        name: "count",
        renderKinds: ["code_span"],
        hooks: {
          renderKind: () => {
            counted += 1;
            return `${counted}/\u0000of\u0000`;
          },
          beginRender: () => {
            counted = 0;
          },
          fillSlot: (key) => (key === "of" ? String(counted) : null),
        },
      }),
    );
    const countHtml = renderHtmlWith("`a` `b`\n\n`c`\n", countOptions);
    check(
      "slots are filled once the render is over",
      countHtml === "<p>1/3 2/3</p>\n<p>3/3</p>\n",
      JSON.stringify(countHtml),
    );

    const innerOptions = new Options();
    innerOptions.enableBuiltin("strikethrough");
    const embedOptions = new Options();
    embedOptions.enableHost(
      new HostExtension({
        name: "embed",
        renderKinds: ["paragraph"],
        hooks: {
          renderKind: (kind, attrs, children) => {
            if (!deepEqual(children, [["text", "/embed"]])) return null;
            const embedded = Document.parseWith("~~x~~ /embed\n", innerOptions).html();
            const again = renderHtmlWith("*same options*\n", embedOptions);
            return `<section>${embedded}${again}</section>\n`;
          },
        },
      }),
    );
    const embedHtml = renderHtmlWith("/embed\n", embedOptions);
    check(
      "a hook renders another document, with other options or its own",
      embedHtml ===
        "<section><p><del>x</del> /embed</p>\n<p><em>same options</em></p>\n</section>\n",
      JSON.stringify(embedHtml),
    );
  }

  // ---------------------------------------------------------------------------
  // Updates: an editor's edit sequence through `update`, checked against
  // fresh parses — the same value-identity contract the Rust suite
  // (`crates/zmark-ffi/tests/update.rs`) and the C test pin, driven
  // here through the wasm binding.
  // ---------------------------------------------------------------------------
  if (full) {
    const { UpdatedDocument } = glue;

    // A three-paragraph source; the sequence edits every paragraph in
    // turn, then appends two, then shrinks back. Each step compares the
    // updated document against a fresh parse of the same source (HTML
    // and problems must be identical), and records the reported spans.
    const sequence = [
      ["one\n\ntwo\n\nthree\n", "one\n\nTWO!\n\nthree\n", "para two replaced"],
      ["one\n\nTWO!\n\nthree\n", "one\n\nTWO!\n\nthree\n\nfour\n\nfive\n", "two paragraphs appended"],
      ["one\n\nTWO!\n\nthree\n\nfour\n\nfive\n", "TWO!\n", "shrunk to one paragraph"],
      ["TWO!\n", "TWO!\n", "identical source"],
    ];

    let document = Document.parse(sequence[0][0]);
    const stepSpans = [];
    let allIdentical = true;
    for (const [, edited] of sequence) {
      const updated = document.update(edited);
      const fresh = Document.parse(edited);
      const sameHtml = updated.html() === fresh.html();
      const sameProblems = deepEqual(
        updated.problems().map((problem) => [problem.message, problem.start, problem.end]),
        fresh.problems().map((problem) => [problem.message, problem.start, problem.end]),
      );
      if (!sameHtml || !sameProblems) {
        allIdentical = false;
        log(`  update vs fresh: html ${updated.html()} vs ${fresh.html()}`);
      }
      const flat = Array.from(updated.changedSpans());
      stepSpans.push(flat);
      document = updated;
    }

    check(
      "an edit sequence matches fresh parses at every step",
      allIdentical,
      "html or problems diverged from a full parse",
    );

    const [editSpans, appendSpans, shrinkSpans, identicalSpans] = stepSpans;
    const covers = (flat, start, end) =>
      flat.some((value, index) =>
        index % 2 === 0 && value <= start && flat[index + 1] >= end,
      );
    const inBounds = (flat, sourceLength) =>
      flat.every((value, index) =>
        index % 2 === 1 ? value <= sourceLength : value <= flat[index + 1],
      );

    // "two" -> "TWO!": the edited bytes lie inside the reported span,
    // which lies inside the source (the window is block-granular).
    check(
      "the mid-document edit reports a span covering the edit",
      covers(editSpans, 6, 9) && inBounds(editSpans, "one\n\nTWO!\n\nthree\n".length),
      JSON.stringify(editSpans),
    );

    // The appended paragraphs are inside the window either way; the
    // invariant is coverage plus bounds.
    const appended = "one\n\nTWO!\n\nthree\n\nfour\n\nfive\n";
    check(
      "the append reports a span covering the new tail",
      appendSpans.length > 0 && inBounds(appendSpans, appended.length),
      JSON.stringify(appendSpans),
    );

    // The shrink must still produce the right document (checked above);
    // its span list is nonempty because the source changed.
    check(
      "the shrink reports at least one span",
      shrinkSpans.length > 0,
      JSON.stringify(shrinkSpans),
    );

    // The identical source reports nothing changed.
    check(
      "an identical source reports no changed spans",
      identicalSpans.length === 0,
      JSON.stringify(identicalSpans),
    );

    // The returned object is an UpdatedDocument and keeps updating.
    check(
      "update returns an UpdatedDocument that chains",
      document instanceof UpdatedDocument &&
        document.update("TWO!\n\nand more\n").html() ===
          Document.parse("TWO!\n\nand more\n").html(),
    );

    // A fresh-parse document can update too, and spans report through
    // both entry points identically.
    const fromParse = Document.parse("alpha\n\nbeta\n").update("alpha\n\nBETA\n");
    const fromUpdated = Document.parse("alpha\n\nbeta\n\n")
      .update("alpha\n\nbeta\n\n") // identical: nothing changed
      .update("alpha\n\nBETA\n");
    check(
      "span reports agree from parse and update entry points",
      Array.from(fromParse.changedSpans()).join(",") ===
        Array.from(fromUpdated.changedSpans()).join(","),
      `${JSON.stringify(Array.from(fromParse.changedSpans()))} vs ${JSON.stringify(
        Array.from(fromUpdated.changedSpans()),
      )}`,
    );
    // UTF-16 spans index the new source the way JS strings do: an edit
    // after a character outside the BMP lands on the same text.
    const wide = Document.parse("😀 one\n\ntwo\n").update("😀 one\n\nTWO\n");
    const edited = "😀 one\n\nTWO\n";
    const units = Array.from(wide.changedSpansUtf16());
    const bytes = Array.from(wide.changedSpans());
    check(
      "UTF-16 change spans index the JS string",
      units.length === 2 &&
        edited.slice(units[0], units[1]).includes("TWO") &&
        units[0] === bytes[0] - 2 &&
        units[1] === bytes[1] - 2,
      `${JSON.stringify(units)} vs bytes ${JSON.stringify(bytes)}`,
    );
  }

  // The raw HTML policy and the limits (decision 0054).
  {
    check(
      "raw HTML passes through by default",
      renderHtml("a <b>c</b>\n") === "<p>a <b>c</b></p>\n",
    );

    const escape = new Options();
    escape.setRawHtml("escape");
    const escaped = renderHtmlWith("a <b>c</b>\n", escape);
    check(
      "escape renders raw HTML as text",
      escaped === "<p>a &lt;b&gt;c&lt;/b&gt;</p>\n",
      JSON.stringify(escaped),
    );

    const omit = new Options();
    omit.setRawHtml("omit");
    const omitted = renderHtmlWith("<div>\nx\n</div>\n", omit);
    check(
      "omit replaces raw HTML with a comment",
      omitted === "<!-- raw HTML omitted -->\n",
      JSON.stringify(omitted),
    );

    let policyError = "";
    try {
      new Options().setRawHtml("strip");
    } catch (error) {
      policyError = String(error);
    }
    check(
      "an unknown policy lists the valid policies",
      policyError.includes("allow, escape, omit"),
      policyError,
    );

    const safe = Options.safe();
    const deep = renderHtmlWith(">".repeat(101) + " x\n", safe);
    check(
      "the safe preset limits nesting to 100",
      deep.split("<blockquote>").length - 1 === 100 && deep.includes("<p>&gt; x</p>"),
    );
    check(
      "the safe preset omits raw HTML",
      renderHtmlWith("<i>x</i>\n", safe) ===
        "<p><!-- raw HTML omitted -->x<!-- raw HTML omitted --></p>\n",
    );

    const nesting = new Options();
    nesting.setMaxNesting(1);
    check(
      "a marker past the nesting limit stays text",
      renderHtmlWith("> > x\n", nesting) ===
        "<blockquote>\n<p>&gt; x</p>\n</blockquote>\n",
    );

    const small = new Options();
    small.setMaxInputBytes(4);
    check("a source within the size limit renders", renderHtmlWith("abc\n", small) === "<p>abc</p>\n");
    let sizeError = "";
    try {
      renderHtmlWith("abcd\n", small);
    } catch (error) {
      sizeError = String(error);
    }
    check(
      "the size limit refuses a longer source",
      sizeError.includes("over the limit of 4 bytes"),
      sizeError,
    );
    let documentRefused = false;
    try {
      Document.parseWith("abcd\n", small);
    } catch {
      documentRefused = true;
    }
    check("Document.parseWith honors the size limit", documentRefused);
  }

  // Portable extensions (decision 0059): a declarative package from
  // memory, extension options reaching a host extension's init, and the
  // incremental class a host extension declares.
  if (full) {
    const { HostExtension } = glue;
    const { manifest, spec } = files.wikiLinks;
    const options = new Options();
    options.enablePackage(manifest, spec);
    check(
      "a package from memory renders",
      renderHtmlWith("[[Page]]\n", options) ===
        '<p><a href="Page" class="wikilink">Page</a></p>\n',
    );
    let duplicate = "";
    try {
      options.enablePackage(manifest, spec);
    } catch (error) {
      duplicate = String(error);
    }
    check("a second load is refused", duplicate.includes("already registered"), duplicate);
    let invalid = "";
    try {
      new Options().enablePackage("[extension]\n", "# spec\n");
    } catch (error) {
      invalid = String(error);
    }
    check("an invalid manifest reports the loader's message", invalid.includes("extension."), invalid);

    const seen = [];
    const labels = new HostExtension({
      name: "labels",
      options: { label: "bar", strict: false, ratio: 0.5 },
      incremental: "block_local_pass",
      hooks: {
        init: (values) => seen.push(values),
        postProcess: (text) => text.replace("foo", seen.at(-1).label),
      },
    });
    const hosted = new Options();
    hosted.enableHost(labels);
    check("init receives the defaults", renderHtmlWith("foo\n", hosted) === "<p>bar</p>\n");
    check(
      "the defaults arrive as an object",
      deepEqual(seen.at(-1), { label: "bar", strict: false, ratio: 0.5 }),
      JSON.stringify(seen.at(-1)),
    );
    hosted.setExtensionOption("labels", "label", "qux");
    hosted.setExtensionOption("labels", "strict", true);
    check("init receives the value set", renderHtmlWith("foo\n", hosted) === "<p>qux</p>\n");
    let wrongType = "";
    try {
      hosted.setExtensionOption("labels", "strict", "yes");
    } catch (error) {
      wrongType = String(error);
    }
    check("a value of another type is refused", wrongType.includes("is a bool, not a string"), wrongType);
    const old = "foo one\n\nfoo two\n";
    const edited = "foo one\n\nfoo two and foo\n";
    const updated = Document.parseWith(old, hosted).update(edited);
    check(
      "an update with a block-local host extension matches a full parse",
      updated.html() === Document.parseWith(edited, hosted).html(),
    );
    let badClass = "";
    try {
      new HostExtension({ name: "bad", incremental: "sometimes" });
    } catch (error) {
      badClass = String(error);
    }
    check("an unknown incremental class is refused", badClass.includes("incremental"), badClass);
  }

  // Every output format (decision 0060): the JSON tree, mdast and the
  // CommonMark writer, through a document and in one call; the
  // cross-binding suite compares them byte for byte with the core.
  if (full) {
    const source = "# Hi\n\n*a*  b\n";
    const document = Document.parse(source);
    check("commonMark() writes normalized Markdown", document.commonMark() === "# Hi\n\n*a*  b\n", document.commonMark());
    const tree = document.json();
    check("json() is compact by default", tree.startsWith("{") && !tree.includes("\n"), tree.slice(0, 60));
    check("json(true) is indented", document.json(true).includes("\n  "));
    check("json() parses as the tree format", JSON.parse(tree).format === "zmark/tree@1", tree.slice(0, 80));
    const mdast = document.mdast();
    check("mdast() is the unist root", JSON.parse(mdast).type === "root", mdast.slice(0, 60));
    check("mdast(true) is indented", document.mdast(true).includes("\n  "));
    check("render() matches the document's html", render(source, "html") === document.html());
    check("render() matches the document's json", render(source, "json", true) === document.json(true));
    check("render() matches the document's mdast", render(source, "mdast") === mdast);
    check("render() matches commonMark()", render(source, "commonmark") === document.commonMark());
    const gfm = new Options();
    gfm.enableBuiltin("gfm");
    check(
      "renderWith() takes options",
      renderWith("~~x~~\n", "html", gfm) === "<p><del>x</del></p>\n",
    );
    check("the options stay usable after renderWith()", renderHtmlWith("~~y~~\n", gfm) === "<p><del>y</del></p>\n");
    let badFormat = "";
    try {
      render(source, "pdf");
    } catch (error) {
      badFormat = String(error);
    }
    check("an unknown format is refused", badFormat.includes("unknown format"), badFormat);
    const edited = "# Hi\n\n*a*  c\n";
    const updated = document.update(edited);
    const fresh = Document.parse(edited);
    check(
      "an updated document renders every format like a fresh parse",
      updated.json() === fresh.json() && updated.mdast() === fresh.mdast() && updated.commonMark() === fresh.commonMark(),
    );
  }

  // Built-in extension options: heading and footnote id prefixes.
  {
  const prefixed = new Options();
  prefixed.enableBuiltin("heading_identifiers");
  prefixed.enableBuiltin("footnotes");
  prefixed.setExtensionOption("heading_identifiers", "id_prefix", "user-content-");
  prefixed.setExtensionOption("footnotes", "id_prefix", "user-content-");
  const prefixedHtml = renderHtmlWith("# Hi\n\nA[^1]\n\n[^1]: n\n", prefixed);
  check(
    "heading and footnote ids take a prefix",
    prefixedHtml.includes('<h1 id="user-content-hi">') &&
      prefixedHtml.includes('href="#user-content-fn-1"') &&
      prefixedHtml.includes('id="user-content-fn-1"'),
    JSON.stringify(prefixedHtml),
  );
  }

  // A highlighter callback (decision 0060): a page highlights fenced code
  // with its own highlighter.
  {
    const options = new Options();
    const calls = [];
    options.setHighlighter((code, language) => {
      calls.push(language);
      if (language === "boom") throw new Error("highlighter exploded");
      if (language !== "js") return null;
      return `<span class="kw">${code.trimEnd()}</span>`;
    });
    const html = renderHtmlWith("```js\nlet a\n```\n\n```text\n<x>\n```\n", options);
    check(
      "a fenced block is highlighted through the callback",
      html === '<pre><code class="language-js"><span class="kw">let a</span></code></pre>\n<pre><code class="language-text">&lt;x&gt;\n</code></pre>\n',
      html,
    );
    check("only fenced blocks with a language reach the callback", calls.join(",") === "js,text", calls.join(","));
    const failing = Document.parseWith("```boom\nx\n```\n", options);
    const plain = failing.html();
    check(
      "a throwing highlighter renders plain code",
      plain === '<pre><code class="language-boom">x\n</code></pre>\n',
      plain,
    );
    const messages = failing.problems().map((problem) => problem.message);
    check(
      "a throwing highlighter is reported as a problem",
      messages.length === 1 && messages[0].includes("highlighter") && messages[0].includes("exploded"),
      messages.join(" | "),
    );
    // "let a\n" is 6 bytes, and "é" is two bytes of UTF-8.
    options.setMaxHighlightBytes(6);
    const budget = renderHtmlWith("```js\nlet a\n```\n\n```js\nlet é\n```\n", options);
    check(
      "a block over the highlight budget is plain and never offered",
      budget === '<pre><code class="language-js"><span class="kw">let a</span></code></pre>\n<pre><code class="language-js">let é\n</code></pre>\n' &&
        calls.join(",") === "js,text,boom,js",
      `${budget} ${calls.join(",")}`,
    );
    options.setHighlighter(() => 42);
    const wrong = Document.parseWith("```js\nx\n```\n", options);
    wrong.html();
    check(
      "a highlighter returning a non-string is reported",
      wrong.problems().some((problem) => problem.message.includes("must return a string")),
    );
  }

  // Strict safe-integer validation and saturation for Options numeric limit
  // setters across all three bundles (./, ./html, ./html-simd).
  {
    const badLimits = [
      ["NaN", NaN],
      ["-1", -1],
      ["-100", -100],
      ["1.5", 1.5],
      ["Infinity", Infinity],
      ["-Infinity", -Infinity],
      ["2**53", Number.MAX_SAFE_INTEGER + 1],
      ["1e20", 1e20],
      ['"4"', "4"],
      ['""', ""],
      ["null", null],
      ["undefined", undefined],
      ["true", true],
      ["false", false],
      ["{}", {}],
      ["[]", []],
      ["new Number(4)", new Number(4)],
    ];
    if (typeof BigInt === "function") {
      badLimits.push(["1n", BigInt(1)]);
    }

    const expectThrowsError = (fn) => {
      try {
        fn();
        return false;
      } catch (error) {
        return error instanceof Error;
      }
    };

    // Valid values (4, 0, -0) return undefined and enforce their limits.
    {
      const opts = new Options();
      check("setMaxInputBytes(4) returns undefined", opts.setMaxInputBytes(4) === undefined);
      check("setMaxInputBytes(4) allows 4-byte input", renderHtmlWith("abc\n", opts) === "<p>abc</p>\n");
      check("setMaxInputBytes(4) rejects 5-byte input", expectThrowsError(() => renderHtmlWith("abcd\n", opts)));
      for (const [label, zero] of [["0", 0], ["-0", -0]]) {
        check(`setMaxInputBytes(${label}) returns undefined`, opts.setMaxInputBytes(zero) === undefined);
        check(`setMaxInputBytes(${label}) allows empty input`, renderHtmlWith("", opts) === "");
        check(
          `setMaxInputBytes(${label}) rejects non-empty input`,
          expectThrowsError(() => renderHtmlWith("a", opts)),
        );
      }
      opts.free();
    }

    {
      const opts = new Options();
      check("setMaxNesting(4) returns undefined", opts.setMaxNesting(4) === undefined);
      check(
        "setMaxNesting(4) allows 2 nested blockquotes",
        renderHtmlWith("> > x\n", opts) ===
          "<blockquote>\n<blockquote>\n<p>x</p>\n</blockquote>\n</blockquote>\n",
      );
      for (const [label, zero] of [["0", 0], ["-0", -0]]) {
        check(`setMaxNesting(${label}) returns undefined`, opts.setMaxNesting(zero) === undefined);
        check(
          `setMaxNesting(${label}) leaves blockquote marker as text`,
          renderHtmlWith("> x\n", opts) === "<p>&gt; x</p>\n",
        );
      }
      opts.free();
    }

    {
      let hlCalls = 0;
      const opts = new Options();
      opts.setHighlighter((code, lang) => {
        hlCalls += 1;
        return lang === "js" ? `<em>${code}</em>` : null;
      });
      check("setMaxHighlightBytes(4) returns undefined", opts.setMaxHighlightBytes(4) === undefined);
      check(
        "setMaxHighlightBytes(4) highlights 2-byte block",
        renderHtmlWith("```js\nx\n```\n", opts) ===
          '<pre><code class="language-js"><em>x\n</em></code></pre>\n' && hlCalls === 1,
      );
      for (const [label, zero] of [["0", 0], ["-0", -0]]) {
        const before = hlCalls;
        check(`setMaxHighlightBytes(${label}) returns undefined`, opts.setMaxHighlightBytes(zero) === undefined);
        check(
          `setMaxHighlightBytes(${label}) skips highlighter for non-empty block`,
          renderHtmlWith("```js\nx\n```\n", opts) ===
            '<pre><code class="language-js">x\n</code></pre>\n' && hlCalls === before,
        );
      }
      opts.free();
    }

    // Saturation above 2^32 - 1 (no modulo-2^32 wrap on wasm32).
    {
      const inputOpts = new Options();
      let inputSatOk = true;
      for (const val of [2 ** 32, 2 ** 32 + 4, 1e12, Number.MAX_SAFE_INTEGER]) {
        if (inputOpts.setMaxInputBytes(val) !== undefined) inputSatOk = false;
        if (renderHtmlWith("abcdefgh", inputOpts) !== "<p>abcdefgh</p>\n") inputSatOk = false;
      }
      check(
        "setMaxInputBytes saturates safe integers above u32::MAX without wrapping",
        inputSatOk,
      );
      inputOpts.free();

      const nestOpts = new Options();
      let nestSatOk = true;
      for (const val of [2 ** 32, 2 ** 32 + 1, 1e12, Number.MAX_SAFE_INTEGER]) {
        if (nestOpts.setMaxNesting(val) !== undefined) nestSatOk = false;
        if (
          renderHtmlWith("> > x\n", nestOpts) !==
          "<blockquote>\n<blockquote>\n<p>x</p>\n</blockquote>\n</blockquote>\n"
        ) {
          nestSatOk = false;
        }
      }
      check(
        "setMaxNesting saturates safe integers above u32::MAX without wrapping",
        nestSatOk,
      );
      nestOpts.free();

      let hlSatCalls = 0;
      const hlOpts = new Options();
      hlOpts.setHighlighter((code, lang) => {
        hlSatCalls += 1;
        return lang === "js" ? `<em>${code}</em>` : null;
      });
      let hlSatOk = true;
      for (const val of [2 ** 32, 2 ** 32 + 4, 1e12, Number.MAX_SAFE_INTEGER]) {
        const before = hlSatCalls;
        if (hlOpts.setMaxHighlightBytes(val) !== undefined) hlSatOk = false;
        if (
          renderHtmlWith("```js\nabcdefg\n```\n", hlOpts) !==
            '<pre><code class="language-js"><em>abcdefg\n</em></code></pre>\n' ||
          hlSatCalls !== before + 1
        ) {
          hlSatOk = false;
        }
      }
      check(
        "setMaxHighlightBytes saturates safe integers above u32::MAX without wrapping",
        hlSatOk,
      );
      hlOpts.free();
    }

    // Invalid inputs throw Error and leave the previously configured limit intact.
    {
      const inputOpts = new Options();
      inputOpts.setMaxInputBytes(4);
      const inputFailures = [];
      for (const [label, bad] of badLimits) {
        if (!expectThrowsError(() => inputOpts.setMaxInputBytes(bad))) {
          inputFailures.push(`${label}:did-not-throw`);
          continue;
        }
        if (
          renderHtmlWith("abc\n", inputOpts) !== "<p>abc</p>\n" ||
          !expectThrowsError(() => renderHtmlWith("abcd\n", inputOpts))
        ) {
          inputFailures.push(`${label}:mutated-limit`);
        }
      }
      check(
        "setMaxInputBytes rejects invalid values and preserves prior limit",
        inputFailures.length === 0,
        inputFailures.join(", "),
      );
      inputOpts.free();

      const nestOpts = new Options();
      nestOpts.setMaxNesting(1);
      const nestFailures = [];
      for (const [label, bad] of badLimits) {
        if (!expectThrowsError(() => nestOpts.setMaxNesting(bad))) {
          nestFailures.push(`${label}:did-not-throw`);
          continue;
        }
        if (
          renderHtmlWith("> > x\n", nestOpts) !==
          "<blockquote>\n<p>&gt; x</p>\n</blockquote>\n"
        ) {
          nestFailures.push(`${label}:mutated-limit`);
        }
      }
      check(
        "setMaxNesting rejects invalid values and preserves prior limit",
        nestFailures.length === 0,
        nestFailures.join(", "),
      );
      nestOpts.free();

      let hlBadCalls = 0;
      const hlOpts = new Options();
      hlOpts.setHighlighter((code, lang) => {
        hlBadCalls += 1;
        return lang === "js" ? `<em>${code}</em>` : null;
      });
      hlOpts.setMaxHighlightBytes(6);
      const hlFailures = [];
      for (const [label, bad] of badLimits) {
        if (!expectThrowsError(() => hlOpts.setMaxHighlightBytes(bad))) {
          hlFailures.push(`${label}:did-not-throw`);
          continue;
        }
        const before = hlBadCalls;
        const okOut = renderHtmlWith("```js\nlet a\n```\n", hlOpts);
        const overOut = renderHtmlWith("```js\nlet é\n```\n", hlOpts);
        if (
          okOut !== '<pre><code class="language-js"><em>let a\n</em></code></pre>\n' ||
          overOut !== '<pre><code class="language-js">let é\n</code></pre>\n' ||
          hlBadCalls !== before + 1
        ) {
          hlFailures.push(`${label}:mutated-limit`);
        }
      }
      check(
        "setMaxHighlightBytes rejects invalid values and preserves prior limit",
        hlFailures.length === 0,
        hlFailures.join(", "),
      );
      hlOpts.free();
    }
  }

  // Trigger window cap (decision 0094), alternating trigger hooks on
  // one line, symmetric package conflicts, and incremental update error
  // preservation.
  if (full) {
    const { HostExtension } = glue;

    // 4 KiB trigger window on each side.
    const seen = [];
    const winOpts = new Options();
    winOpts.enableHost(
      new HostExtension({
        name: "win-cap",
        triggers: ["$"],
        hooks: {
          inlineTrigger: (line, col) => {
            seen.push([line.length, col, line[col]]);
            return null;
          },
        },
      }),
    );
    renderHtmlWith("a".repeat(5000) + "$\n", winOpts);
    check(
      "inlineTrigger clips lines to at most 4 KiB on each side",
      seen.length === 1 && seen[0][1] <= 4096 && seen[0][0] - seen[0][1] <= 4096 && seen[0][2] === "$",
      JSON.stringify(seen),
    );

    // And at least 2 KiB on each side, up to the line's ends, wherever
    // the trigger falls against the window's 2 KiB steps.
    const lineLength = 20000;
    const at = [0, 2047, 2048, 2049, 4095, 4096, 4097, 6143, 6144, 10000, lineLength - 2];
    const chars = Array(lineLength).fill("a");
    for (const pos of at) chars[pos] = "$";
    seen.length = 0;
    renderHtmlWith(chars.join("") + "\n", winOpts);
    const short = at.filter((pos, i) => {
      const [length, col, ch] = seen[i] ?? [];
      return !(
        ch === "$" &&
        col >= Math.min(pos, 2048) &&
        length - col >= Math.min(lineLength - pos, 2049) &&
        col <= 4096 &&
        length - col <= 4096
      );
    });
    check(
      "inlineTrigger sees at least 2 KiB on each side of the trigger",
      seen.length === at.length && short.length === 0,
      JSON.stringify({ short, seen }),
    );

    // Two alternating trigger hooks on one line see accurate columns and
    // do not corrupt each other's cached line state.
    const altOpts = new Options();
    altOpts.enableHost(
      new HostExtension({
        name: "alt-a",
        kinds: { a: [] },
        triggers: ["$"],
        hooks: {
          inlineTrigger: (line, col) => (line[col] === "$" ? { kind: "a", take: 1 } : null),
          render: (kind) => (kind === "a" ? "A" : null),
        },
      }),
    );
    altOpts.enableHost(
      new HostExtension({
        name: "alt-b",
        kinds: { b: [] },
        triggers: ["%"],
        hooks: {
          inlineTrigger: (line, col) => (line[col] === "%" ? { kind: "b", take: 1 } : null),
          render: (kind) => (kind === "b" ? "B" : null),
        },
      }),
    );
    const altHtml = renderHtmlWith("$%".repeat(64) + "\n", altOpts);
    check(
      "two alternating trigger hooks on one line render accurately",
      altHtml === `<p>${"AB".repeat(64)}</p>\n`,
      JSON.stringify(altHtml.slice(0, 40)),
    );

    // Incremental update preserves latched extension errors on identical updates.
    const tzOpts = new Options();
    tzOpts.enableHost(
      new HostExtension({
        name: "tz-fail",
        incremental: "block_local_pass",
        hooks: {
          postProcess: (text) => {
            if (text.includes("fail")) throw new Error("boom");
            return text.replaceAll("GMT", "UTC");
          },
        },
      }),
    );
    const beforeDoc = Document.parseWith("GMT\n\nplain\n\nok\n", tzOpts);
    const afterDoc = beforeDoc.update("GMT\n\nplain\n\nfail\n");
    const freshAfter = Document.parseWith("GMT\n\nplain\n\nfail\n", tzOpts);
    const sameAfter = afterDoc.update("GMT\n\nplain\n\nfail\n");
    check(
      "incremental update matches fresh parse after hook failure and keeps error on identical update",
      afterDoc.html() === freshAfter.html() &&
        afterDoc.problems().length === 1 &&
        sameAfter.problems().length === 1 &&
        sameAfter.changedSpans().length === 0,
      JSON.stringify({
        afterHtml: afterDoc.html(),
        freshHtml: freshAfter.html(),
        afterProbs: afterDoc.problems().length,
        sameProbs: sameAfter.problems().length,
      }),
    );

    // A default (non-block-local) host extension takes a full-parse fallback
    // on update and updateInPlace, reporting the whole source even when
    // the source is identical.
    const fullFallbackOpts = new Options();
    fullFallbackOpts.enableHost(
      new HostExtension({
        name: "default-host-fallback",
        triggers: ["$"],
        hooks: {
          inlineTrigger: () => null,
        },
      }),
    );
    const fbDoc = Document.parseWith("abc", fullFallbackOpts);
    const fbUpdated = fbDoc.update("abc");
    const fbUpdateSpans = Array.from(fbUpdated.changedSpans());
    fbUpdated.updateInPlace("abc");
    const fbInPlaceSpans = Array.from(fbUpdated.changedSpans());
    check(
      "default host extension identical update and updateInPlace report full-parse fallback span",
      fbUpdateSpans.length === 2 &&
        fbUpdateSpans[0] === 0 &&
        fbUpdateSpans[1] === 3 &&
        fbInPlaceSpans.length === 2 &&
        fbInPlaceSpans[0] === 0 &&
        fbInPlaceSpans[1] === 3,
      JSON.stringify({ fbUpdateSpans, fbInPlaceSpans }),
    );

    // Block-local declarative [[replace]] expansion cap stays identical across
    // fresh parse, update, and updateInPlace even with an intermediate autolink pass.
    const chainOpts = new Options();
    const makeReplacePkg = (name, from, to) =>
      `[extension]\nname = "${name}"\nversion = "1.0.0"\nformat = "1.0"\n` +
      `description = "test"\nlicense = "MIT"\n[[replace]]\n` +
      `from = "${from}"\nto = "${to}"\nonce = false\n`;
    chainOpts.enablePackage(
      makeReplacePkg("chain-r1", "Z", "b@example.com ".repeat(8)),
      "# Spec\n",
    );
    chainOpts.enableBuiltin("autolink");
    chainOpts.enablePackage(
      makeReplacePkg("chain-r2", "b", "x".repeat(100)),
      "# Spec\n",
    );
    const longPrefix = "long initial paragraph\n\nmiddle\n\n";
    const shrinkBefore = `${longPrefix}Z`;
    const shrinkAfter = "a\n\nZ";
    const shrinkFresh = Document.parseWith(shrinkAfter, chainOpts);
    const shrinkPrev = Document.parseWith(shrinkBefore, chainOpts);
    const shrinkUpd = shrinkPrev.update(shrinkAfter);
    shrinkPrev.updateInPlace(shrinkAfter);
    const editPrev = Document.parseWith(`${longPrefix}A`, chainOpts);
    const editFresh = Document.parseWith(`${longPrefix}Z`, chainOpts);
    const editUpd = editPrev.update(`${longPrefix}Z`);
    editPrev.updateInPlace(`${longPrefix}Z`);
    check(
      "block-local replace expansion cap matches fresh parse across incremental updates",
      shrinkUpd.html() === shrinkFresh.html() &&
        shrinkPrev.html() === shrinkFresh.html() &&
        editUpd.html() === editFresh.html() &&
        editPrev.html() === editFresh.html() &&
        shrinkFresh.html().length < 512,
      JSON.stringify({
        shrinkUpd: shrinkUpd.html().length,
        shrinkInPlace: shrinkPrev.html().length,
        shrinkFresh: shrinkFresh.html().length,
        editUpd: editUpd.html().length,
        editInPlace: editPrev.html().length,
        editFresh: editFresh.html().length,
      }),
    );

    // Symmetric package conflict refusal (A conflicts with B in A -> B order).
    const pkgA =
      '[extension]\nname = "pkg-a"\nversion = "1.0.0"\nformat = "1.0"\n' +
      'description = "Test A"\nlicense = "MIT"\nhomepage = "https://example.com/pkg-a"\n' +
      'hooks = ["inline_span", "render"]\nconflicts = ["pkg-b"]\n\n' +
      '[[kinds]]\nkind = "kind-a"\ncontainer = false\ninline_text = true\nattrs = []\n\n' +
      '[[inline_span]]\nkind = "kind-a"\nopen = "@@"\nclose = "@@"\n' +
      'html = "<span>{children}</span>"\n';
    const pkgB =
      '[extension]\nname = "pkg-b"\nversion = "1.0.0"\nformat = "1.0"\n' +
      'description = "Test B"\nlicense = "MIT"\nhomepage = "https://example.com/pkg-b"\n' +
      'hooks = ["inline_span", "render"]\n\n' +
      '[[kinds]]\nkind = "kind-b"\ncontainer = false\ninline_text = true\nattrs = []\n\n' +
      '[[inline_span]]\nkind = "kind-b"\nopen = "%%"\nclose = "%%"\n' +
      'html = "<span>{children}</span>"\n';
    const conflictOpts = new Options();
    conflictOpts.enablePackage(pkgA, "# Spec\n");
    let conflictRefused = false;
    try {
      conflictOpts.enablePackage(pkgB, "# Spec\n");
    } catch (error) {
      conflictRefused = String(error).includes("conflict");
    }
    check("package conflicts are enforced symmetrically (A -> B)", conflictRefused);

    // Declarative block_container info HTML filtering preserves allowed tags before denied tags.
    const calloutManifest =
      '[extension]\nname = "callout"\nversion = "1.0.0"\nformat = "1.0"\n' +
      'description = "Callout with info"\nlicense = "MIT"\n\n' +
      '[[kinds]]\nkind = "box"\ncontainer = true\ninline_text = false\nattrs = []\n\n' +
      '[[block_container]]\nkind = "box"\nmarker = ":::"\nname = "box"\n' +
      'info_html = \'<p class="title">{info}</p>\'\n' +
      'html = \'<div class="box">{info}{children}</div>\'\n';
    const infoOpts = new Options();
    infoOpts.enableBuiltin("gfm");
    infoOpts.enablePackage(calloutManifest, "# Callout\n");
    const infoOut = renderHtmlWith(
      "::: box <div>kept<script>x</script></div>\nbody\n:::\n",
      infoOpts,
    );
    check(
      "declarative info HTML filter preserves allowed tags before denied tags",
      infoOut ===
        '<div class="box"><p class="title"><div>kept&lt;script>x&lt;/script></div></p><p>body</p>\n</div>',
      JSON.stringify(infoOut),
    );

    // Unsafe declarative HTML templates (stray tag slash and comment/tag desync)
    // are rejected at package-load time without hanging or leaking attributes.
    const unsafeTemplates = [
      [
        "stray slash in start tag",
        '[extension]\nname = "bad-slash"\nversion = "1.0.0"\nformat = "1.0"\n' +
          'description = "t"\nlicense = "MIT"\n\n[[kinds]]\nkind = "t"\n' +
          'container = true\ninline_text = true\n\n[[inline_span]]\nkind = "t"\n' +
          'open = "=="\nclose = "=="\nhtml = "<span / >{children}</span>"\n',
      ],
      [
        "comment with tag-like fragment before quoted attribute",
        '[extension]\nname = "bad-comment-xss"\nversion = "1.0.0"\nformat = "1.0"\n' +
          'description = "t"\nlicense = "MIT"\n\n[[kinds]]\nkind = "w"\n' +
          'attrs = ["target", "children"]\n\n[[wiki_link]]\nkind = "w"\n' +
          'prefix = "[["\nsuffix = "]]"\n' +
          'html = "<!-- <x --><a href=\'{target}\' data-l=\'{children}\'>{children}</a>"\n',
      ],
      [
        "URL attribute padded with Unicode NBSP",
        '[extension]\nname = "bad-url-nbsp"\nversion = "1.0.0"\nformat = "1.0"\n' +
          'description = "t"\nlicense = "MIT"\n\n[[kinds]]\nkind = "w"\n' +
          'attrs = ["target", "children"]\n\n[[wiki_link]]\nkind = "w"\n' +
          'prefix = "[["\nsuffix = "]]"\n' +
          'html = "<a href=\\"\\u00A0{target}\\u00A0\\">{children}</a>"\n',
      ],
    ];
    for (const [label, manifest] of unsafeTemplates) {
      let rejected = false;
      try {
        new Options().enablePackage(manifest, "# Spec\n");
      } catch (_err) {
        rejected = true;
      }
      check(`enablePackage rejects unsafe template (${label})`, rejected);
    }

    // Declarative inline_span symmetric unwrap & asymmetric safety through Wasm.
    {
      const symMlOff =
        '[extension]\nname = "sym-ml-off-js"\nversion = "1.0"\nformat = "1.0"\n' +
        'description = "d"\nlicense = "MIT"\n\n[[kinds]]\nkind = "hl"\ncontainer = true\ninline_text = true\n\n' +
        '[[inline_span]]\nkind = "hl"\nopen = "=="\nclose = "=="\nmultiline = false\nhtml = "<mark>{children}</mark>"\n';
      const symOpts = new Options();
      symOpts.enablePackage(symMlOff, "# Spec\n");
      check(
        "symmetric multiline=false unwraps 4-byte runs across soft break",
        renderHtmlWith("====a\nb====\n", symOpts) === "<p>====a\nb====</p>\n",
      );
      check(
        "symmetric multiline=false unwraps 4-byte runs across trailing-space hard break",
        renderHtmlWith("====a  \nb====\n", symOpts) === "<p>====a<br />\nb====</p>\n",
      );
      check(
        "symmetric multiline=false unwraps 4-byte runs across backslash hard break",
        renderHtmlWith("====a\\\nb====\n", symOpts) === "<p>====a<br />\nb====</p>\n",
      );
      {
        const doc = Document.parseWith("====a\nb====\n", symOpts);
        check("Document.parseWith agrees on symmetric unwrap", doc.html() === "<p>====a\nb====</p>\n");
        doc.free();
      }

      const symMath =
        '[extension]\nname = "sym-math-js"\nversion = "1.0"\nformat = "1.0"\n' +
        'description = "d"\nlicense = "MIT"\n\n[[kinds]]\nkind = "m"\ncontainer = true\ninline_text = true\n\n' +
        '[[inline_span]]\nkind = "m"\nopen = "$"\nclose = "$"\nmath = true\nhtml = "<mark>{children}</mark>"\n';
      const mathOpts = new Options();
      mathOpts.enablePackage(symMath, "# Spec\n");
      check("symmetric math $5$ stays literal", renderHtmlWith("$5$\n", mathOpts) === "<p>$5$</p>\n");
      check("symmetric math 5$x$ stays literal", renderHtmlWith("5$x$\n", mathOpts) === "<p>5$x$</p>\n");
      check("symmetric math 5a$x$ renders", renderHtmlWith("5a$x$\n", mathOpts) === "<p>5a<mark>x</mark></p>\n");

      const asymSafe =
        '[extension]\nname = "asym-safe-js"\nversion = "1.0"\nformat = "1.0"\n' +
        'description = "d"\nlicense = "MIT"\n\n' +
        '[[kinds]]\nkind = "a1"\ncontainer = true\ninline_text = true\n\n' +
        '[[kinds]]\nkind = "a2"\ncontainer = true\ninline_text = true\n\n' +
        '[[kinds]]\nkind = "a3"\ncontainer = true\ninline_text = true\n\n' +
        '[[kinds]]\nkind = "a4"\ncontainer = true\ninline_text = true\n\n' +
        '[[kinds]]\nkind = "a5"\ncontainer = true\ninline_text = true\n\n' +
        '[[kinds]]\nkind = "a6"\ncontainer = true\ninline_text = true\n\n' +
        '[[inline_span]]\nkind = "a1"\nopen = "=="\nclose = "++"\nmultiline = false\nhtml = "<mark>{children}</mark>"\n\n' +
        '[[inline_span]]\nkind = "a2"\nopen = "=="\nclose = "=+"\nmultiline = false\nhtml = "<mark>{children}</mark>"\n\n' +
        '[[inline_span]]\nkind = "a3"\nopen = "=="\nclose = "~~"\nhtml = "<mark>{children}</mark>"\n\n' +
        '[[inline_span]]\nkind = "a4"\nopen = "=="\nclose = "**"\nhtml = "<mark>{children}</mark>"\n\n' +
        '[[inline_span]]\nkind = "a5"\nopen = "=="\nclose = "&"\nhtml = "<mark>{children}</mark>"\n\n' +
        '[[inline_span]]\nkind = "a6"\nopen = "=="\nclose = "]"\nhtml = "<mark>{children}</mark>"\n';
      const asymOpts = new Options();
      asymOpts.enablePackage(asymSafe, "# Spec\n");
      asymOpts.enableBuiltin("strikethrough");
      check(
        "asymmetric declarations leave ====a\\nb==== literal without fabrication",
        renderHtmlWith("====a\nb====\n", asymOpts) === "<p>====a\nb====</p>\n",
      );
      check(
        "asymmetric declarations leave ==ab++ literal",
        renderHtmlWith("==ab++\n", asymOpts) === "<p>==ab++</p>\n",
      );
      check(
        "asymmetric ==/~~ before strikethrough preserves standalone ~~x~~",
        renderHtmlWith("~~x~~\n", asymOpts) === "<p><del>x</del></p>\n",
      );
      check(
        "asymmetric ==/~~ before strikethrough preserves inner link strike",
        renderHtmlWith("==a [~~x~~](u) b~~\n", asymOpts) === '<p>==a <a href="u"><del>x</del></a> b~~</p>\n',
      );
      check(
        "asymmetric ==/**, ==/&, ==/] never steal core Markdown",
        renderHtmlWith("**bold** &copy; [a](u)\n", asymOpts) ===
          '<p><strong>bold</strong> © <a href="u">a</a></p>\n',
      );
      {
        const doc = Document.parseWith("~~x~~ **bold** &copy; [a](u)\n", asymOpts);
        check(
          "Document.parseWith agrees on asymmetric non-interference",
          doc.html() === '<p><del>x</del> <strong>bold</strong> © <a href="u">a</a></p>\n',
        );
        doc.free();
      }
    }

    // Host render-error capping with 64-char name + 64 distinct 100-char errors.
    {
      const { HostExtension } = glue;
      let n = 0;
      const hostExt = new HostExtension({
        name: "e".repeat(64),
        hooks: {
          beginRender() {
            throw new Error(String(n++).padStart(100, "0"));
          },
        },
      });
      const hostOpts = new Options();
      hostOpts.enableHost(hostExt);
      const doc = Document.parseWith("hello\n", hostOpts);
      for (let i = 0; i < 64; i += 1) {
        doc.html();
      }
      const probs = doc.problems();
      check(
        "host render-error cap holds 64 entries with sentinel",
        probs.length === 64 && probs[63].message === "additional render errors omitted",
      );
      doc.free();
    }
  }

  if (full) {
    const { IncrementalDoc, applyHtmlPatches } = glue;
    const encoder = new TextEncoder();
    function applyReport(html, report) {
      let out = html;
      if (report.footerPatch !== null) {
        const [s, e] = report.footerPatch.oldHtmlRange;
        out = out.slice(0, s) + report.footerPatch.newHtml + out.slice(e);
      }
      for (let i = report.patches.length - 1; i >= 0; i -= 1) {
        const sp = report.patches[i];
        const [s, e] = sp.oldHtmlRange;
        out = out.slice(0, s) + sp.newHtml + out.slice(e);
      }
      return out;
    }

    const opts = new Options();
    opts.enableBuiltin("gfm");
    opts.enableBuiltin("footnotes");
    opts.enableBuiltin("heading_identifiers");

    const initial =
      "# Intro\n\nHi 😀 [link][r] and note[^1].\n\n[r]: https://example.com/1\n\n[^1]: Footnote one.\n";
    const doc = IncrementalDoc.parseWith(initial, opts);
    check("IncrementalDoc initial revision is 0", doc.revision() === 0);
    let running = doc.html();
    check("IncrementalDoc initial html matches renderHtmlWith", running === renderHtmlWith(initial, opts));

    const snap0 = doc.snapshot();
    check("IncrementalSnapshot revision is 0", snap0.revision() === 0);

    // UTF-16 edit replacing astral emoji 😀 (2 UTF-16 code units at 12..14).
    const rep1 = doc.applyEditUtf16(12, 14, "🚀!");
    check(
      "IncrementalDoc.applyEditUtf16 updates revision and returns splices",
      rep1.baseRevision === 0 && rep1.newRevision === 1 && doc.revision() === 1 && rep1.patches.length >= 1,
    );
    const patched1 = applyHtmlPatches(running, rep1);
    running = applyReport(running, rep1);
    const after1 = initial.replace("😀", "🚀!");
    check(
      "IncrementalDoc UTF-16 splice reconstruction and applyHtmlPatches match full html and renderHtmlWith",
      running === doc.html() && patched1 === running && running === renderHtmlWith(after1, opts),
    );

    // Surrogate-pair split at UTF-16 offset 13 must throw and atomically roll back.
    let surrogateThrew = false;
    try {
      doc.applyEditUtf16(13, 14, "x");
    } catch {
      surrogateThrew = true;
    }
    check(
      "IncrementalDoc.applyEditUtf16 rejects surrogate split with atomic rollback",
      surrogateThrew && doc.revision() === 1 && doc.html() === running,
    );

    // Strict Number.isSafeInteger validation (0 <= x <= 2^53 - 1) rejects bad JS values cleanly.
    const badNumbers = [
      NaN,
      Infinity,
      -Infinity,
      -1,
      1.5,
      Number.MAX_SAFE_INTEGER + 1,
      null,
      undefined,
      "0",
      {},
    ];
    let allRejected = true;
    for (const bad of badNumbers) {
      let threw = false;
      try {
        doc.applyEditUtf16(bad, 1, "x");
      } catch {
        threw = true;
      }
      if (!threw) allRejected = false;
      let threwEnd = false;
      try {
        doc.applyEdit(0, bad, "x");
      } catch {
        threwEnd = true;
      }
      if (!threwEnd) allRejected = false;
      let threwRange = false;
      try {
        doc.renderBlockRange(0, bad);
      } catch {
        threwRange = true;
      }
      if (!threwRange) allRejected = false;
    }
    check(
      "IncrementalDoc strictly rejects non-safe-integer JS numbers without silent truncation",
      allRejected && doc.revision() === 1,
    );

    // UTF-8 byte edit updating footnote body triggers footerPatch.
    const oldFn = "Footnote one.";
    const fnByteStart = encoder.encode(after1.slice(0, after1.indexOf(oldFn))).length;
    const rep2 = doc.applyEdit(fnByteStart, fnByteStart + encoder.encode(oldFn).length, "Footnote two.");
    check("IncrementalDoc footnote edit emits footerPatch", rep2.footerPatch !== null);
    const patched2 = applyHtmlPatches(running, rep2);
    running = applyReport(running, rep2);
    const after2 = after1.replace(oldFn, "Footnote two.");
    check(
      "IncrementalDoc footerPatch reconstruction and applyHtmlPatches match full html",
      running === doc.html() && patched2 === running && running === renderHtmlWith(after2, opts),
    );

    // Non-ASCII + astral surrogate pair + HTML attribute regression:
    // Repeat enough non-ASCII paragraphs to span beyond page 0 so the edited
    // paragraph lives on a later page where `oldHtmlRange[0]` (UTF-16) is
    // strictly less than `oldHtmlByteRange[0]` (UTF-8), proving JS `slice`
    // cannot shift right into an earlier `<a href="x">`.
    {
      const nonAsciiPrefix = 'Café 🎉 <a href="x">hi</a>\n\n'.repeat(36);
      const nonAsciiInit =
        `${nonAsciiPrefix}Second paragraph[^1].\n\n[^1]: Note café 🎉.\n`;
      const naDoc = IncrementalDoc.parseWith(nonAsciiInit, opts);
      let naHtml = naDoc.html();
      const target = "Second";
      const tStart = nonAsciiInit.indexOf(target);
      const naRep1 = naDoc.applyEditUtf16(
        tStart,
        tStart + target.length,
        "[t](onmouseover=alert(1)//)",
      );
      const sp0 = naRep1.patches[0];
      check(
        "non-ASCII HtmlSplice reports distinct UTF-16 oldHtmlRange and UTF-8 oldHtmlByteRange",
        Array.isArray(sp0.oldHtmlRange) &&
          Array.isArray(sp0.oldHtmlByteRange) &&
          sp0.oldHtmlRange[0] > 0 &&
          sp0.oldHtmlByteRange[0] > sp0.oldHtmlRange[0] &&
          sp0.oldHtmlByteRange[1] > sp0.oldHtmlRange[1],
      );
      const naSliced1 = applyReport(naHtml, naRep1);
      const naPatched1 = applyHtmlPatches(naHtml, naRep1);
      const naExpected1 = naDoc.html();
      check(
        "non-ASCII + attribute-context edit reconstructs exact HTML with zero offset shift",
        naSliced1 === naExpected1 &&
          naPatched1 === naExpected1 &&
          naExpected1 ===
            renderHtmlWith(
              nonAsciiInit.replace(target, "[t](onmouseover=alert(1)//)"),
              opts,
            ),
      );
      naHtml = naExpected1;

      const fnOld = "Note café 🎉.";
      const naAfter1 = nonAsciiInit.replace(target, "[t](onmouseover=alert(1)//)");
      const fnStart = naAfter1.indexOf(fnOld);
      const naRep2 = naDoc.applyEditUtf16(fnStart, fnStart + fnOld.length, "Updated 🚀.");
      const naSliced2 = applyReport(naHtml, naRep2);
      const naPatched2 = applyHtmlPatches(naHtml, naRep2);
      const naExpected2 = naDoc.html();
      check(
        "non-ASCII footerPatch reconstructs exact HTML via slice and applyHtmlPatches",
        naRep2.footerPatch !== null &&
          naRep2.footerPatch.oldHtmlByteRange[0] > naRep2.footerPatch.oldHtmlRange[0] &&
          naSliced2 === naExpected2 &&
          naPatched2 === naExpected2,
      );
      naDoc.free();

      // Negative validation checks for applyHtmlPatches.
      const invalidCases = [
        ["out-of-bounds end", "abc", { patches: [{ oldHtmlRange: [0, 4], newHtml: "x" }], footerPatch: null }],
        ["inverted range", "abc", { patches: [{ oldHtmlRange: [2, 1], newHtml: "x" }], footerPatch: null }],
        ["negative start", "abc", { patches: [{ oldHtmlRange: [-1, 1], newHtml: "x" }], footerPatch: null }],
        ["overlapping patches", "abcdef", { patches: [{ oldHtmlRange: [0, 4], newHtml: "x" }, { oldHtmlRange: [3, 5], newHtml: "y" }], footerPatch: null }],
        ["unsorted patches", "abcdef", { patches: [{ oldHtmlRange: [4, 5], newHtml: "x" }, { oldHtmlRange: [0, 2], newHtml: "y" }], footerPatch: null }],
        ["footerPatch before last body patch", "abcdef", { patches: [{ oldHtmlRange: [2, 5], newHtml: "x" }], footerPatch: { oldHtmlRange: [4, 6], newHtml: "f" } }],
        ["surrogate-pair split at start", "a😀b", { patches: [{ oldHtmlRange: [2, 3], newHtml: "x" }], footerPatch: null }],
        ["surrogate-pair split at end", "a😀b", { patches: [{ oldHtmlRange: [1, 2], newHtml: "x" }], footerPatch: null }],
        ["non-string newHtml (number)", "abc", { patches: [{ oldHtmlRange: [0, 1], newHtml: 123 }], footerPatch: null }],
        ["non-string newHtml (null)", "abc", { patches: [{ oldHtmlRange: [0, 1], newHtml: null }], footerPatch: null }],
        ["non-string html", 123, { patches: [], footerPatch: null }],
        ["non-object report", "abc", null],
      ];
      let allInvalidRejected = true;
      for (const [, badHtml, badRep] of invalidCases) {
        let threw = false;
        try {
          applyHtmlPatches(badHtml, badRep);
        } catch {
          threw = true;
        }
        if (!threw) allInvalidRejected = false;
      }
      check(
        "applyHtmlPatches rejects out-of-bounds, overlapping, unsorted, surrogate-split, and non-string inputs",
        allInvalidRejected,
      );
    }

    // Lazy edit + renderBlockRange + problems.
    const lazy = doc.applyEditUtf16Lazy(0, 7, "# Title [x][missing]");
    check(
      "IncrementalDoc.applyEditUtf16Lazy advances revision and reports dirtyBlockRanges",
      lazy.baseRevision === 2 && lazy.newRevision === 3 && lazy.dirtyBlockRanges.length >= 1,
    );
    const vp = doc.renderBlockRange(0, 1);
    check("IncrementalDoc.renderBlockRange renders updated heading", vp.includes("Title"));
    const probs = doc.problems();
    check(
      "IncrementalDoc.problems reports missing reference",
      probs.length === 1 && probs[0].message.includes("missing"),
    );
    for (const p of probs) p.free();

    // Foreign snapshot rejected without mutating doc.
    const other = new IncrementalDoc("other\n");
    const foreign = other.snapshot();
    let foreignThrew = false;
    try {
      doc.restore(foreign);
    } catch {
      foreignThrew = true;
    }
    check(
      "IncrementalDoc.restore rejects foreign snapshot without mutating revision",
      foreignThrew && doc.revision() === 3,
    );

    // Valid restore advances revision monotonically and restores rev-0 HTML.
    doc.restore(snap0);
    check(
      "IncrementalDoc.restore advances revision monotonically and restores initial HTML",
      doc.revision() === 4 && doc.html() === renderHtmlWith(initial, opts),
    );

    // Highlighter error draining and per-document isolation on shared Options.
    const hlOpts = new Options();
    hlOpts.setHighlighter((code, lang) => {
      if (lang === "boom") throw new Error("wasm-hl-boom");
      return lang === "js" ? `<em>${code}</em>` : null;
    });
    const hlBad = IncrementalDoc.parseWith("```boom\nx\n```\n", hlOpts);
    const hlBefore = hlBad.problems();
    check("IncrementalDoc lazy open does not run highlighter before html()", hlBefore.length === 0);
    for (const p of hlBefore) p.free();
    const hlBadHtml = hlBad.html();
    const hlAfter = hlBad.problems();
    check(
      "IncrementalDoc drains throwing highlighter error into problems()",
      hlBadHtml === '<pre><code class="language-boom">x\n</code></pre>\n' &&
        hlAfter.length === 1 &&
        hlAfter[0].message.includes("highlighter") &&
        hlAfter[0].message.includes("wasm-hl-boom"),
    );
    for (const p of hlAfter) p.free();
    // Sibling IncrementalDoc sharing hlOpts stays completely clean.
    const hlClean = IncrementalDoc.parseWith("```js\ny\n```\n", hlOpts);
    const hlCleanHtml = hlClean.html();
    const hlCleanProbs = hlClean.problems();
    check(
      "IncrementalDoc isolates highlighter errors across sibling docs sharing Options",
      hlCleanHtml === '<pre><code class="language-js"><em>y\n</em></code></pre>\n' &&
        hlCleanProbs.length === 0,
    );
    for (const p of hlCleanProbs) p.free();
    // Eager edit replacing the failing block clears the highlighter problem.
    hlBad.applyEditUtf16(0, "```boom\nx\n```\n".length, "plain\n");
    const hlCleared = hlBad.problems();
    check("IncrementalDoc clears highlighter problem after edit removes failing block", hlCleared.length === 0);
    for (const p of hlCleared) p.free();

    // Rejected invalid-boundary byte & UTF-16 edits must not materialize HTML
    // or invoke the highlighter, and snapshot -> restore -> html() must retain
    // the highlighter failure.
    const emojiSrc = "a😀\n\n```boom\nx\n```\n";
    const expectedEmojiHtml = '<p>a😀</p>\n<pre><code class="language-boom">x\n</code></pre>\n';
    for (const useUtf16 of [false, true]) {
      let hlCalls = 0;
      const countedOpts = new Options();
      countedOpts.setHighlighter((_code, lang) => {
        hlCalls += 1;
        if (lang === "boom") throw new Error("wasm-hl-boom");
        return null;
      });
      const rejDoc = IncrementalDoc.parseWith(emojiSrc, countedOpts);
      let threw = false;
      try {
        if (useUtf16) rejDoc.applyEditUtf16(2, 3, "x");
        else rejDoc.applyEdit(2, 3, "x");
      } catch (_e) {
        threw = true;
      }
      const callsAfterReject = hlCalls;
      const snapRej = rejDoc.snapshot();
      rejDoc.restore(snapRej);
      const htmlRej = rejDoc.html();
      const probsRej = rejDoc.problems();
      check(
        `IncrementalDoc rejected ${useUtf16 ? "UTF-16" : "byte"} edit + snapshot/restore preserves highlighter error`,
        threw &&
          callsAfterReject === 0 &&
          hlCalls === 1 &&
          htmlRej === expectedEmojiHtml &&
          probsRej.length === 1 &&
          probsRej[0].message.includes("wasm-hl-boom"),
      );
      for (const p of probsRej) p.free();
      snapRej.free();
      rejDoc.free();
      countedOpts.free();
    }

    hlClean.free();
    hlBad.free();
    hlOpts.free();

    foreign.free();
    other.free();
    snap0.free();
    doc.free();
    opts.free();
  }
  return { checks, failures };
}
