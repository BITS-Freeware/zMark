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

- **Memory safety.** The workspace compiles with `unsafe_code = "forbid"`,
  with two shipped-crate exceptions. The C ABI crate `zmark-ffi`
  (decisions 0028 and 0105) confines `unsafe` to the `extern "C"`
  boundaries (including the incremental `zmark_incremental_*` ABI,
  which uses zero `transmute` over `zmark-incremental`'s lifetime-free
  `IncrementalDoc`). Status-returning operations reject null required
  pointers with `ZMARK_ERR_NULL` (while handle-returning constructors
  return a null handle with an optional error message), optional
  pointers (such as null options for defaults, null input with zero
  length, and null error buffers) are accepted as documented, and
  `*_free` destructors treat null as a no-op; pointer validity,
  alignment, writability, ownership, single-free, and lifetime
  contracts remain the caller's responsibility, as with any C API.
  Validated entry points check lengths and UTF-8, zero-initialize C
  hook out-slots before calling into the host, read a private
  allocation length prefix when freeing library-owned strings, and
  wrap entry points that invoke parsing, rendering, incremental edits,
  or host callbacks in `catch_unwind` (reporting panics as
  `ZMARK_ERR_PANIC` on status-returning calls or as a null handle with
  an optional error message on handle-returning constructors, so no
  Rust panic unwinds across the ABI; trivial `*_free` destructors and
  direct scalar readers such as `zmark_incremental_revision` perform
  no panicking core work). CI runs `zmark-ffi`'s tests (including the
  incremental ABI) under Miri. The optional
  crate `zmark-simd` (decisions 0087, 0100, 0103, and 0104), which the
  core uses only with its `simd` feature, targets little-endian x86-64
  (SSE2, SSSE3, and runtime-detected AVX2; no AVX-512), little-endian
  AArch64 (NEON), and little-endian `wasm32` `simd128` (shipped in the
  opt-in `pkg/html-simd` bundle). Its `unsafe` surface covers: (a)
  vector loads, stores, and instructions inside a safe search and
  classification interface; (b) `escape_html_into` (`String::as_mut_vec`,
  raw-pointer writes into spare capacity with UTF-8-safe reallocation
  before growth, and `Vec::set_len`); (c) unchecked raw writes into
  caller `&mut [u64]` mask arrays within checked block counts; and (d)
  SWAR `read_unaligned`/`write_unaligned` (`swar.rs` and
  `copy_clean_run_exact`). Loads and stores use 2-, 4-, 8-, 16-, and
  32-byte unaligned widths: every read stays strictly inside the input
  slice, while the SIMD HTML escape path intentionally performs up to
  8-byte overstores within reserved `BLOCK_SLACK = 400` bytes of spare
  capacity inside 64-byte blocks (using exact-width tail copies and
  writes with no overstore on the tail). Each `unsafe` block states why
  it is sound. CI runs Miri across the four **native** tiers (x86-64
  SSE2, SSSE3, AVX2, and AArch64 NEON) on every pull request — Miri
  does **not** interpret `wasm32.rs`. The `wasm32` `simd128` backend
  is verified instead by the standalone exact-page-boundary (`gap == 0`)
  upper-linear-memory cliff harness (`tools/wasm-simd-cliff/run.mjs`,
  run in release and debug profiles, testing both read-side and
  write-side linear-memory page cliffs with 1-byte out-of-bounds
  read/write trap proofs, mask sentinel checks, and 64 B+ pre-poison,
  keeping shipped Wasm free of test-only exports), differential fuzz
  replay (`crates/zmark-wasm/node-tests/wasm-diff-replay.mjs`), 32-mask
  GFM parity (`crates/zmark-wasm/node-tests/gfm-32mask.mjs`), the
  shipped near-boundary parity suite
  (`crates/zmark-wasm/node-tests/wasm-simd-cliff.mjs`, which packs
  inputs to `minGap <= 64 B`, measured `49 B` — a parity test against
  scalar `pkg/html`, not a 0-byte page-cliff overread trap test because
  `dlmalloc` metadata sits at the top of the heap and 16-byte vector
  overreads of 1–15 B cannot trap at a 49 B gap), and the cross-runtime
  contract suites. On native targets, the native fuzz target
  `fuzz/fuzz_targets/simd_scan.rs` compares every primitive (including
  `escape_html_into`) with a byte-at-a-time reference (it does not
  execute `wasm32.rs`). Both `zmark-incremental` (decision 0105) and
  the optional native-only `zmark-parallel` crate (decision 0101)
  compile with `#![forbid(unsafe_code)]`, leaving `zmark-core` free of
  threads. No other shipped workspace crate contains `unsafe`; outside
  the shipped workspace crates, only the non-shipped verification
  harnesses `tools/wasm-simd-cliff` (linear-memory cliff probing) and
  `fuzz/fuzz_targets/host_boundary.rs` (C ABI fuzzing) use `unsafe`.
