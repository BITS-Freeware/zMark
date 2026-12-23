// Generates the mdast export fixtures: for every CommonMark spec example and
// every probe input, the expected tree from the pinned reference
// implementation (mdast-util-from-markdown, see package.json), and for
// every example of the extension spec files remark has an extension for,
// the tree with that one extension's syntax and mdast handlers enabled.
//
// The spec example parsing mirrors crates/zmark-spec-harness/src/example.rs
// exactly (32-backtick fences, ` example` tag, `.` separator, tabs written
// as U+2192 arrows).
//
// Output: tests/fixtures/<number>.json for spec examples,
// tests/fixtures/probe-<name>.json for the files under tools/probes/, and
// tests/fixtures/ext-<extension>-<n>.json for extension examples, which
// name the zMark built-in to enable in an `extension` field.
// It also writes the reference's outline of each generated document in
// tests/generated.jsonl.
// The fixtures are checked in; this script is dev-only and node_modules
// is never committed.

import { fromMarkdown } from 'mdast-util-from-markdown';
import { frontmatterFromMarkdown } from 'mdast-util-frontmatter';
import { gfmAutolinkLiteralFromMarkdown } from 'mdast-util-gfm-autolink-literal';
import { gfmFootnoteFromMarkdown } from 'mdast-util-gfm-footnote';
import { gfmStrikethroughFromMarkdown } from 'mdast-util-gfm-strikethrough';
import { gfmTableFromMarkdown } from 'mdast-util-gfm-table';
import { gfmTaskListItemFromMarkdown } from 'mdast-util-gfm-task-list-item';
import { mathFromMarkdown } from 'mdast-util-math';
import { frontmatter } from 'micromark-extension-frontmatter';
import { gfmAutolinkLiteral } from 'micromark-extension-gfm-autolink-literal';
import { gfmFootnote } from 'micromark-extension-gfm-footnote';
import { gfmStrikethrough } from 'micromark-extension-gfm-strikethrough';
import { gfmTable } from 'micromark-extension-gfm-table';
import { gfmTaskListItem } from 'micromark-extension-gfm-task-list-item';
import { math } from 'micromark-extension-math';
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = new URL('.', import.meta.url).pathname;
const crateRoot = join(here, '..');
const repoRoot = join(crateRoot, '..', '..');
const outDir = join(crateRoot, 'tests', 'fixtures');

const FENCE = '`'.repeat(32);

/** Parses spec.txt into [{number, section, markdown}], like the harness. */
function parseSpecExamples(text) {
  const lines = text.split('\n');
  const examples = [];
  let section = null;
  let number = 0;
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (line.startsWith('#')) {
      section = line.replace(/^#+\s*/, '').trim();
      i += 1;
      continue;
    }
    if (line.trimEnd() === FENCE + ' example') {
      const content = [];
      i += 1;
      while (i < lines.length && lines[i].trimEnd() !== FENCE) {
        content.push(lines[i]);
        i += 1;
      }
      const sep = content.findIndex((l) => l.trimEnd() === '.');
      number += 1;
      const markdown = expandTabs(content.slice(0, sep).join('\n'));
      examples.push({ number, section, markdown });
      i += 1;
      continue;
    }
    i += 1;
  }
  return examples;
}

function expandTabs(text) {
  return text.replace(/\t/g, '\u2192').split('\n').map(expandLine).join('\n');
}

function expandLine(line) {
  let out = '';
  for (const ch of line) {
    if (ch === '\u2192') {
      const width = 4 - (out.length % 4);
      out += ' '.repeat(width);
    } else {
      out += ch;
    }
  }
  return out;
}

rmSync(outDir, { recursive: true, force: true });
mkdirSync(outDir, { recursive: true });

