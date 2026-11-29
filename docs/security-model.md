# Security model

zMark turns untrusted Markdown text into HTML. This document states the
threat model, every security-relevant default and why it is set, the
boundaries the engine draws — reviewed again entry point by entry point
at the 0.1.0 gate — and the residual work that stays with the caller.
Nothing here may change silently: a change to any default below requires
a new decision record and an update to this file.

## Threat model

An embedding application renders text from untrusted authors (chat
messages, issue bodies, comments) and shows the result in a browser or
web view. The attacker controls the Markdown source and wants, in
increasing order of value:

1. **Broken pages** — output that corrupts the host page's markup
   (unbalanced tags that swallow following content).
2. **Content injection** — arbitrary HTML or attribute values in the
   output that the host application did not intend to allow.
3. **Script execution** — active content (`javascript:` URLs, event
   handlers, raw `<script>`) that runs in the page's origin.
4. **Resource exhaustion** — inputs whose parse time or memory use
   explodes, denying service to the embedding process.

A second attacker appears with loadable extensions: whoever authored a
package a host loads. That code is *not* attacker-controlled source
text; it runs inside the engine's extension sandbox, and the threat is
that it escapes the limits the sandbox promises (see "The Wasm
sandbox").

zMark is a *library*: it parses and renders, it does not sanitize to a
specific application policy and it does not serve the output. The
boundary this document draws is between what the engine guarantees and
what the host must still do.

## What the engine guarantees

- **Memory safety.** The workspace compiles with `unsafe_code = "forbid"`
  — with one carve-out: the C ABI crate `zmark-ffi` (decision 0028),
  where `unsafe` is confined to the `extern "C"` boundaries. Every one
  of those entry points validates its raw arguments before use (null
  pointers → `ZMARK_ERR_NULL`, lengths checked, UTF-8 validated) and
  wraps its body in `catch_unwind`, so no Rust panic and no invalid
  pointer dereference can cross the ABI. No other crate in the tree
  contains `unsafe`.
- **Bounded work.** The parser and renderer contain no recursion, no
  regular expressions, no global state and no quadratic-or-worse
  algorithms on adversarial input. The pathological suite
  (`crates/zmark-core/tests/pathological.rs`) ports the reference
  implementation's pathological inputs — deep nesting, delimiter runs,
  unclosed brackets, huge reference tables — and requires linear
  scaling, measured as time at n versus 10n. Deep-nesting inputs that
  overflow the call stack in naive implementations (the same suite runs
  nesting 10,000 deep) complete normally.
- **No panics on arbitrary input.** Property tests
  (`crates/zmark-core/tests/properties.rs`) feed generated inputs to
  the parser and renderer and assert no panic and deterministic output;
  the FFI and wasm-bindgen surfaces catch any panic that slips through
  and report it as an error value instead of unwinding into the host.
- **Spec-conformant escaping.** Text and attribute values are escaped
  per the CommonMark HTML rendering rules; NUL bytes are replaced with
  U+FFFD before inline processing, as in the reference parser.

## Defaults and why

### URL policy (safe destinations)

Link and image destinations are filtered by the renderer
(`basic_html::is_dangerous_url`). The default drops:

- `javascript:` and `vbscript:` — script URLs;
- `file:` — local resource access;
- `data:` — except `data:image/png`, `data:image/gif`,
  `data:image/jpeg` and `data:image/webp`, which are kept because
  embedded raster images are the one `data:` use with legitimate
  Markdown-document value and no script capability.

Matching is a byte-wise ASCII prefix comparison that ignores ASCII
case, as the reference implementation's does: URL schemes are
case-insensitive (RFC 3986, section 3.1), and browsers run
`JavaScript:alert(1)` exactly like `javascript:alert(1)`, so a
case-sensitive match would let every case variant through. (Before
0.3.0 the match was case-sensitive and this paragraph wrongly called
case variants relative URLs; the regression corpus now pins the
fix.) There is no Unicode normalization: look-alike confusables and
percent-encodings do not form a scheme a browser runs, so they render
as ordinary relative URLs. Anything that is not a dangerous scheme
(including `https:` and `http:`, which are unconditionally allowed)
renders as written, and a host that wants scheme allow-listing can
add it on top.

Relative URLs and fragments are allowed. URLs are percent-escaped for
attribute context; `&` and `'` are entity-escaped, so attribute
injection through a crafted URL is not possible.

Dropping is silent (the URL renders empty), matching the reference
ecosystem's behavior. Since 0.3.0 the rule is public API
(`basic_html::is_dangerous_url`), so extensions apply the same policy
to URLs they render: the built-in wiki links and the declarative
tier's `{target}` substitution both render a dangerous target as an
empty `href`. Tier-2 (Wasm) and tier-3 (host) extensions write their
own HTML and must call the same check, or an equivalent, on any URL
they emit.

### Raw HTML

The HTML renderer's default is **allow**: raw HTML in the source — HTML
blocks and inline tags — passes through to the output byte for byte.
This is required for CommonMark conformance (the specification's HTML
examples are byte-for-byte test cases; a default that escaped or
dropped raw HTML could not pass the 652-example suite) and it is what
hosts that want raw HTML expect.

Because raw HTML is the classic script-execution vector, hosts
rendering untrusted text either choose another raw HTML policy or
sanitize the output. Two other policies exist (decision 0054):

- **escape** renders every HTML block and inline HTML literal as
  visible text, escaping `&`, `<`, `>` and `"`, as comrak's
  `render.escape` does;
- **omit** replaces each one with `<!-- raw HTML omitted -->`, as
  cmark's safe mode does.

The policy covers raw HTML from the source only; the markup the
renderer and the extensions generate is not raw HTML. It takes
precedence over the GFM tag filter. The *default stays* `allow`, so
conformant output is what you get with no configuration.

`Options::safe()` (`zmark_options_create_safe` in C, `Options.safe()`
in the bindings, `--safe` in the CLI) is the preset for untrusted
Markdown: raw HTML omitted and nesting limited to 100. Explicit
settings apply after it.

### Limits

By default the engine imposes no nesting-depth or document-size
limits: limits that truncate structure change rendering output, and
the project never trades a spec example for a limit. The guarantees
instead are linearity (above) and the absence of recursion, so memory
use is O(input) up to a constant factor and no input depth overflows
the stack. The decision to keep the default unlimited is recorded in
decision 0010.

Two limits are available as options (decision 0054):

- **A nesting limit** caps how deep block quotes, list items and
  block-holding extension blocks nest. A marker past the limit is not
  a block start and stays in the text it would have opened, so nothing
  is dropped. The safe preset sets it to 100.
- **An input size limit** makes the entry points that can report an
  error refuse a longer source: `try_parse_with` and `check_input` in
  Rust, `ZMARK_ERR_TOO_LARGE` or a null handle in C, and an error in
  every binding and the CLI. `parse_with` cannot fail and ignores it.
  The safe preset sets none, because only the host knows its budget.

Two places do carry hard caps because they bound *engine-internal
work*, not the host's document:

- the inline machinery: a link label is at most 1000 bytes, a backtick
  run at most 1000 characters, an entity name at most 32 characters
  (`crates/zmark-core/src/inline/`);
- the extension hook surface: a line opens at most 16 extension blocks
  (`EXTENSION_OPENS_PER_LINE` in the block parser), so a hostile
  extension cannot spin the parse by re-opening itself endlessly.

## The boundaries, re-checked at the 0.1.0 gate

Every public entry point was read again with this threat model in hand.
What each boundary guarantees, and the tests that hold it:

### The Rust core (`zmark-core`)

The parse/render surface is pure computation: no I/O, no environment
access, no threads, no globals. Everything a render outputs derives
from the input text plus the registered extensions. The M7 span work
(`CloseCtx::take_text_map`/`set_text_map`, `Arena::iter`) added no new
inbound data: it moves engine-internal bookkeeping between nodes, and
the corpus-wide span-invariant test (validating every exported tree in
the 1158-case cross-binding corpus) fails the build if any span leaves
the source range.

### The declarative extension tier (the package manifest)

A third-party extension declares itself in a TOML manifest, and the
loader validates the manifest before anything loads: the name must
match `[a-z][a-z0-9-]*` (1–64 bytes); the nine built-in extension
names are reserved and rejected; kinds must be unique within the
manifest and each kind must be served by exactly one behavior entry;
trigger and attribute declarations are shape- and size-checked
(a `[[wiki_link]]` prefix/suffix is 1–16 bytes, and similar caps for
the other declarations); `[wasm] fuel` and `[wasm] memory_pages` must
be positive numbers. A rejected manifest is a load error naming the
offending field — never a silent default. On top of the per-package
checks, the CLI's package loader rejects duplicate extension names
across the loaded set and enforces each package's declared
`conflicts` before any parse runs.

### The Wasm sandbox (`zmark-ext-loader`)

Third-party extension packages are the untrusted-code boundary. The
loader:

- accepts only WebAssembly components: the wasmtime linker used for
  instantiation defines **no host functions at all**, so a component
  that imports anything fails to instantiate — the guest cannot call
  out: no filesystem, no network, no clock, no environment;
- runs every hook under a **fuel limit per call** (the manifest's
  `[wasm] fuel`, capped by the loader at 1,000,000,000 units) — a
  spinning or looping guest is stopped, not hung;
- enforces a **memory cap** (the manifest's `[wasm] memory_pages`,
  capped at 256 pages, 16 MiB) — an allocating guest traps instead of
  exhausting the host process;
- validates the manifest before anything loads: format version (same
  major, no greater minor), positive fuel/pages, kind and attribute
  shapes, reserved names;
- reports a guest trap as an extension error the document records —
  the host process never crashes on misbehaving guest code.

The hostile-fixture battery pins this: `hostile.wasm` (burns fuel),
`nohooks.wasm` (exports nothing the ABI wants), `pollution.wasm`
(pads memory), `minimal.wasm` (well-behaved control) in
`crates/zmark-ext-loader/tests/`, plus the manifest-rejection tests
and the `parse_manifest`/`load_component` fuzz targets in the fuzz
crate. A host that loads packages should still load only packages it
chose to trust: the sandbox bounds what a guest can *do*, not whether
its output is *good*.

### The C ABI (`zmark-ffi`)

Eleven C entry points: ten `unsafe extern "C"` functions
(`zmark_version`, `zmark_options_free`,
`zmark_options_enable_builtin`, `zmark_options_enable_host`,
`zmark_parse`, `zmark_document_html/problems/free`,
`zmark_render_html`, `zmark_string_free`) plus
`zmark_options_create`, which takes no pointers and is a plain
`extern "C"`. Each one:

- treats a null pointer as an error value (`ZMARK_ERR_NULL`), never a
  dereference;
- validates UTF-8 on every input string before handing it to the core;
- delegates to the `safe` module's internals, which run inside
  `catch_unwind` — the workspace keeps `panic = "unwind"` for exactly
  this — mapping a panic to `ZMARK_ERR_PANIC` and a message buffer,
  so nothing unwinds into a C, Swift, Python or JavaScript caller;
- returns owned allocations (`ZMarkString`, document handles) that
  the host releases with the matching `*_free`, each of which accepts
  null and tolerates a double free.

The `safe` module exposes the same behavior over plain Rust types for
the wasm-bindgen layer and tests, so every binding shares one reviewed
boundary instead of each building its own.

### The bindings (Swift, JavaScript, Python, C)

Each binding is a thin translation layer over the FFI or the safe
module: it converts types, never parses, and adds no `unsafe` of its
own. Every input crosses as a JavaScript string, and wasm-bindgen
copies the string's bytes into WebAssembly memory at the call
boundary — no shared buffer or typed-array view can be detached or
mutated while the engine runs.

### The tree exporters (`zmark-mdast`, `zmark-json`, `zmark-writer`)

All three are pure functions of the parsed tree and source. The JSON
exports go through `serde_json`'s escaping; mdast positions are plain
integers. The writer emits Markdown *source* — text a later `parse`
re-reads; it carries no execution semantics of its own, and its
escaping is verified by the 652-example round-trip and idempotence
gates. No exporter executes anything, reads anything, or touches the
network.

### The CLI (`zmark-cli`)

Reads the one file named on the command line, writes the result to
stdout, and loads extension packages only when `--ext` names them —
through the full sandbox above. No network access, no shell-outs, no
writes outside stdout.

## What a caller must still do

- When the source is untrusted, use the `escape` or `omit` policy (or
  the safe preset), or sanitize raw HTML in the output. The engine's
  job is conformance, a safe URL policy and these switches; full
  sanitization to a host-specific policy is not.
- Apply a Content-Security-Policy to the pages that show the output.
  CSP is the structural backstop for script execution; URL filtering
  alone is not.
- Set the input size limit, or size-limit inputs before handing them
  to the engine, if the host needs a cap (a chat message is not a
  book).
- Only load extension packages you chose to trust. The sandbox bounds
  compute and memory and removes all ambient authority, but it cannot
  judge whether a package's *output* is appropriate for your page.
- Keep context in mind: the HTML renderer produces fragment HTML, not a
  document; the host supplies the surrounding page and headers.

## Testing that backs this document

- `crates/zmark-core/tests/pathological.rs` — linear scaling on 14
  adversarial families, 10,000-deep nesting, fixed pathological cases.
- `crates/zmark-core/tests/properties.rs` — no panics, deterministic
  output, balanced structural tags, span bounds — 512 generated cases
  per property.
- `crates/zmark-core/tests/differential.rs` — 400 generated documents
  byte-identical to the reference implementation.
- `crates/zmark-core/tests/raw_html.rs` — both raw HTML policies on
  the 72 specification examples that hold raw HTML
  (`spec/raw_html/`), no raw tag surviving either policy on generated
  input, and the nesting and size limits; the differential suite
  compares `omit` with cmark's safe mode.
- `crates/zmark-core/tests/regressions/` — one file per bug found,
  with the reproducing input and the exact expected output.
- `crates/zmark-ext-loader/tests/` — the hostile-fixture battery,
  manifest-rejection tests, adapter failure paths.
- `crates/zmark-ffi` contract tests — null-pointer, invalid-UTF-8 and
  double-free paths on every entry point; the fuzz crate covers the
  manifest parsers and FFI input decoders.
- `crates/zmark-json/tests/schema.rs` — every span in every exported
  tree stays inside the source, across the whole 1158-case corpus.

Any change that weakens a guarantee above must come with a failing test
first — the suite is the enforcement mechanism for this document.
