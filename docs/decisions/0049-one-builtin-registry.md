# 0049 — One built-in registry for every binding and the CLI

## Context

The math, wiki-link and highlight-mark built-ins (decision 0047) landed in
`zmark-ext` but were reachable only from Rust. Every binding resolves
built-in names through `builtin_by_name` in `zmark-ffi`, whose list still
held the 0.1.0 set, so JavaScript, Python, Swift and C callers could not
enable the editor features M12 exists for. The CLI had no way to enable a
built-in at all: `render`, `ast` and `check` took loaded packages only.
The name list was also spelled out four times (the match, two error
messages and the doc comments), so a new built-in had to be added in
every place by hand.

## Decision

The registry lives in `zmark-ext`: `BUILTIN_NAMES` lists every accepted
name and `by_name` returns the extensions a name stands for, in
registration order. `zmark-ffi` delegates to it and builds its error
messages from the list, and the wasm, Python and Swift bindings inherit
it through the C ABI's safe module. `math`, `wiki_links` and `highlight`
join the registry, and `all` holds them between the inline extensions
and the tag filter (block structure, then inline triggers, then the
output filter, then the post-processing passes).

The CLI gains a repeatable `--builtin NAME` flag on `render`, `ast` and
`check`. Built-ins register first, in flag order, then `--ext` packages.
A package whose name is the name of an enabled built-in is a usage error
(exit 2), because two extensions under one name would make
`Options::by_name` ambiguous.

The format's reserved names (`docs/extensions/format.md`) stay the 0.1.0
set. Reserving `math` or `highlight` now would reject packages that are
valid under format 1.0, including the repository's own `highlight`
example; the CLI's clash check covers the case that matters.

The cross-binding corpus gains the three built-ins' spec files, so every
binding is held byte for byte to the core on them.

## Consequences

- A built-in added to `by_name` is reachable from every binding and the
  CLI in one change; `tests/registry.rs` in `zmark-ext` fails if a single
  built-in is missing from `all`.
- `all` now changes rendering of `$`, `==` and `[[` runs. Nothing
  published depended on the old `all`.
- The wasm module carries the three built-ins; decision 0046's size
  measurement is re-taken in the amendment to decision 0029 below.