- **Bounded work.** The parser, the renderer (including the hooks
  that render any node kind, which get their children rendered
  first), every built-in extension, incremental updates, the exporters
  and the CommonMark writer contain no
  recursion, no regular expressions, no global state and no
  quadratic-or-worse algorithms on adversarial input (decision 0063
  extends the parser's rule to every surface). The pathological suites
  (`pathological.rs` in `zmark-core`, `zmark-ext` and `zmark-writer`,
  and `streaming.rs` in the exporters) port the reference
  implementation's pathological inputs — deep nesting, delimiter runs,
  unclosed brackets, huge reference tables — add a family for every
  built-in, and require linear scaling, measured as time at n versus
  10n. Deep-nesting inputs that overflow the call stack in naive
  implementations (20,000 to 50,000 levels) complete normally. This
  matters beyond speed: a stack overflow is not a panic, so no
  `catch_unwind` could keep it from ending the host process.
- **Documents stay apart.** The parser and renderer keep nothing
  between calls except a `Session`'s emptied storage. One set of options
  may serve several threads, and a render hook may render another
  document: every extension that keeps something between hooks works on
  an instance made for that one parse or render, so no document's text,
  errors, or line ids reach another's (decision 0093). State behind a
  host's own callbacks is the host's to keep apart.
- **No panics on arbitrary input.** Property tests
  (`crates/zmark-core/tests/properties.rs`) feed generated inputs to
  the parser and renderer and assert no panic and deterministic output.
  At the C ABI boundary, `zmark-ffi` wraps entry points that execute
  core parsing, rendering, incremental updates, or callbacks in
  `catch_unwind`, reporting panics via `ZMARK_ERR_PANIC` (and an
  optional error buffer) on status-returning calls or a null handle
  (and optional error buffer) on handle-returning constructors instead
  of unwinding into the host (trivial `*_free` destructors and direct
  scalar readers such as `zmark_incremental_revision` perform no
  panicking core work); on WebAssembly, `zmark-wasm` builds abort and
  trap as a `WebAssembly.RuntimeError` on panic rather than returning
  an error value (matching `crates/zmark-wasm/src/lib.rs`).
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

The GFM tag filter is not a sanitizer. It escapes the `<` of nine
tags (`title`, `textarea`, `style`, `xmp`, `iframe`, `noembed`,
`noframes`, `script`, `plaintext`) and passes every other tag and
every attribute through. zMark checks every `<` in raw HTML, inline as
well as in blocks; cmark-gfm checks only the start of an inline node.
A browser ends a comment at `--!>` and a processing instruction or a
CDATA section at the first `>`, so a tag that CommonMark keeps inside
one inline node can be real markup, and cmark-gfm lets
`<!-- x --!> <script>alert(1)</script> -->` run its script. zMark
escapes it (decision 0064).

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

One rule keeps a construct linear that would otherwise not be: a GFM
table pads short rows with empty cells, and a wide header over many
one-cell rows would pad rows × columns cells. A table stops taking
rows once its padding passes `min(524,288, max(16,384, 32 × b))` cells
for the `b` bytes of rows it has read, so a document of n bytes pads
fewer than 53n cells; the remaining lines become a paragraph, as in
cmark-gfm at its own limit of 524,288 (decision 0070).

A second rule bounds the output. A link reference definition is
written once and every reference to it writes its destination and
title, so one long definition and many short references would write
their product. The reference links of a document may take
`max(n, 100,000)` bytes of destinations and titles for a source of n
bytes, in document order; a reference past that is left as literal
text and reported as a problem, as in cmark at the same limit
(decision 0080). The incremental update parses in full whenever the
kept links might not fit the new source's budget, so an update never
resolves a reference that a full parse would not.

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
  Whatever the option, those entry points refuse a source longer than
  `MAX_INPUT_BYTES` (4 GiB less one byte), because the tree stores
  offsets in 32 bits (decision 0072); `parse_with` panics on one.

Two places do carry hard caps because they bound *engine-internal
work*, not the host's document:

- the inline machinery: a link label is at most 1000 bytes, a backtick
  run at most 1000 characters, an entity name at most 32 characters
  (`crates/zmark-core/src/inline/`);
- the extension hook surface: a line opens at most 16 extension blocks
  (`EXTENSION_OPENS_PER_LINE` in the block parser), so a hostile
  extension cannot spin the parse by re-opening itself endlessly;
- what the extension hooks repeat (decision 0094): a line that has passed
  through 100 extension containers without a mark of its own for them
  opens no more, a block's text reaches the bracket hooks at most 16
  times over and 4 KiB more, and a host's or component's trigger hook
  sees at most 4 KiB of its line on each side;
- the `CommonMark` writer's line prefixes: past eight times the source
  and 64 KiB, lines that mean the same without their containers' markers
  are written without them, so nested containers and lazy lines cannot
  multiply.

## The boundaries, re-checked at the 0.1.0 gate

Every public entry point was read again with this threat model in hand.
What each boundary guarantees, and the tests that hold it:

### The Rust core (`zmark-core`)

The parse/render surface is pure computation: no I/O, no environment
access, no threads, no globals. Everything a render outputs derives
from the input text plus the registered extensions. The M7 span work
(`Arena::iter` and the text maps, which decision 0077 files under
their text nodes and no longer hands to hooks) added no new inbound
data: it is engine-internal bookkeeping, and
the corpus-wide span-invariant test (validating every exported tree in
the 1158-case cross-binding corpus) fails the build if any span leaves
the source range.

### The declarative extension tier (the package manifest)

A third-party extension declares itself in a TOML manifest, and the
loader validates the manifest before anything loads: the name must
match `[a-z][a-z0-9-]*` (1–64 bytes); nine built-in extension
names are reserved and rejected (decision 0049); kinds must be unique within the
manifest and each kind must be served by exactly one behavior entry;
trigger and attribute declarations are shape- and size-checked
(a `[[wiki_link]]` prefix/suffix is 1–16 bytes, `[[replace]]` output
growth is capped before allocation against the original source within
and across declarative packages, SPDX license expressions are checked
iteratively, and similar caps apply to the other declarations);
`[wasm] fuel` and `[wasm] memory_pages` must
be positive numbers. A rejected manifest is a load error naming the
offending field — never a silent default. The manifest is at most 64 KiB
and `spec.md` at most 4 MiB, package reads on disk stay bounded and
reject symlink escapes outside the package directory, and a component's
path stays inside its package. Declarative container `info` strings
escape HTML and apply the configured raw-HTML policy and tag filter. On
top of the per-package checks, the CLI and the bindings reject two
extensions of one name or with one node kind, and a package that
declares a conflict with a registered extension, before any parse runs.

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
  capped at 256 pages, 16 MiB) over all the guest's memories and tables
  together, and over what one call returns — an allocating guest traps
  instead of exhausting the host process;
