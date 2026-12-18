# 0083 — Extension declarations are read once per set of options

## Context

A short document with the GFM extensions cost far more than the same
document without them, more than the extensions' own work explains.
One parse and render of a 98-byte issue comment took 19.8K instructions
in CommonMark and 33.6K with the GFM extensions; with a `Session`
reusing its buffers, 14.2K and 28.0K. pulldown-cmark takes 10.3K for
either.

Most of the difference was setup, repeated on every call:

- The parser built its table of block start bytes, and the inline
  phase its trigger tables, from every extension's declarations.
- The inline phase and the renderer each collected the kinds that hold
  inline text by calling every extension's `kinds()`, which builds a
  vector of declarations with their attribute schemas: 22 allocations
  for the table extension alone, twice per call.
- The renderer collected the streamed kinds and the kinds rendered
  through `render_kind`, cloned the extensions that filter raw HTML,
  and copied a node's list of kind hooks each time it offered the
  node to them.
- Every parse asked every extension for its option declarations to
  hand it its option values.

None of this depends on the document. Every declaration hook returns
the same answer for the life of the extension, in the built-ins, the
bindings' host extensions, and the loader's packages alike.

## Decision

- **The declarations are read once per set of `Options`** and kept
  with them, in a private `prepared` field filled on the first parse
  or render (`std::sync::OnceLock`, so options stay `Send`, `Sync`,
  and shareable between threads). The kept record holds the table of
  block start bytes, the inline trigger tables, the kinds that hold
  inline text, the streamed and hooked kinds with their extensions,
  the HTML filters, and each extension's resolved option values.
- **Changing the options drops it.** `Options::extension` and
  `Options::set_extension_option` clear the record, so the next parse
  reads the declarations again. A clone shares the record it was
  cloned with until either side changes.
- **Options without extensions read nothing.** They use one static,
  empty record, so the plain path allocates nothing for it.
- **The contract is written down.** The `Extension` trait and the
  extension API guide say which hooks are declarations, that they are
  read once per set of options, and that an extension whose
  declarations change must be registered on new options.

## Consequences

Instructions for one parse and render, before and after:

| Document | Mode | Before | After |
|---|---|---|---|
| Issue comment, 98 bytes | CommonMark, one call | 19.8K | 19.6K |
| | GFM, one call | 33.6K | 21.9K |
| | GFM, `Session` | 28.0K | 16.1K |
| README head, 147 bytes | GFM, one call | 34.8K | 22.8K |
| | GFM, `Session` | 31.8K | 20.1K |

- GFM on a short document now costs about 1.1 times CommonMark, where
  it cost 1.7 times.
- Options built for one call and dropped gain nothing: the bindings
  and command-line paths that rebuild options per call should keep
  them (milestone M23 does this for the bindings).
- A host whose extension changed its declarations between parses on
  the same options used to see the change; it no longer does. No
  extension in this repository or its bindings does this.
- The renderer borrows the kept lists instead of building its own, so
  offering a node to the kind hooks no longer copies its list.
