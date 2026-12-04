# 0059 — Portable extensions in every binding

## Context

The Fixed Choices make the declarative tier the portable one: an
extension written once in the standard format must work in every
binding, WebAssembly in a browser included. Until M17 only Rust and
the CLI could load a package, because the loader read a directory.
The C ABI, and so Swift, Python and JavaScript, could register
built-ins and host callbacks but not a declarative package.

Two more gaps sat beside it. Every declarative, sandboxed and host
extension sent each incremental update to a full parse, because
decision 0050 gave the loader's extensions the safe default. And the
format's `[options.*]` tables declared options that no host could
set: decision 0035 left option values for host extensions until
package loading reached the bindings.

## Decision

**Packages load from memory.** `package::load_from_memory(manifest,
spec)` takes the text of `extension.toml` and `spec.md`. The binding
or the host reads the files; the core still never touches a file
system. Every binding exposes it: `zmark_options_enable_package` in C,
`ZMarkOptions.enable(packageManifest:spec:)` in Swift,
`Options.enable_package` in Python and `Options.enablePackage` in
JavaScript, all through `safe::Options::enable_package`. The rules
are the directory loader's: the manifest is validated the same way,
`spec.md` must not be empty, and a name or a kind that is already
registered, or a declared conflict with a registered extension, is
refused with nothing registered. Only the declarative tier loads this
way. A tier-2 component needs wasmtime, which stays native-only, and
loads from a directory in the CLI and the Rust loader. A tier-3
manifest needs callbacks, which the binding's host-extension call
already takes.

**Option values.** The core's `Options` holds extension option
values: `set_extension_option(extension, name, value)` checks the
value against the type of the option's declared default, which the
extension reports through the new `Extension::option_decls`. Each
parse calls the new `Extension::begin_parse_with(values)`, with every
declared option's value in declaration order, in place of
`begin_parse` for an extension that declares options. A tier-2
component's `init` now receives these values instead of the
manifest's defaults. A host extension declares its options when it is
built (`HostHooks::options`, the vtable's `options` array, `options`
in the Python and JavaScript constructors, `options:` in Swift), and
its `init` callback receives the values: a slice of pairs in Rust, a
`ZMarkOptionValue` array in C, a dict in Python, an object in
JavaScript and a dictionary in Swift. Option declarations follow the
manifest's rules: at most 32, names matching `[a-z][a-z0-9_-]*`, each
declared once.

**Incremental classes.** A declarative extension derives its class
from its patterns. Inline spans, wiki links, block containers and
HTML filters keep no state between top-level blocks and run no pass,
so they are `BlockLocal`. Replacements and spans with `multiline =
false` rewrite text inside one block, so they are `BlockLocalPass`.
An attribute list takes a full parse: its block form attaches to the
block before it and removes its own paragraph, which crosses
top-level blocks. A tier-2 manifest declares a class in `[wasm]
incremental`, and a host extension declares one when it is built.
Both accept `full_parse` (the default), `block_local` and
`block_local_pass`. The whole-tree classes need promises about
problems and pass order that neither boundary can state, so they
stay with the built-ins. The examples `rot13` and `shout` declare
`block_local`.

**The manifest parser in the browser.** The wasm module parses the
TOML manifest itself, and the size budget of decision 0029 is raised
to pay for it. Measured with the `check.sh` pipeline, loading
packages first took the module from 467,885 raw / 192,709 gzipped to
885,874 / 354,796. Most of the increase was serde: the derived
deserializers for the manifest's spanned tables were 121 KiB of
unoptimized code, and the `toml` crate's serde layer another 57 KiB.
The manifest reader now walks the `toml` crate's own spanned parse
tree by hand, with the crate's serde feature off. The module then
measured 739,923 raw / 307,834 gzipped: the TOML parser, the
validation and its messages, and the declarative tiers' code. The
budget becomes 768 KiB raw (786,432 bytes) and 320 KiB gzipped
(327,680 bytes).

The alternative was a compiled form of the manifest that `zmark ext
compile` would write and the wasm module would read. It was measured
against the same split: validation and its messages are about half of
what is left, and a page can hand the module any bytes, so a compiled
form would need its own validator to stay safe against hostile input.
Two validators for one format can drift apart, and security comes
before size. One parser and one validator, the same in every binding,
is the choice.

## Consequences

- Each binding loads the conformance kit's six packages from memory.
  The cross-binding suite gains their 51 examples as cases with a
  `packages` field. Each runner reads the two files and loads them,
  and the driver requires the core's output to equal each example's
  HTML from `spec.md` before comparing the bindings with the core.
- `tests/incremental_loaded.rs` in `zmark-ffi` sweeps single edits
  and 24-step edit chains with each declarative package, the two
  example components and a host extension registered. Every update
  matches a full parse, and about four in five take the fast path,
  except the attribute lists, which declare a full parse. The
  property battery's syntax edit chain runs there too, with random
  lines in every loaded extension's syntax, under the same sets.
- The sweep found a host-extension bug: a `post-process` callback
  that declined one text node ended the pass, so the text nodes after
  it were never offered. It is fixed, with a regression test.
- Breaking changes for hosts, acceptable in the beta: the C vtable
  gains `options`, `options_len` and `incremental` before `init`, and
  `init` takes the option values. The closure surface's `InitHook`
  takes the values too. Python and JavaScript `init` callbacks receive
  them as one argument, and the Swift `initHook` receives a
  dictionary. `Package::root` is now an `Option`, because a package
  from memory has no directory.
- The manifest parser's messages for structural type errors are its
  own now ("kinds: must be an array of tables"), not serde's. TOML
  syntax errors still carry the `toml` crate's message and span.
- The wasm module has 19,846 bytes of gzip headroom. M18 adds the
  exporters and will measure again. M21 owes the module headroom back
  without removing features.
- The Python binding gains `Document.update` and
  `Document.changed_spans`, which the other bindings already had.

Amends decisions 0029 (the size budget), 0035 (option values for host
extensions) and 0050 (incremental classes for loaded extensions).
