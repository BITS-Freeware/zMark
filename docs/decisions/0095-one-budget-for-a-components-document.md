# 0095 — One budget for a component's document

## Context

The sandbox for tier-2 components limits each hook call: 1,000,000,000
units of fuel, and 256 pages (16 MiB) of memory. The security model calls
an extension that tries to exhaust the host "stopped, not hung". A review
read that promise against the code and found three ways around it:

- **The memory limit was per memory.** The runtime asks its limiter about
  one memory at a time, and the limiter compared that one with the limit.
  A component may hold thousands of memories, each up to it.
- **Tables were not counted.** A table's entries live in the host's
  memory. One instruction could ask for four billion of them.
- **Calls add up.** A document makes a call for each of its lines and
  trigger bytes. A component that used just under a call's fuel each time
  held a document of a thousand lines for a quarter of an hour, and one
  that returned 16 MiB of attributes each time filled the host's memory
  with them, inside every limit there was.

## Decision

- **The memory limit is for the component**: all its memories and tables
  together, in every instance it is made of. A component also has at most
  16 memories, 64 tables, and 256 core instances, which cost the host
  something even when they are empty.
- **One call returns no more than the memory limit.** The strings of a
  list may all name the same bytes, so what a component returns can be
  far larger than what it holds.
- **A parse, or a render, has a budget**: a hundred times the fuel of one
  call, and sixteen times the memory limit of returned data. Each call
  adds a little to it first: 100,000 units of fuel and 100 for each byte
  of original source text it hands over, 4 KiB and four times those
  source bytes of output. Guest-produced HTML (`children` in `render`),
  attributes, and repeated lookahead or sliding-window slices earn no
  byte-proportional credit, so a component cannot amplify its own
  document budget by nesting containers. In `post_process`, the adapter
  tracks a per-document allowance initialized from `ctx.source.len()`
  and grants byte-proportional credit (`post_process_with_credit`) only
  for text nodes whose bytes still match their slice of `ctx.source`,
  so text rewritten or expanded by an earlier `post_process` extension
  earns zero proportional credit. Instantiation runs under the
  extension's effective `[wasm] fuel` limit and charges its startup fuel
  against the document budget. A hook that looks at its line and answers
  uses less than its call adds, so a long document never runs out by its
  length. A component that does heavy work (typesets a formula, draws a
  diagram) has room for a hundred calls at its own limit, which its
  manifest sets.
- **Running out ends the component's part in that document**, as every
  other limit does. The message says that it was the document's budget.
- **`memory.grow` past the maximum the module itself declares** answers
  -1, as WebAssembly defines, instead of ending the call.

The loader now also holds a package to three rules the format states or
implies. `spec.md` is at most 4 MiB. `[wasm] path` stays inside the
package: relative, with `/` between its parts and no `..`, so a package
means the same wherever it is installed. And two extensions of one
session do not declare the same kind, in the CLI as in the bindings; the
CLI's `render`, `check` and `format` also hold the set to its declared
`conflicts`, which only `ext check` did.

## Consequences

- What a hostile component can cost is known before it runs: about a
  hundred calls at its limit, plus a cost linear in the document.
- A component that needs more than a hundred calls' worth of its own
  limit in one document raises `[wasm] fuel` in its manifest, where the
  person who installs it can see it.
- The limits are in the format's table, and `tests/sandbox.rs` holds each
  of them with a component written for it.