- gives each parse and each render a **budget over all its calls** (a
  hundred times the per-call fuel and sixteen times the memory cap of
  returned data, crediting each call only for original source bytes
  handed over—never guest-produced HTML, attributes, repeated
  sliding-window slices, or `post_process` text rewritten or expanded
  by an earlier extension, enforced via a per-document source-length
  allowance in `post_process_with_credit`—and charging component
  instantiation against `[wasm] fuel` and the document budget), so a
  guest that stays just inside the per-call limits cannot hold a long
  document for hours, amplify its budget by nesting containers or
  chaining passes, or fill the host's memory with what it returns
  (decision 0095, amended);
- runs every parse and every render in an instance of its own, so
  nothing a guest remembers crosses from one document to another;
- validates the manifest before anything loads: format version (same
  major, no greater minor), positive fuel/pages, kind and attribute
  shapes, reserved names;
- reports a guest trap as an extension error the document records —
  the host process never crashes on misbehaving guest code.

The hostile-fixture battery pins this: `hostile.wasm` (burns fuel),
`nohooks.wasm` (exports nothing the ABI wants), `pollution.wasm`
(imports a function), `minimal.wasm` (well-behaved control) in
`crates/zmark-ext-loader/tests/`, components written in the tests as
text for each limit (`tests/sandbox.rs`), plus the manifest-rejection tests
and the `parse_manifest`/`load_component` fuzz targets in the fuzz
crate. A host that loads packages should still load only packages it
chose to trust: the sandbox bounds what a guest can *do*, not whether
its output is *good*.

