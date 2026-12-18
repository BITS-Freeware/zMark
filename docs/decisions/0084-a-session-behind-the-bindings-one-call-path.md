# 0084 — A session behind the bindings' one-call HTML path

## Context

`Session` (decision 0074) keeps a parse's working storage between
documents, so a stream of short documents allocates almost nothing
after the first. Only Rust callers could use it. Every binding's
one-call conversion (`renderHtmlWith` in JavaScript, `render_html` in
Python, `zmark_render_html` in C and Swift) went through the document
path instead: it copied the source into a shared string, cloned the
options into the document, parsed, rendered, and freed it all. For a
98-byte comment with the GFM extensions that is about 4,000
instructions of allocation and copying on top of the 16,000 the
conversion itself takes.

The bindings' options objects live as long as the host keeps them,
usually for the life of a page or process, and every one-call
conversion passes one.

## Decision

- **The options keep a session.** `safe::Options` and the C options
  handle hold a `Session` behind a mutex, and the one-call HTML path
  parses and renders in it, then copies the HTML out. Nothing about a
  document carries over: the session keeps only emptied storage.
- **Only short sources use it.** Sources up to 64 KiB convert in the
  session; larger ones convert one-off. A large document's own work
  outweighs the allocations, and a session that grew to hold it would
  keep that storage for as long as the options live.
- **A busy session is skipped, not waited for.** A call that finds the
  mutex held by another thread converts one-off. A call that finds it
  poisoned by a panic starts the session over and clears the poison.
- **The source is not copied.** The one-call path parses the caller's
  string where it lies; only the document path, whose result outlives
  the call, keeps a copy.
- **A clone starts empty**, so cloned options share no storage.

## Consequences

- A stream of short documents through the bindings costs what
  `Session` costs in Rust. Instructions for one conversion through
  `safe::render_html`, the path every binding takes, before and after
  this decision and 0083:

  | Document | CommonMark | GFM |
  |---|---|---|
  | Issue comment, 98 bytes | 21.9K → 15.2K | 37.3K → 17.6K |
  | README head, 147 bytes | 21.9K → 18.1K | 37.7K → 20.6K |

- Options hold the storage the largest short document needed until
  they are dropped. In WebAssembly this changes nothing, since linear
  memory never shrinks; elsewhere it is bounded by what 64 KiB of
  Markdown needs. The C and Rust documentation say so.
- Errors that hooks latch during a one-call conversion are discarded
  with the call, as they were with the document the old path built and
  dropped.
- The document path (`parse`, then `html`) is unchanged.