const spec = readFileSync(join(repoRoot, 'spec', 'spec.txt'), 'utf8');
const examples = parseSpecExamples(spec);
let count = 0;
for (const { number, section, markdown } of examples) {
  const expected = fromMarkdown(markdown);
  writeFileSync(
    join(outDir, `${number}.json`),
    JSON.stringify({ number, section, input: markdown, expected }),
  );
  count += 1;
}

const probeDir = join(here, 'probes');
let probes;
try {
  probes = readdirSync(probeDir).filter((f) => f.endsWith('.md')).sort();
} catch {
  probes = [];
}
for (const name of probes) {
  const input = readFileSync(join(probeDir, name), 'utf8');
  const expected = fromMarkdown(input);
  writeFileSync(
    join(outDir, `probe-${name.slice(0, -3)}.json`),
    JSON.stringify({ name: name.slice(0, -3), input, expected }),
  );
  count += 1;
}

// remark's syntax extension and mdast handlers for each zMark built-in
// that has a remark counterpart. The tag filter changes HTML only, and
// the other built-ins have no remark extension; their trees are pinned by
// the crate's own tests instead.
const EXTENSIONS = {
  tables: [gfmTable(), gfmTableFromMarkdown()],
  strikethrough: [gfmStrikethrough(), gfmStrikethroughFromMarkdown()],
  autolink: [gfmAutolinkLiteral(), gfmAutolinkLiteralFromMarkdown()],
  tasklist: [gfmTaskListItem(), gfmTaskListItemFromMarkdown()],
  footnotes: [gfmFootnote(), gfmFootnoteFromMarkdown()],
  front_matter: [frontmatter(), frontmatterFromMarkdown()],
  math: [math(), mathFromMarkdown()],
};

/** The markdown of every example in an extension spec file, in order,
 * with the arrow written for a tab turned back into a tab, as the zMark
 * spec harness reads them. */
function extensionExamples(path) {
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
      found.push(markdown.join('').replaceAll('\u2192', '\t'));
    }
    i += 1;
  }
  return found;
}

const extSpecDir = join(repoRoot, 'crates', 'zmark-ext', 'spec');
for (const [extension, [syntax, handlers]] of Object.entries(EXTENSIONS)) {
  extensionExamples(join(extSpecDir, `${extension}.md`)).forEach((input, index) => {
    const n = index + 1;
    const expected = fromMarkdown(input, { extensions: [syntax], mdastExtensions: [handlers] });
    writeFileSync(
      join(outDir, `ext-${extension}-${n}.json`),
      JSON.stringify({ name: `ext-${extension}-${n}`, extension, input, expected }),
    );
    count += 1;
  });
}

// Generated documents: strings of Markdown pieces on which zMark and the
// reference agreed when they were picked, weighted toward definitions,
// block quote marks around lists, and `\\r\\n` beside inline nodes. The file
// holds each source with its tree's outline; the sources stay, and the
// outlines are written again.
const generatedPath = join(crateRoot, 'tests', 'generated.jsonl');

/** A node as its type, its fields in order of name, its source offsets,
 * and its children. The line and column of a point are what the other
 * fixtures check. */
function outline(node) {
  const fields = Object.keys(node)
    .filter((key) => !['type', 'children', 'position'].includes(key))
    .filter((key) => node[key] !== null && node[key] !== undefined)
    .sort()
    .map((key) => ` ${key}=${JSON.stringify(node[key])}`)
    .join('');
  const { start, end } = node.position;
  const children = node.children?.map(outline).join(' ') ?? '';
  return `${node.type}${fields} ${start.offset}-${end.offset}(${children})`;
}

const generated = readFileSync(generatedPath, 'utf8')
  .split('\n')
  .filter(Boolean)
  .map((line) => {
    const [source] = JSON.parse(line);
    return JSON.stringify([source, outline(fromMarkdown(source))]) + '\n';
  });
writeFileSync(generatedPath, generated.join(''));

console.log(
  `wrote ${count} fixtures to ${outDir} and ${generated.length} outlines to ${generatedPath}`,
);