### The C ABI (`zmark-ffi`)

The entry points of `include/zmark.h`, all `extern "C"` functions. The
caller remains responsible for C-level pointer validity (live, properly
aligned handles, readable input buffers of the declared length,
writable output storage, and documented handle lifetimes and
concurrency rules). Within that contract:

- status-returning operations treat null required pointers as an error
  value (`ZMARK_ERR_NULL`) rather than dereferencing them (while
  handle-returning constructors return null with an optional error
  message), documented optional pointers (such as null options for
  defaults, null input with zero length, and null error buffers) are
  accepted, and `*_free` destructors accept null as a no-op;
- every input string is validated as UTF-8 before handing it to the
  core;
- entry points that invoke the `safe` module's parsing, rendering,
  incremental update, or callback paths run inside `catch_unwind` —
  the workspace keeps `panic = "unwind"` for exactly this — reporting
  a panic as `ZMARK_ERR_PANIC` (with an optional error buffer) on
  status-returning calls or as a null handle (with an optional error
  buffer) on handle-returning constructors, so nothing unwinds into a
  C, Swift, or Python caller (trivial `*_free` destructors and direct
  scalar readers such as `zmark_incremental_revision` operate directly
  on the caller-supplied handle without entering panicking core paths;
  WebAssembly builds abort and trap as a `WebAssembly.RuntimeError`
  instead);
- owned allocations (`ZMarkString`, document and snapshot handles) are
  released once by the host with the matching `*_free`. Freeing a
  handle twice, freeing a non-library pointer, or using a handle or
  borrowed view after release is undefined behavior, as with any C
  allocation.

A struct the host fills (`zmark_host_vtable`, `zmark_highlighter`)
declares its size, and the library reads that many bytes and no more. It
refuses one that is shorter than 1.0's or sets a field the library does
not know (decision 0069). `zmark_update_in_place` needs the handle to
itself; every other call on a document takes it by shared reference, so
several threads may read one document. A document that is rendered again
and again reports a hook that fails each time once, so its list of
problems does not grow with the renders.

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
exports escape strings exactly as `serde_json` does, through a small
writer of their own that is tested against `serde_json` byte for byte
(decision 0068); mdast positions are plain integers. The writer emits Markdown *source* — text a later `parse`
re-reads; it carries no execution semantics of its own, and its
escaping is verified by the 652-example round-trip and idempotence
gates. No exporter executes anything, reads anything, or touches the
network. Each takes time in proportion to the document
(`crates/zmark-mdast/tests/scaling.rs`, and the writer's
`pathological.rs`): the mdast export once cost the cube of a list's depth
for lines of quote marks after it, found while mutation testing.

