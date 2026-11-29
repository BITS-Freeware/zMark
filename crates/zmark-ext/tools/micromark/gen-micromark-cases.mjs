// Generates the micromark differential corpus: for every CommonMark spec
// example, every mdast probe, and every example in the GFM and front
// matter spec files, the HTML that the pinned micromark (see
// package.json) compiles from its parse events.
//
// Each case runs with the micromark extensions that match the zMark
// built-ins named in its `options`. The spec examples run twice: once
// plain and once with the whole GFM bundle, the way GFM documents are
// usually rendered. Raw HTML and every link protocol are allowed, as
// zMark allows them.
//
// The spec example parsing mirrors crates/zmark-spec-harness/src/example.rs
// (32-backtick fences, an ` example` tag with optional words after it,
// a `.` separator, tabs written as U+2192 arrows).
//
// Output: ../../tests/micromark/cases.jsonl, one JSON object per line:
//
//     {"name": "spec 1", "options": [], "input": "...", "html": "..."}
//
// The output is checked in; node_modules is never committed.

import { micromark } from 'micromark';
import { frontmatter, frontmatterHtml } from 'micromark-extension-frontmatter';
import { gfm, gfmHtml } from 'micromark-extension-gfm';
import { gfmAutolinkLiteral, gfmAutolinkLiteralHtml } from 'micromark-extension-gfm-autolink-literal';
import { gfmFootnote, gfmFootnoteHtml } from 'micromark-extension-gfm-footnote';
import { gfmStrikethrough, gfmStrikethroughHtml } from 'micromark-extension-gfm-strikethrough';
import { gfmTable, gfmTableHtml } from 'micromark-extension-gfm-table';
import { gfmTagfilterHtml } from 'micromark-extension-gfm-tagfilter';
import { gfmTaskListItem, gfmTaskListItemHtml } from 'micromark-extension-gfm-task-list-item';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(new URL('.', import.meta.url));
const crateRoot = join(here, '..', '..');
const repoRoot = join(crateRoot, '..', '..');
const out = join(crateRoot, 'tests', 'micromark', 'cases.jsonl');

const FENCE = '`'.repeat(32);

/** The markdown of every example in a spec file, in order. */
function examples(path) {
  const lines = readFileSync(path, 'utf8').split('\n');
  const found = [];
  let i = 0;
  while (i < lines.length) {
    if (lines[i].trimEnd().startsWith(FENCE + ' example')) {
      i += 1;
      const markdown = [];
      while (lines[i] !== '.') markdown.push(lines[i++] + '\n');
      i += 1;
      while (lines[i].trimEnd() !== FENCE) i += 1;
      found.push(markdown.join('').replaceAll('→', '\t'));
    }
    i += 1;
  }
  return found;
}

/** micromark's syntax and HTML extensions for each zMark built-in name. */
const EXTENSIONS = {
  tables: [gfmTable(), gfmTableHtml()],
  strikethrough: [gfmStrikethrough(), gfmStrikethroughHtml()],
  autolink: [gfmAutolinkLiteral(), gfmAutolinkLiteralHtml()],
  tasklist: [gfmTaskListItem(), gfmTaskListItemHtml()],
  tagfilter: [null, gfmTagfilterHtml()],
  footnotes: [gfmFootnote(), gfmFootnoteHtml()],
  front_matter: [frontmatter(), frontmatterHtml()],
  gfm: [gfm(), gfmHtml()],
};

function render(input, options) {
  const syntax = options.map((name) => EXTENSIONS[name][0]).filter(Boolean);
  const html = options.map((name) => EXTENSIONS[name][1]);
  return micromark(input, {
    allowDangerousHtml: true,
    allowDangerousProtocol: true,
    extensions: syntax,
    htmlExtensions: html,
  });
}

const cases = [];
const spec = examples(join(repoRoot, 'spec', 'spec.txt'));
spec.forEach((input, n) => cases.push({ name: `spec ${n + 1}`, options: [], input }));
const probes = join(repoRoot, 'crates', 'zmark-mdast', 'tools', 'probes');
for (const file of readdirSync(probes).sort()) {
  const input = readFileSync(join(probes, file), 'utf8');
  cases.push({ name: `probe ${file.replace(/\.md$/, '')}`, options: [], input });
}
for (const name of ['tables', 'strikethrough', 'autolink', 'tasklist', 'tagfilter', 'footnotes', 'front_matter']) {
  examples(join(crateRoot, 'spec', `${name}.md`)).forEach((input, n) =>
    cases.push({ name: `${name} ${n + 1}`, options: [name], input }),
  );
}
spec.forEach((input, n) => cases.push({ name: `gfm spec ${n + 1}`, options: ['gfm'], input }));

const lines = cases.map((c) => JSON.stringify({ ...c, html: render(c.input, c.options) }));
writeFileSync(out, lines.join('\n') + '\n');
console.log(`wrote ${cases.length} cases to tests/micromark/cases.jsonl`);
