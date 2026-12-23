# 0058 — The CommonMark writer keeps extension syntax and checks its output

## Context

M8 built the CommonMark writer (`zmark-writer`) for the core's node
kinds. It wrote an extension node as its children, so a document
with a table, a footnote or a math span lost that syntax when it was
written back, and the CLI never offered `format`. M16 finishes it:
every built-in's syntax, and a faithful answer for the nodes of
extensions the writer knows nothing about.

Two problems have no local answer.

- A loaded or host extension declares node kinds, but nothing in its
  manifest or its trait says how a node is written as text. The
  inverse of a parse rule is not always one form, and a writer that
  guesses can lose text.
- The built-ins' delimiter characters (`~`, `$`, `=`) in plain text
  follow the reference's flanking rules, where a raw trigger next to
  a delimiter run counts as a letter and an escaped one as
  punctuation. Next to emphasis and other extension spans, no rule
  that looks only at the neighboring characters writes every case
  correctly. Some trees have no normalized form at all: nested
  display math such as `$$y$$$$y$$$$y$$` parses to a tree that no
  other text produces.

## Decision

- `to_common_mark_with(document, source, options)` writes every
  built-in's nodes in its own syntax: tables with alignment,
  strikethrough, task list items, footnote references and
  definitions, front matter (copied from its `source` attribute),
  description lists, math, wiki links and highlight marks. Autolinks
  are written bare when the bare form links again, and in angle
  brackets otherwise. Heading identifiers and smart typography add no
  syntax; text is escaped so their rules read it the same way.
  `to_common_mark(document)` stays the core-only writer.
- A node the writer has no rule for, from a loaded or host extension
  or a core node such an extension claimed, is copied from `source` by
  its span. Lines after the first lose the container prefix they
  carried and take the writer's own.
- A declarative manifest does not describe how its nodes are
  written. Extension format v1 stays as it is; the copy is exact,
  which a template written by an extension author cannot promise. If
  a consumer needs loaded nodes normalized, an optional manifest
  field can be added later without breaking v1 packages.
- `to_common_mark_with` checks its output. It parses the written text
  with the same options and compares the top-level blocks with the
  document's: kinds, the payloads that reach the HTML, and attributes.
  The blocks between the matching prefix and the matching suffix are
  written again, first with trigger characters raw, then escaped,
  then copied from `source`, one pass each. If the last pass still
  differs, the result is `source` itself. Every pass is linear, and
  there are at most four.
- `to_common_mark_unverified` writes in one pass without the check,
  for callers that want the speed and accept the rare difference.
- The writer writes a run of adjacent text nodes as one, so how the
  source split its text, at escapes or entities, does not change the
  output.

## Consequences

- `zmark format FILE` (with `--write`) and `zmark render --format
  commonmark` write normalized Markdown with `--builtin` and `--ext`
  extensions, and the CLI depends on `zmark-writer`. The writer is
  therefore published with the CLI, as decision 0057 foresaw: crates.io
  carries eleven crates, and `scripts/package-crates.sh` packages the
  writer with the others.
- Every example of the CommonMark spec and of every built-in's spec
  file round-trips in one unchecked pass, under its own extension,
  the GFM set, every built-in and none (`tests/extensions.rs`). So do
  the conformance kit's six behavior packages through the checked
  writer (`tests/loaded.rs`).
- On generated documents the check is rarely needed: in a seeded run
  of 280,000 documents under seven option sets, 34 needed a second
  pass or a copy, and all 280,000 round-tripped. Those documents are
  dense with delimiter characters; ordinary prose does not reach the
  check's fallbacks.
- The checked writer costs one more parse of its output. A caller
  that formats on every keystroke can use the unverified writer.
- A block that needed a copy keeps its source form, so `format` is
  not fully normalizing for such blocks. It stays idempotent: the
  second run takes the same path and copies the same text.
- A cargo-fuzz target, `round_trip`, checks the round trip and
  idempotence with every built-in, the GFM set or none, in the CI fuzz
  job and in the hour-long local runs.

## Amendment (1.0.0)

Before 1.0.0, the writer's one pass was run without its check over
every kind of document `written.rs` generates, 600,000 of each, and
its systematic mistakes were fixed. What the check is still for:

- runs of emphasis and extension delimiters tangled in one another,
  such as `*******b****a*`, about 5 in 1,000 documents made of nothing
  else;
- an emphasized bare link right after a letter;
- indented raw HTML after a description, or after a list whose last
  item is empty.

The check copies the source of such a block, and over 20 million
documents its text always read back the same. `written.golden` marks
the texts one pass gets wrong with `WRONG`, so a change that adds one
shows.
