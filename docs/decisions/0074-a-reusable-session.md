# 0074 — A reusable session

## Context

The benchmark battery's assessment measured short documents, the shape
of comments and chat messages. A 98-byte comment cost zMark 32,230
instructions to parse and render, where pulldown-cmark spent 10,287,
comrak 24,957 and cmark 27,397. About 10,700 of zMark's were fixed cost,
paid on every call whatever the input: roughly 15 allocations and their
frees (the arena's vectors, the open-block stack, the inline parser's
pools, the renderer's work stack and output), plus two tables built at
run time.

- The inline parser built its table of UTF-8 continuation bytes with a
  loop on every parse, about 780 instructions.
- `process_emphasis`, which runs for every paragraph and every closed
  link, filled a 3 × 256 table of extension delimiter bottoms, 6 KiB,
  on every call, though only an extension's delimiters ever read it.
- A parse with no extensions built its dispatch tables like one with
  them.

The allocations are the larger part, and a one-off call cannot avoid
them: a call that returns a document must give it storage of its own,
and a call that returns a string must free its working vectors. A
caller converting many documents can keep them, which needs somewhere
to keep them.

## Decision

Cut the fixed work every call does, and add a `Session` for callers
that convert one document after another.

- The continuation-byte table is built at compile time. The extension
  delimiter bottoms are a short list of the pairs a closer actually set,
  read with the stack bottom as the default. A parse with no extensions
  uses a static dispatch table.
- `zmark_core::Session` keeps every vector the parser and renderer grow,
  emptied, between documents: the arena's storage, the open-block
  stack, the per-block text maps (also pooled between blocks), the
  inline parser's pools, the renderer's work stack, and an output
  buffer. `Session::parse` and `try_parse` return a `Document` as
  `parse_with` and `try_parse_with` do; `recycle` takes a document's
  storage back; `render_html` renders into the session's buffer; and
  `to_html` does all of it in one call, checking the input limit first.
  The HTML is a `&str` borrowed from the session until its next render.
- One code path: `parse_with` and `render_with` are a session's code run
  with empty storage, which allocates nothing until the parse needs it,
  so a one-off call costs no more than before.
  Amended by decision 0088: with no extension registered, a session's
  `to_html` renders inline content straight from the scan, a second
  path held byte for byte to this one.
- A session holds capacity, never document state. Link definitions,
  problems, an extension's dispatch tables and its per-parse state start
  fresh for each document. Emptied vectors change their element's
  lifetime by collecting their empty iterator, which the standard
  library does in place for elements of the same layout; a unit test
  holds that the allocation survives.

The bindings keep their one-call functions for now. Each binding call
already pays for copying the source and the HTML across its boundary,
and a session object in four bindings and the C ABI is a larger promise
than the measurements yet ask for; the battery's next run measures the
wasm binding's small-document cost, and a binding session is added if
it shows a gap a session closes.

The addition is additive, which decision 0069 allows before and after
1.0, and keeps the core free of global state: the plain dispatch table
is an immutable constant.

## Consequences

Instructions per parse and render, native, against the code before this
decision:

| Document | One-off before | One-off after | Session |
|---|---|---|---|
| `word.md` (6 bytes) | 10,588 | 9,227 | 5,242 |
| `comment.md` (98 bytes) | 28,320 | 28,402 | 18,984 |
| `readme-head.md` (147 bytes) | 32,750 | 30,378 | 26,463 |

(The "before" column already includes decision 0073; the assessment's
32,230 for the comment predates it.) With a session the comment costs
less than cmark's or comrak's one-off call; pulldown-cmark's 10,287 is
the per-byte inline cost, which a session does not touch.

Large documents gain too, from the table `process_emphasis` no longer
clears for each paragraph: the 1 MiB ladder document's one-off parse
and render goes from 101.5M to 97.7M instructions.

A session that once converted a large document keeps that document's
worth of memory until it is dropped; the documentation says so.
`tests/session.rs` in `zmark-core` runs every specification example
through one session forwards and backwards, comparing the HTML, the
tree, the definitions and the problems with a one-off parse, and checks
that definitions and problems never reach the next document; the one in
`zmark-ext` runs every built-in extension's examples through one session
that changes option sets between documents.
