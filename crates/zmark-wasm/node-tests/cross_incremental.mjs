// Cross-binding multi-edit IncrementalDoc runner for WebAssembly (Node).
//
// Usage: node cross_incremental.mjs <incremental_cases.jsonl> <results.jsonl>

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const [, , casesPath, resultsPath] = process.argv;
if (!casesPath || !resultsPath) {
  console.error("usage: node cross_incremental.mjs <cases.jsonl> <results.jsonl>");
  process.exit(2);
}

const baseDir = process.env.ZMARK_PKG_DIR ?? join(here, "..", "pkg");
const subdir = process.env.ZMARK_INCREMENTAL_SUBDIR ?? "";
const pkgDir = subdir ? join(baseDir, subdir) : baseDir;
const glue = await import(pathToFileURL(join(pkgDir, "zmark.js")).href);
await glue.default({ module_or_path: readFileSync(join(pkgDir, "zmark_bg.wasm")) });

const { IncrementalDoc, Options, applyHtmlPatches } = glue;

function serSplice(sp) {
  return {
    old_html_range: sp.oldHtmlByteRange,
    new_html: sp.newHtml,
    old_block_range: sp.oldBlockRange,
    new_block_range: sp.newBlockRange,
    source_span: sp.sourceSpan,
    source_utf16_span: sp.sourceUtf16Span,
  };
}

function applyUtf16Report(html, report) {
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

function serProblems(doc) {
  return doc.problems().map((p) => {
    const out = { message: p.message, start: p.start, end: p.end };
    p.free();
    return out;
  });
}

function buildOptions(names, settings) {
  const opts = settings.safe ? Options.safe() : new Options();
  if (settings.raw_html !== undefined) opts.setRawHtml(settings.raw_html);
  if (settings.max_nesting !== undefined) opts.setMaxNesting(settings.max_nesting);
  if (settings.max_input_bytes !== undefined) opts.setMaxInputBytes(settings.max_input_bytes);
  for (const name of names) {
    opts.enableBuiltin(name);
  }
  return opts;
}

const lines = readFileSync(casesPath, "utf8").split("\n").filter(Boolean);
const outLines = [];

for (const line of lines) {
  const tc = JSON.parse(line);
  const opts = buildOptions(tc.options ?? [], tc.settings ?? {});
  const doc = IncrementalDoc.parseWith(tc.initial, opts);
  const other = IncrementalDoc.parseWith("foreign\n", opts);
  const foreignSnap = other.snapshot();
  const snaps = new Map();
  const stepOut = [];
  let runningHtml = null;

  try {
    for (const [stepIdx, step] of tc.steps.entries()) {
      const op = step.op;
      const expectError = Boolean(step.expect_error);
      if (op === "html") {
        const html = doc.html();
        runningHtml = html;
        stepOut.push({
          op,
          revision: doc.revision(),
          html,
          problems: serProblems(doc),
        });
      } else if (op === "edit" || op === "edit_utf16") {
        const run = () =>
          op === "edit"
            ? doc.applyEdit(step.start, step.end, step.inserted)
            : doc.applyEditUtf16(step.start, step.end, step.inserted);
        if (expectError) {
          let rejected = false;
          try {
            run();
          } catch {
            rejected = true;
          }
          stepOut.push({ op, error_rejected: rejected, revision: doc.revision() });
        } else {
          const rep = run();
          const html = doc.html();
          if (runningHtml !== null) {
            const sliced = applyUtf16Report(runningHtml, rep);
            const patched = applyHtmlPatches(runningHtml, rep);
            if (sliced !== html || patched !== html) {
              throw new Error(
                `UTF-16 HTML splice reconstruction mismatch in ${tc.name} step ${stepIdx}`,
              );
            }
          }
          runningHtml = html;
          stepOut.push({
            op,
            base_revision: rep.baseRevision,
            new_revision: rep.newRevision,
            patches: rep.patches.map(serSplice),
            footer_patch: rep.footerPatch ? serSplice(rep.footerPatch) : null,
            changed_spans: rep.changedSpans,
            fell_back_to_full: rep.fellBackToFull,
            html,
            problems: serProblems(doc),
          });
        }
      } else if (op === "edit_lazy" || op === "edit_utf16_lazy") {
        runningHtml = null;
        const rep =
          op === "edit_lazy"
            ? doc.applyEditLazy(step.start, step.end, step.inserted)
            : doc.applyEditUtf16Lazy(step.start, step.end, step.inserted);
        stepOut.push({
          op,
          base_revision: rep.baseRevision,
          new_revision: rep.newRevision,
          old_block_range: rep.oldBlockRange,
          new_block_range: rep.newBlockRange,
          dirty_block_ranges: rep.dirtyBlockRanges,
          footer_dirty: rep.footerDirty,
          fell_back_to_full: rep.fellBackToFull,
        });
      } else if (op === "render_block_range") {
        stepOut.push({
          op,
          viewport_html: doc.renderBlockRange(step.start, step.end),
        });
      } else if (op === "snapshot") {
        const snap = doc.snapshot();
        snaps.set(step.id, snap);
        stepOut.push({ op, snapshot_revision: snap.revision() });
      } else if (op === "restore") {
        doc.restore(snaps.get(step.id));
        const html = doc.html();
        runningHtml = html;
        stepOut.push({
          op,
          revision: doc.revision(),
          html,
          problems: serProblems(doc),
        });
      } else if (op === "restore_foreign") {
        let rejected = false;
        try {
          doc.restore(foreignSnap);
        } catch {
          rejected = true;
        }
        stepOut.push({ op, error_rejected: rejected, revision: doc.revision() });
      } else {
        throw new Error(`unknown op: ${op}`);
      }
    }
  } finally {
    for (const snap of snaps.values()) snap.free();
    foreignSnap.free();
    other.free();
    doc.free();
    opts.free();
  }

  outLines.push(JSON.stringify({ name: tc.name, steps: stepOut }));
}

writeFileSync(resultsPath, outLines.join("\n") + "\n", "utf8");