### The CLI (`zmark-cli`)

Reads the one file named on the command line (or standard input),
bounding file reads against `--max-input-bytes` before loading the
whole file, writes the result to stdout, resolves `check` diagnostic
line numbers in O(S + P log P), and loads extension packages only when
`--ext` names them — through the full sandbox above. No network access,
no shell-outs, no writes outside stdout.

## The surfaces added since 0.1.0, reviewed for M20

The 0.1.0 review above covers the engine as it shipped. M20 reviewed
every surface added since, with the same threat model, and fed each one
the fuzzing and pathological inputs the core had. What each surface
takes in, what could go wrong, and what holds it:

### Incremental updates (`zmark-incremental`, `zmark_update`)

An update takes the previous document, its source and a new source, and
reparses only the changed region. The risk is a tree that differs from
a full parse of the new source, which would let an edit smuggle
structure past whatever the host checked on a full parse. Every fast
path runs behind soundness guards that fall back to a full parse when
they cannot prove the untouched blocks unchanged, and each extension
declares how an update may treat it (decisions 0045, 0050 and 0056).
The property battery and the `edit_sequence` fuzz target hold every
update to a full parse: the tree, every span, the definitions, the
problems and the HTML. Fuzzing found one panic, a prefix compared as
text where it could end inside a character of the new source; it is
fixed and regression-tested. An update costs at most a full parse.

### Raw HTML policies and limits

Covered under "Defaults and why" above (decision 0054). The
`safe_preset` fuzz target checks, under the safe preset and under
`escape`, with every built-in, the GFM set or none, that no element
outside the renderer's own vocabulary survives, that `omit` leaves only
its own comment, and that no `href` or `src` holds a dangerous URL.

### Built-ins added since 0.1.0

`math`, `wiki_links`, `highlight` and `smart_typography` add only
fixed markup of their own. Math and highlight wrap their content in a
fixed element, and the content renders as ordinary inline content, so
the escaping rules and the raw HTML policy apply to it as anywhere
else. Wiki link targets go through the URL policy. Smart typography
changes characters in text, never markup. Each has a linear-time family
and a deep-nesting case.

### Syntax highlighting and highlighter callbacks

A registered highlighter, the built-in `zmark-highlight` or a host
callback in any binding, returns the inner HTML of a `<code>` element,
and the renderer inserts it as returned: it is host code, so the raw
HTML policy does not apply to it, and it must escape the code it
highlights (the renderer's `escape_html` is public for this). A
callback that fails renders plain code and reports a problem. The
`max_highlight_bytes` budget keeps blocks above a size from reaching
the highlighter at all.

### Declarative packages loaded from memory

`load_from_memory` (every binding, decision 0059) takes the text of a
manifest and a spec, never a path, and runs the same validation as a
package on disk. Only the declarative tier loads this way: a manifest
that names a component or host callbacks is refused. The `load_package`
fuzz target loads arbitrary manifests, renders their spec with the
result, and requires a one-line error otherwise. It found that an
`[[inline_span]]` open could start with a non-ASCII byte, which the
parser took as an inline trigger inside a character. The manifest now
requires a printable ASCII first byte, as `[wasm] inline_triggers`
already did (conformance case 21), and the parser ignores non-ASCII
trigger bytes from any extension.

### Extension option values

Option values are typed: a manifest or host declares each option's
type and default, the loader checks defaults against types, and a
value set through any binding must match the declared type or is
refused. Values reach a component's or host's `init` as data. They are
never interpreted by the engine.

### The host extension boundary

A tier-3 host answers block, inline, post-process and render hooks with
decisions: kinds, attributes, byte and column counts and claim ends.
The engine checks every decision against the host's declared kinds and
attributes and latches a protocol violation as a problem instead of
acting on it. The `host_boundary` fuzz target is a C host that answers
every hook from the fuzz input, through the real C ABI, then parses,
renders all four formats and updates. It found that a count could end
inside a UTF-8 character, which shifted every later span and let an
exporter slice inside a character. Counts now run on to the end of the
character they end in, a character counts as one column, a claim never
cuts a character reference, and the exporters take any span an
extension sets back to a character boundary instead of panicking. It
also found that a block-start count walked its whole length even past
the end of the line, so a host answering `u32::MAX` held the parser
for seconds on a short line; every count now stops at the end of its
line, so a host's answers cost no more than the input they count
over.

A render hook (`render_kind`, or the override that renders a claimed
item or heading) pulls a node's children as HTML. They used to render
when pulled, through a nested render, so each hooked level of nesting
took a level of the call stack: 50,000 nested quotes under a block
quote hook, or GFM task list items nested 3,000 deep, ended the process.
Children now render through the work stack before their node is
offered (decision 0061's M20 amendment), so a hook's depth costs heap
like every other walk. The tests run these depths on a 256 KiB
stack.

Slots (decision 0081) let a render hook's HTML be finished after the
render: a hook writes U+0000, a key, U+0000, and an extension that
fills slots replaces it. A document cannot write one, because the
parser turns every U+0000 in a source into U+FFFD before anything
renders, so no text, code, attribute or raw HTML from a document
reaches the slot search as a mark. While a filling extension is
registered, every mark that is not a valid slot, and every mark in a
filler's output, becomes U+FFFD, so filling never runs twice over its
own output. A filler's HTML is the host's own, trusted like any hook
output. A hook may render another document from inside a render; each
level of that nesting uses the call stack, so the host bounds it, as
it bounds any recursion of its own.

### Output formats in every binding

The JSON tree, mdast and CommonMark outputs (decision 0060) are the
exporters reviewed at 0.1.0, now reachable from every binding. M20 made
all three iterative and linear (decision 0063) and robust to spans an
extension sets anywhere. The `exports` fuzz target checks the streaming
writers against `serde_json`, compact and pretty, and that the output
parses back to the same value.

### Browsers, workers, edge runtimes and WebKit

The WebAssembly module needs no imports beyond its glue: no file
system, network, clock or threads. The Deno suite runs it with no
permissions granted, and the browser suites run it on a page and in a
module worker (decision 0062). Input crosses as a string copied into
the module's memory, so the host cannot change it during a parse.
`zmark-wasm` reuses indexed JavaScript callback slots and clips host
trigger lines to 4 KiB on each side.

### One-call HTML, sessions, native GFM / Stage-1 fast paths, and the HTML-only module

`to_html` and `Session::to_html` (decisions 0074, 0088, 0089, 0092, and
0097) render without building the tree nodes a document's text would
take. The default-on `native-gfm` feature (decisions 0099, 0104, and
0105; active on native targets and the default full Wasm module,
disabled via `default-features = false` in `./html`), the opt-in
`stage1` feature (decisions 0100 and 0104; native targets and opt-in
`./html-simd` Wasm), and the separate native-only `zmark-parallel` crate
(decision 0101) add specialized one-call and multi-core paths gated on
a non-delegable core-owned receiver-pointer token for canonical GFM.
The risk across all of them is output or limit handling that differs
from the tree path's, where the policies above are tested. Every path
enforces the same URL policy, raw-HTML policies, nesting limits,
table-padding bound (decision 0070), and document-order
reference-expansion budget (decision 0080); `stage1_tape.rs`,
`zmark-parallel/tests/parity.rs`, and
`zmark-parallel/tests/forced_cuts.rs` compare against independent tree
rendering (`parse_with` + `render_with`), `zmark-parallel/tests/lifecycle.rs`
compares against serial one-call rendering, and `fuzz/Cargo.toml`
configures `to_html` for selectable feature combinations. A session
keeps only emptied storage between documents. A call that panics leaves
the bindings' session behind, and the next one starts over. The
page-load WebAssembly module (decision 0075) is the same code with the
exporters, packages, and updates left out, and passes the same
contract.

### The release pipeline

Releases publish from the Release workflow through trusted publishing
after the maintainer approves the `release` environment, with no
long-lived registry tokens. npm packages carry provenance and PyPI
files carry attestations naming the workflow run (decision 0057's
amendment). GitHub Actions are pinned to commit SHAs with read-only
default permissions, and `cargo deny` gates every dependency.

## The review of December 2026

Before 1.0.0, the code added since M20 and every boundary above were read
again, with three programs searching beside the reading: one repeated
random fragments at growing sizes to find work that is not linear, one
answered every extension hook at random, and one wrote random documents
through the CommonMark writer and compared the HTML. The findings are
fixed: extensions that shared state between documents (decision 0093),
work that nested containers, brackets, delimiter runs, attribute lists,
and lazy lines multiplied (decision 0094), and three ways past the
sandbox's limits (decision 0095). The regression tests are listed below.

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
- `crates/zmark-ffi` contract and soundness tests
  (`crates/zmark-ffi/tests/soundness.rs`) — null-pointer, invalid-UTF-8,
  allocation-header, zeroed out-slot, and free-of-null paths on every
  entry point (checked under Miri); the fuzz crate covers the manifest
  parsers and FFI input decoders.
- `crates/zmark-core/tests/stage1_tape.rs` and
  `crates/zmark-parallel/tests/{parity,forced_cuts,lifecycle}.rs` —
  independent tree-oracle parity across tile sizes, raw-HTML policies,
  nesting limits, delegated-token spoof rejection, forced chunk
  boundaries, and reference-budget replay, plus lifecycle panic
  recovery and re-entrancy against serial one-call rendering.
- `crates/zmark-json/tests/schema.rs` — every span in every exported
  tree stays inside the source, across the whole 1,411-case corpus.
- `crates/zmark-core/tests/extension_boundaries.rs`,
  `crates/zmark-ext/tests/spans.rs` and the exporters'
  `untrusted_spans.rs` — counts and spans from extensions never land
  inside a character, and exports survive any span.
- `crates/zmark-ext/tests/tagfilter_matcher.rs` — the tag filter
  escapes a disallowed tag after a comment's `--!>` and inside a
  processing instruction or CDATA section, where a browser parses it
  as markup; `crates/zmark-ext/tests/cmark_gfm.rs` holds the output to
  cmark-gfm's on 4,511 documents, every difference explained.
- `crates/zmark-core/tests/hostile_hooks.rs` — an extension that
  answers every hook from random bytes and misuses every method the
  contexts offer cannot make the parser or the renderer panic, or a span
  leave the source; `hook_bounds.rs` holds the bounds on what hooks
  repeat.
- `crates/zmark-core/tests/run_instances.rs`, and `shared_options.rs` in
  `zmark-ext` and `zmark-ffi` — one set of options on several threads and
  in nested renders gives each document its own output, problems, and
  line ids.
- `crates/zmark-ext-loader/tests/sandbox.rs` — a component for each
  sandbox limit: many memories, a huge table, one string returned
  hundreds of times, and calls that each stay just inside their limit.
- The fuzz crate's twelve targets, including `edit_sequence`,
  `exports`, `safe_preset`, `load_package` and `host_boundary` (M20),
  each run for three minutes on every pull request and for an hour per
  milestone (results in `docs/testing/results.md`).

Any change that weakens a guarantee above must come with a failing test
first — the suite is the enforcement mechanism for this document.
