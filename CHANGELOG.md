# Changelog

All notable changes to zMark are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
the project does not use Semantic Versioning's breaking-change discipline
before 1.0 (versioning lives in decisions 0002 and 0003).

## [Unreleased]

### Added

- Display math blocks (decision 0107): with the `math` extension, the
  lines between two `$$` fences are one formula, blank lines and lines
  that look like Markdown included. The node kind is `math_block`, with
  the source in `value`; it renders as a paragraph holding one display
  span does, exports to mdast as remark's `math` node, and the
  CommonMark writer writes it back between fences.
- `@bits-freeware/zmark/html-simd`, an opt-in WebAssembly module for
  Markdown to HTML with the same JavaScript and TypeScript API as
  `@bits-freeware/zmark/html` (decision 0104). It is built with
  WebAssembly SIMD and the native GFM and Stage-1 paths, gives the same
  HTML byte for byte, and in Node converts the battery's 120 READMEs
  about a third faster than `./html`. It needs a runtime with
  WebAssembly SIMD, and holds its own size budget: 655,360 bytes raw
  and 258,048 gzipped. The `./` and `./html` modules stay free of
  WebAssembly SIMD.
- `Session::retained_bytes`, outside WebAssembly: the heap a session
  keeps for its next document, in bytes.
- `zmark_simd::escape_html_into`, which escapes text for HTML straight
  into a `String`, and `classify_tile_64` with `TileMasksMut`,
  `TileMaskMode`, and `TileBuf`, which classify 64-byte tiles of a
  document into separate masks (decision 0103).
- `zmark-parallel`, an additive native-only workspace crate (currently
  `publish = false`, decision 0101) that renders large CommonMark and
  GFM documents and multi-document batches across multiple threads
  while matching `Session::to_html` byte for byte. Keeps `zmark-core`
  thread-free, `#![forbid(unsafe_code)]`, and free of third-party
  runtime dependencies; `zmark-parallel` itself is excluded from
  WebAssembly. Includes `ParallelPool`,
  `PoolConfig`, `ParallelStats`, `ExecutionTier`, and `gfm_options()`.
- Persistent B-tree `IncrementalDoc` engine and strictly additive delta
  bindings across Rust (`zmark-incremental`), C (`zmark_incremental_*`),
  WebAssembly (default `@bits-freeware/zmark` module, decision 0029 and
  decision 0105), Python, and Swift, with exact revisioned HTML splices,
  lazy viewport rendering, `O(1)` persistent snapshots, monotonic
  revisions, and atomic rollback on error. The two C reports,
  `zmark_eager_edit_report` and `zmark_lazy_invalidation`, start with
  `struct_size` so a 1.x release can add fields to them (decision
  0069).
- Opt-in `stage1` feature on `zmark-core` (off by default in
  `zmark-core`, decisions 0100 and 0104): arena-free 16-byte POD block
  tape and tiled 64-byte SIMD structural classifier for one-call HTML
  (`Session::to_html` and `to_html`), available on native targets and
  in opt-in `@bits-freeware/zmark/html-simd`.
- `native-gfm` feature on `zmark-core` and `zmark-ext` (on by default
  in `zmark-core`, `zmark-ext`, `zmark-ffi`, `zmark-cli`,
  `zmark-python`, and default `@bits-freeware/zmark` Wasm; `#![forbid(unsafe_code)]`,
  decisions 0099, 0104, and 0105): canonical GFM one-call HTML fast path
  identified by a core-owned non-delegable receiver-pointer token with
  zero global state; disabled via `default-features = false` in the lean
  `@bits-freeware/zmark/html` bundle. The inline parser's text scan
  finds GFM autolinks and email addresses, so on the battery's 120
  package READMEs a GFM render takes 6% fewer instructions than through
  the `zmark-ext` extensions, none more than 2% more, and plain
  CommonMark takes as many as in a build without the feature.
- `Arena::extension_node` and `Arena::alloc_extension` (decision 0097)
  make an extension node. In a session they take the storage of one an
  earlier document dropped instead of allocating; the built-in
  extensions make their nodes with them.
- `Extension::link_from_scan`, `Extension::text_links` and `TextLink`
  (decision 0092): an extension whose pass over a leaf's text only
  links stretches of it says so, and finds the links in each run of
  text outside a link, so one-call HTML renders the leaves holding its
  text marks straight from the inline scan. The autolink extension
  declares it for email addresses.
- `Extension::parse_instance`, `Extension::render_instance`, and
  `CodeHighlighter::instance` (decision 0093): an extension that keeps
  something from one hook to the next answers with an instance for one
  parse or one render, so documents handled at the same time, or one
  inside another's hook, stay apart. The built-in footnotes, component
  extensions, and host extensions do.
- `Arena::set_attrs` sets an extension node's attributes in place.
- A budget for a component extension's calls over one parse or render
  (decision 0095), beside the limits on each call.
- `Extension::inline_from_scan` (decision 0089): an extension declares
  that it needs no leaf block's inline nodes beyond the leaves its text
  marks and node-making trigger bytes point to. With such extensions,
  one-call HTML renders every other leaf straight from the inline scan
  as it does with none; the GFM extensions declare it, so GFM converts
  with 12% fewer instructions on a 256 KiB document and the battery's
  120 READMEs about a fifth faster through a session, with the same
  HTML byte for byte.
- `zmark_core::to_html`, Markdown to HTML in one call (decision
  0088). With no extension registered, it and `Session::to_html`
  render each leaf block's inline content straight from the inline
  scan instead of building tree nodes and walking them, with the same
  HTML byte for byte: a 256 KiB README document converts with 21%
  fewer instructions, a short comment through a session with 28%
  fewer, and the battery's 120 READMEs about a quarter faster, level
  with pulldown-cmark. The C, Python, Swift and JavaScript one-call
  HTML functions take the same path.
- `zmark-core`'s `simd` feature and the `zmark-simd` crate (decision
  0087): on x86-64 and AArch64, the next line ending, the next stop
  byte of inline text and the next byte HTML must escape are found
  sixteen bytes at a time with vector instructions (SSE2, SSSE3 where
  the processor has it, and NEON). The output is the same; a 256 KiB
  README document parses and renders with 8% fewer instructions. Off
  by default: the vector code needs `unsafe`, which lives in
  `zmark-simd` alone, checked by Miri and a fuzz target.
- `Extension::text_marks` and `TreeCtx::marked_leaves` (decision
  0086): an extension declares the bytes its post-process pass looks
  for in text, the inline parser lists the leaf blocks whose text
  holds one, and the pass visits those alone when the parse can vouch
  for the list. Autolink declares `@`, so the email pass no longer
  walks the whole tree: GFM takes 5% fewer instructions on a 256 KiB
  document.
- `BlockStartCtx::source_line`: a block start hook's line as a slice of
  the source, borrowed for the document's life, so the nodes a hook
  builds can borrow their text. Table cells do.
- Extension brackets (decision 0082): an inline trigger opens a
  bracket with `InlineTriggerCtx::open_bracket(take, kind, attrs)`,
  and the content up to its matching `]`, across line breaks, becomes
  the children of one node, as an inline note `^[...]` needs. Hosts
  reach it through the trigger hook's bracket decision
  (`ZMARK_INLINE_BRACKET` in C, `{ kind, open }` in JavaScript,
  `{"kind": ..., "open": n}` in Python, `.bracket` in Swift).
  `InlineTriggerCtx::in_extension_bracket` tells a match that the next
  unbalanced `]` closes such a bracket; the autolink ends a URL there.
- `InlineTriggerCtx::literal_span` finds a span closed by a run of
  exactly as many trigger bytes, as a code span is found, in linear
  time; `InlineTriggerCtx::line` gives a trigger the borrowed line and
  a serial that is the same for every trigger on it (decision 0082).
- `Extension::inline_trigger_follow` and `Extension::block_start_bytes`
  (decision 0079): an extension declares the bytes that must follow
  one of its trigger bytes, and the bytes a line must begin with, for
  its hooks to act. Where they do not, the hook is not called and the
  text is not cut. Both have defaults that call the hooks wherever
  they were called before. Every built-in extension declares its own.
- Streamed extension rendering (decision 0076): an extension lists
  kinds in `Extension::stream_kinds` and writes their opening and
  closing through `render_open` and `render_close`, with the children
  rendered straight into the output in between, instead of collecting
  each child's HTML first. The hooks get a `StreamNode` (the node, its
  id, its position, and the arena).
- A page-load WebAssembly module (decision 0075):
  `@bits-freeware/zmark/html` converts Markdown to HTML with every
  built-in extension, the options and limits, problems and a
  highlighter callback, at 184 KiB gzipped where the full module is
  419 KiB. Its API is a subset of the full module's, so a page moves
  between them by changing its import. `scripts/build-wasm.sh` builds
  both.
- `zmark_core::Session` (decision 0074), for converting many short
  documents: it keeps the parser's and renderer's storage between
  documents. `parse`, `try_parse`, `recycle`, `render_html` and
  `to_html`; the HTML is borrowed from the session until its next
  render. A 98-byte comment costs 19,000 instructions through a
  session where a one-off call costs 28,400, and a one-word document
  5,200 where it costs 9,200.
- Every binding loads a declarative extension package from memory,
  from the text of its `extension.toml` and `spec.md`:
  `zmark_options_enable_package` in C,
  `ZMarkOptions.enable(packageManifest:spec:)` in Swift,
  `Options.enable_package` in Python and `Options.enablePackage` in
  JavaScript, through the new `safe::Options::enable_package` and
  `package::load_from_memory` (M17, decision 0059). The conformance
  kit's six packages run through every binding in the cross-binding
  suite.
- Extension option values: `set_extension_option` on the parse
  options in Rust and Python, `setExtensionOption` in JavaScript,
  `setOption(_:ofExtension:to:)` in Swift and
  `zmark_options_set_option` in C. A host extension declares options
  with typed defaults, and its `init` receives every value. A tier-2
  component's `init` receives the values set, not only the defaults.
- Incremental updates with loaded extensions: declarative packages
  derive their incremental class from their patterns, a tier-2
  manifest declares one in `[wasm] incremental`, and a host extension
  declares one when it is built (`full_parse`, `block_local` or
  `block_local_pass`).
- Python: `Document.update` and `Document.changed_spans`, which the
  other bindings already had.
- Every output format in every binding (M18, decision 0060): the JSON
  tree, mdast and the CommonMark writer's Markdown, byte for byte what
  `zmark render --format` prints. C gains `zmark_document_render` and
  `zmark_render` with `ZMARK_FORMAT_*` and `ZMARK_RENDER_PRETTY`;
  JavaScript `json`, `mdast` and `commonMark` on both document types,
  plus `render` and `renderWith`; Python `json`, `mdast`, `commonmark`
  and `render`; Swift `ZMarkFormat`, `render(_:pretty:)`, `json`,
  `mdast`, `commonMark` and `render(_:as:options:pretty:)`. The Rust
  safe layer gains `Format`, `OwnedDocument::render` and
  `safe::render`.
- A code-highlighter callback in every binding:
  `zmark_options_set_highlighter` with a `ZMarkHighlighter` in C,
  `Options.setHighlighter` in JavaScript, `Options.set_highlighter` in
  Python and `ZMarkOptions.setHighlighter` in Swift. A browser page
  can now highlight fenced code with its own highlighter. A failing
  callback renders plain code and reports a problem.
- A highlighting budget: a fenced block whose code is longer than
  `max_highlight_bytes` renders plain and never reaches the
  highlighter. It is in the Rust options, every binding
  (`zmark_options_set_max_highlight_bytes`, `setMaxHighlightBytes`,
  `set_max_highlight_bytes`) and the CLI (`--max-highlight-bytes`).
- Swift: `ZMarkDocument.update(_:)`, `changedSpans()` and
  `ZMarkOptions.enableHighlighting()`, which the C ABI already had.
- Python type stubs (`_zmark.pyi`, `py.typed`), checked against the
  compiled module by the Python suite.
- A binding parity check (`tools/parity.py`) in check.sh, which
  requires every C entry point to have a counterpart in every binding
  or a stated reason, and the generated table in `docs/bindings.md`.
- The cross-binding suite compares HTML, the JSON tree, mdast and
  CommonMark for all 1,411 cases.
- `Arena::set_children`, which replaces a node's child list at once,
  so a pass that rebuilds a long list stays linear.
- `BlockStartCtx::line_source_offsets`, the source offset of every
  byte of a block hook's line. Past a NUL, which the parser replaces
  with the three bytes of U+FFFD, a line position is ahead of the
  source, so `line_offset` plus a position is only right on a line
  without NUL bytes.
- Five fuzz targets (M20): `edit_sequence` (incremental updates
  checked against full parses), `exports` (the JSON tree and mdast
  against serde_json), `safe_preset` (no raw tag survives `escape` or
  `omit`, and no dangerous URL survives), `load_package` (packages
  loaded from memory) and `host_boundary` (a C host answering every
  hook from the input). All eleven targets run in the Fuzz workflow.
- A differential test against cmark-gfm 0.29.0.gfm.13 (M20): 3,511
  generated and fuzzed documents rendered with the GFM extensions on,
  every difference listed with its cause, its label and its reason in
  `tests/cmark-gfm/differences.json`. The pinned generator is
  `tools/cmark-gfm/gen_cases.py`.
- `InlineTriggerCtx::line_break_follows`, whether a line break follows
  the subject's current line, for a trigger hook that scans to the end
  of the paragraph as the reference's autolink scan does.
- Extension hooks for an application's own syntax and markup
  (decision 0061): `render_kinds`/`render_kind` render any core or
  extension node kind or decline, `InlineTriggerCtx::emit_node` claims
  a whole span from a trigger, and `begin_render`/`document_suffix`
  bracket every render. Host extensions get all of it, plus a front
  matter delimiter, in C, Swift, Python and JavaScript.
- Whole-document steps around the render hooks (decision 0081):
  `CoreNode` carries each node's `span` and the document's `source`
  (`source_text()` reads the node as written), and host extensions get
  the span in their own string units. A render hook may leave a slot,
  U+0000, a key, U+0000, which `fill_slot` fills once the render is
  over (`fillSlot` in JavaScript and Swift, `fill_slot` in C and
  Python), for a table of contents or identifiers that depend on the
  whole document. A hook may parse and render another document, now
  pinned in every binding.
- `heading_identifiers` and `footnotes` take an `id_prefix` option,
  for ids such as `user-content-intro` and `user-content-fn-1`.
- JavaScript: `UpdatedDocument.changedSpansUtf16()`, the change spans
  as UTF-16 offsets a JS string indexes with.
- An update in place (M21, decision 0068): `Editor::update_owned`
  takes the previous document by value and moves its unchanged blocks
  to the new source instead of copying them. Every binding has it:
  `OwnedDocument::update_in_place`, `zmark_update_in_place` in C,
  `updateInPlace` in JavaScript (with `changedSpans` and
  `changedSpansUtf16` on `Document`), `update_in_place` in Python and
  `updateInPlace(_:)` in Swift.
- `Extension::post_process_window` and `WindowCtx`: a whole-tree pass
  can settle an update's reparsed blocks alone. Heading identifiers
  and footnotes do when the edit keeps their slugs or labels.
- Arena methods for whole-subtree work: `copy_subtrees`,
  `track_changes` and `take_changes`, `into_rebased`,
  `release_subtrees`, `released` and `compact`, and the shared child
  list's `clear_children`, `take_children`, `set_children_from` and
  `reserve_children`.
- A benchmark scenario for the large note an editor holds open: 1 MiB
  in about 25,000 blocks, typed into a keystroke at a time.
- The C header carries its version: `ZMARK_VERSION_MAJOR`,
  `ZMARK_VERSION_MINOR` and `ZMARK_VERSION_PATCH`, with
  `zmark_version_major()` and `zmark_version_minor()` to compare the
  header a program was built with to the library it loaded. The
  header has an include guard and compiles as C++ (decision 0069).
- Release artifacts for the C library: an archive per platform (Linux
  x86_64 and aarch64, macOS universal, Windows x86_64) with the header,
  the static and shared libraries, a relocatable `pkg-config` file and
  the licenses. The Linux library needs glibc 2.17 and its soname
  carries the major version.
- The Swift package as a binary release: `CZMark.xcframework.zip` on
  each GitHub release and a release manifest, `Package.swift` at the
  repository root, so an app adds zMark by URL and version.
- Stability checks: `cargo-semver-checks` against the latest release
  for the Rust crates, a frozen baseline of the C header's
  declarations, and frozen copies of the tree schema, the extension
  world and the conformance kit's cases (decision 0069).
- `RELEASING.md` states the release cadence, how security fixes are
  released and how long each release line is supported.
- A trigger hook's window has a documented floor as well as its 4 KiB
  ceiling (decision 0094, amended): a host's hook in JavaScript,
  Python, C, or Swift sees the whole line when it is 4 KiB or shorter,
  and otherwise every whole character within 2 KiB of the trigger byte
  on each side; a component's hook sees every whole character within
  4 KiB on each side.

### Changed

- A `$$…$$` display span may have spaces and line endings just inside
  its dollars, as in comrak and remark: `$$ x $$` is math (decision
  0107). A single dollar keeps its guards.
- `zmark-simd` has its own version, below 1.0.0, starting at 0.1.0,
  which `zmark-core` pins exactly (decision 0106). Its API changes with
  the core's needs, a breaking change raising its minor number, and the
  release workflow fails a release that changed it without a new
  version. Its `Stage1Block` and the classifier that filled it are
  replaced by `classify_tile_64` (decision 0103).
- With the `stage1` feature, one-call HTML takes the fast path for any
  subset of the five GFM extensions, registered in any order, and with
  a code highlighter; with `native-gfm` alone it takes it for all five
  in any order, where both took only all five in the usual order
  (decision 0099, amended). The fast paths can be built for
  WebAssembly (decision 0104): the default module takes the native GFM
  path, and the `html-simd` module takes both.
- Footnote labels are folded with a Unicode 16.0.0 case-folding table
  generated into `zmark-ext`, in place of the `caseless` crate
  (decision 0102). It folds every scalar as `caseless` 0.2.2 did. The
  crates, the wheel, the npm package, the C library, and the Swift
  package carry its license, `LICENSE-UNICODE`.
- The WebAssembly modules build the crates off the hot path (the
  bindings' glue, the package loader, the exporters, and the TOML
  reader) for size (decision 0102). The full module, which now also
  holds `IncrementalDoc` and the native GFM path, is 586,879 bytes
  gzipped (decision 0029, amended).
- `Options.setMaxNesting`, `setMaxInputBytes`, and
  `setMaxHighlightBytes` in JavaScript throw on anything but a
  non-negative safe integer and leave the limit as it was. A value
  above the platform's largest size means no limit, where it wrapped
  around modulo 2^32.
- A block claim's `kind` is optional in JavaScript, Python, and Swift,
  and its length counts UTF-8 bytes.
- `zmark-simd` adds runtime per-function AVX2 / SSSE3 / SSE2 dispatch
  on little-endian x86-64 (no AVX-512) and portable ARMv8.0-A NEON
  64-byte Stage-1 structural classifiers, HTML escape masks, GFM
  autolink bigram scans, and table pipe/cell scans (decisions 0087 and
  0100); CI configures Miri across all four tiers and
  `fuzz/fuzz_targets/simd_scan.rs` mirrors all seven new primitives.
- Whitespace-only brackets after a shortcut link or image (such as
  `[a][ ]`) resolve `[a]` as a shortcut reference and leave the
  trailing brackets literal, following CommonMark 0.31.2 prose
  (decision 0066, amended).
- Fewer steps for raw HTML, table cells, and every line (decision
  0099). With GFM, raw HTML goes through the tag filter in whole
  stretches; a line inside a top-level HTML block goes straight to the
  block; a line's first byte names the extensions asked to start a
  block; a table cell the inline scan renders takes no work steps of
  its own; each line's end is found with one test for most words where
  it took three; and URLs are escaped eight bytes at a time. Output is
  unchanged. Per document over 120 timed READMEs, one-call HTML through
  a session takes 5.3% fewer instructions in CommonMark and 5.8% fewer
  with GFM, and converts 3% faster in CommonMark and 5% faster with
  GFM.
- The GFM tag filter rules out most raw HTML tags by the first letter
  of their name and compares a listed name only as far as it agrees,
  where since the security review it compared all nine listed names in
  full at every `<`. Output is unchanged. With GFM, a session converts
  twenty timed READMEs with 12% fewer instructions, and one holding
  nearly 3,000 tags with 40% fewer.
- Less work for each leaf block and table cell (decision 0097). With
  GFM, one-call HTML no longer walks the tree to find the leaves the
  scan renders when one pass over the nodes shows that it renders them
  all; table rows scan into one list of cells; a session reuses its
  extension nodes' storage; and each leaf's inline parse works in the
  session's buffers in place instead of moving them out and back.
  Output is unchanged. Through a session, a 256 KiB README document
  takes 4.4% fewer instructions with GFM and 1.3% fewer in CommonMark,
  and a 3,000-row table 15.5% fewer.
- One-call HTML with GFM renders strikethrough and email addresses
  straight from the inline scan (decision 0092): an extension's nodes
  stream from the scan when every kind it declares streams, holds
  inline text or nothing, and has no `render_kind` hook, so a leaf
  holding a `~` or an `@` no longer goes through the tree. Output is
  unchanged. With GFM, a session converts a 256 KiB README document
  with 4.3% fewer instructions and 4.3% fewer mispredicted branches,
  and the battery's 120 timed READMEs about 3% faster. An extension
  that declares `inline_from_scan` now also promises that its inline
  trigger makes nodes of its own kinds only. The full WebAssembly
  module's raw budget rises to 1,088 KiB (decision 0029).
- Inline cells own nothing (decision 0091): a cell's text is a slice
  of the leaf's text or a range of one string the parser keeps for
  decoded and replaced text, and an extension's node waits beside the
  pool, so the pool empties without a look at each cell. Output is
  unchanged. One-call HTML from a session takes 3.8% fewer
  instructions and 5% fewer mispredicted branches on English prose,
  and 3.1% fewer instructions on a 256 KiB README document.
- Parsing copies each leaf block's inline nodes from the inline scan
  into the tree in one walk (decision 0090): no list is counted first,
  each child list goes into the arena at once, and container spans
  widen as their lists end. Trees are unchanged. A 256 KiB document
  parses and renders with 5.2% fewer instructions in CommonMark and
  4.1% fewer with GFM.
- Branch-light scanning: every word search ends where its mask says,
  reading the last word of a text where the text ends instead of
  finishing a byte at a time; the tag filter, the character reference
  decoder, a code span's closing backticks and a bare link destination
  search a word at a time; and a named character reference is looked
  up among the names that share its first byte. Output is unchanged.
  The 256 KiB document takes 2.3% fewer instructions and 17% fewer
  mispredicted branches in CommonMark (15% with GFM), and text full
  of character references 12% fewer instructions.
- Block-phase short paths: a line inside a fenced code block that sits
  in the document itself, and a blank line when nothing but a
  paragraph is open, skip the container walk; a gathered text's copy
  is made with room for the line that ends its stretch; and a text
  span's two ends map with one line search. Output is unchanged. A
  4,000-line fenced block takes 12.7% fewer instructions and
  paragraphs between blank lines 10.5% fewer; the timed READMEs take
  2.6% fewer.
- GFM costs less over CommonMark: tables scan each row once and
  borrow their cells' text from the source, an inline trigger is ruled
  out by the byte after it when every hook on its byte names the same
  one, a line that no extension block start can take skips their
  setup, and the renderer looks up each extension node's kind once.
  Output is unchanged. With GFM, a 256 KiB document takes 16.0M
  instructions where it took 18.0M (CommonMark 14.4M), a 3,000-row
  table 35.6M where it took 45.7M, and a short comment 18.7K where it
  took 20.5K.
- The bindings' one-call HTML conversion (`renderHtmlWith`,
  `render_html`, `zmark_render_html`) parses and renders sources up to
  64 KiB in working storage the options keep between calls, and no
  longer copies the source (decision 0085). A short comment with the
  GFM extensions takes half the instructions it did.
- Extension declarations are read once per set of options (decision
  0084): the hooks that declare rather than act (`kinds`,
  `inline_triggers`, `block_start_bytes`, `stream_kinds`,
  `render_kinds`, `filters_html`, `option_decls` and the like) are
  read on the first parse or render and kept until an extension is
  registered or an option value is set. A short document with the GFM
  extensions takes a third fewer instructions.
- Math content is TeX source (decision 0082): `$…$` and `$$…$$` are
  found as code spans are, never parsed as Markdown, and the node is
  childless with the source in a `value` attribute. Breaking, before
  1.0. The CommonMark writer writes math back.
- The inline trigger hook gets a line id (decision 0082): the C hook
  `zmark_hook_trigger` takes `uint64_t line_id` before its out
  parameter and the Rust `TriggerHook` takes three arguments. The
  JavaScript, Python and Swift bindings convert each line once, so a
  long line full of triggers is linear where it was quadratic (40,000
  triggers: 3.3 s to 14 ms in JavaScript). Breaking, before 1.0.
- Less work per line, per leaf block, and per inline node (decision
  0077). A text that is one stretch of the source maps to it by its
  start and keeps no line record, a line of prose skips the walk over
  block starts, a leaf of plain text skips the inline phase, inline
  nodes attach with exact child lists, and the renderer writes them in
  a direct loop. Output is unchanged. A 256 KiB document of READMEs
  takes 30% fewer instructions as CommonMark (20.4M to 14.3M, where
  pulldown-cmark takes 11.6M) and 35% fewer with GFM (27.5M to 17.8M).
  Throughput on READMEs rises from 166 to about 230 MiB/s (115 to
  about 174 with GFM), and peak memory falls from 7.0 to 5.1 bytes per
  byte of input.
- A stretch of plain text is one text node (decision 0078). A mark
  that began no construct (a lone asterisk, a bracket pair that is no
  link, a literal backslash) no longer cuts the text around it into
  pieces, and neither does an extension's trigger byte where the
  extension cannot act. HTML is unchanged; trees, and the JSON tree
  export, have fewer text nodes. A decoded character reference and an
  escaped character stay nodes of their own.
- Reference links share a budget of expanded bytes (decision 0080):
  their destinations and titles may add up to the document's size, or
  100,000 bytes where it is smaller, as in cmark. A reference past
  that stays text and is reported as a problem.
- Each extension on a shared inline trigger byte is asked in
  registration order until one takes the byte (decision 0079). A hook
  that declined used to end the walk.
- An angle-bracket link destination with a line ending after a
  backslash is not a link, as in the specification, commonmark.js,
  and cmark after 0.31.2 (decision 0065's amendment).
- The autolink's email pass gives a piece cut from text that holds a
  decoded character reference its own span, where each piece took the
  whole text's span.
- The C `render_kind` hook takes the node's span as `source_start` and
  `source_end` before `out`, and the host vtable ends with
  `fill_slot`; Python's `render_kind` callback takes the span as a
  fourth argument (decision 0081). `render_kind` was never in a
  released version.
- Tables, strikethrough, highlight, math, wiki links, and description
  lists, terms, and items stream their HTML (decision 0076). Output is
  unchanged; a table-heavy README takes 29% fewer instructions, and
  table parsing builds per-byte offsets only for cells with escaped
  pipes.
- The WebAssembly and Python modules no longer export the C ABI's 27
  entry points, which they never called; the full WebAssembly module
  is 16 KiB smaller gzipped (decision 0075). `zmark-ffi` gains the
  features `c-abi`, `packages`, `exporters` and `incremental`, all on
  by default, and builds its `cross_reference` tool with the
  `cross-reference` feature.
- Less fixed work per parse (decision 0074): the inline parser's
  tables are built at compile time, and `process_emphasis` no longer
  clears a 6 KiB table for every paragraph and link.
- Fewer allocations per node (decision 0073): links, images, inline
  HTML, code and extension nodes render straight into the output, a
  table scans each row once, and link labels fold ASCII directly.
  Parse and render take 11% fewer instructions on a 1 MiB document,
  16% on 4 MiB of READMEs with GFM and 31% on a table-heavy README.
  `basic_html::escape_href_into` appends an escaped URL to a string.
- Compact node storage (decision 0072), the last breaking change before
  1.0. A node takes 60 bytes where it took 152 to 184, so a 4 MiB set
  of READMEs parses and renders in 32 MB at peak instead of 46 MB
  (41 MB instead of 59 MB with GFM). In the Rust API:
  - `Node::Link`, `Node::CodeBlock`, `Node::HtmlBlock` and
    `Node::Extension` hold their payload in a `Box`. Matching reads the
    same; building one takes `Box::new`.
  - `NodeId` and `Option<NodeId>` take 4 bytes; `NodeId::index` still
    returns a `usize`.
  - `NodeEntry`, `Arena::entry` and `Arena::entry_mut` are gone; use
    `Arena::kind`, `Arena::kind_mut` and `Arena::span`.
  - A source is at most `parser::MAX_INPUT_BYTES` (4 GiB less one
    byte): `check_input` and `try_parse_with` refuse a longer one with
    `InputTooLarge` whatever the options' limit, and `parse_with`
    panics on one. The bindings and the CLI report it as an input too
    large.
- The 1.0 API review (decision 0069). These are the last breaking
  changes before the freeze:
  - Types a later minor release may extend are `#[non_exhaustive]`:
    in `zmark-core`, `Document`, `Problem`, `InputTooLarge`,
    `ContinueOutcome`, `RenderedChild`, `CoreNode`, `LookCtx`,
    `Incremental`, `OptionError`, `Run`, `StartContainer`, `TreeCtx`,
    `WindowCtx` and `RawHtml`; the manifest types, `LoadError` and the
    sandbox's decisions in `zmark-ext-loader`; every mdast node and
    `Mdast`; the spec harness's `Example`, `Failure`, `ParseError` and
    `SectionFailures`; and in `zmark-ffi`, the safe layer's `Format`,
    `PanicReport`, `ParseError`, `ProblemReport` and `Updated`, with
    `HostHooks` and `HostError`. Match them with a wildcard arm and
    `..`. Build `HostHooks` from `HostHooks::default()` and set its
    fields; build `TreeCtx` and `WindowCtx` with their new constructors.
    A `Document` comes from parsing; the hidden `Document::from_parts`
    serves the incremental engine.
  - Internals the crates share are `#[doc(hidden)]` and outside the
    semver promise: `zmark_core::debug`, `zmark_core::parser::textmap`,
    `Options::begin_parse`, `sort_problems`, `parse_fragment`,
    `zmark_ext::slug_table`, `tasklist::scan_tasklist`, the
    incremental crate's region helpers and the loader's compiler
    internals.
  - The mdast node structs are public in `zmark_mdast::nodes`.
  - The C types use C's snake-case names: `ZMarkSpan` is `zmark_span`,
    `ZMarkHostVTable` is `zmark_host_vtable`, `ZMarkHighlighter` is
    `zmark_highlighter`, the hook types are `zmark_hook_*`, and so on
    for every struct.
  - `zmark_host_vtable` and `zmark_highlighter` start with
    `size_t struct_size`, which the host sets to `sizeof` of the
    struct. Later minor releases add hooks at their end, and a host
    built against an older header keeps working. A vtable or
    highlighter whose `struct_size` is missing, or that sets fields
    this library does not know, is refused with `ZMARK_ERR_INVALID`.
- The MSRV job reads the minimum Rust version from the workspace's
  `rust-version`.

- Faster parsing and updates (M21, decision 0068). Text borrows the
  source wherever it reads as written, children live in one shared
  list per arena, line ends and escapable bytes are found a word at a
  time, and extension names are shared. A 1 MiB note with GFM,
  footnotes and heading identifiers updates in about 6 ms natively,
  or 3 to 4 ms in place, where it took 41 to 54 ms. Figures are in
  `docs/benchmarks.md`.
- An update's changed spans start at the first block a whole-tree pass
  actually changed, not the first it touched.
- The WebAssembly module is about 24 KB smaller: the entity table is
  packed, and the bindings build the JSON and mdast exports without
  `serde`.
- API: `NodeEntry` no longer has a `children` field; read children
  through the arena. `Editor::update` returns a document that borrows
  only the new source. Extension kinds and attribute names are
  `Name`s (`ExtNode.kind`, attribute keys), and hooks take
  `impl Into<Name>`. Mdast fields that held a `serde_json::Value` hold
  a `zmark_mdast::Json`, whose numbers are a `zmark_mdast::Number`
  that holds only `i64` and `u64` values. `serde` is an optional default feature of
  `zmark-mdast` (`Serialize` for the tree) and `zmark-json`
  (`to_value`).
- The JSON and mdast exports keep the inline parser's text nodes with
  autolink on, except around an email address, and a link split from
  text that a character reference changed gets its own span
  (decision 0067).
- Breaking for host extensions: the C vtable gains
  `front_matter_delimiter`, `render_kinds`, `render_kinds_len`,
  `render_kind`, `begin_render` and `document_suffix` at its end (C
  hosts recompile), and a trigger hook may return `ZMARK_INLINE_NODE`.
  The Rust trigger closure returns a `TriggerDecision`. In JavaScript
  and Python, the trigger's column, a trigger claim's `take` and a
  bracket claim's `end` count the language's own string units (UTF-16
  code units, characters) instead of bytes.
- Breaking for host extensions: the C vtable gains `options`,
  `options_len` and `incremental` ahead of `init`, and `init` takes the
  option values. Python and JavaScript `init` callbacks receive them as
  one argument, and the Swift `initHook` receives a dictionary.
- `Package::root` returns an `Option`, `None` for a package loaded
  from memory.
- The manifest parser reads the TOML parse tree without serde, so its
  messages for structural type errors are its own (`kinds: must be an
  array of tables`). The wasm module's size budget is raised to 768 KiB
  raw and 320 KiB gzipped for the parser (decisions 0029 and 0059).
- The wasm module carries the three exporters, and its size budget is
  raised to 1 MiB raw and 400 KiB gzipped (decision 0060).
- `zmark_ffi` names the C structs and constants of the host extension
  boundary (`ZMarkHostVTable` and the rest) for Rust code written as a
  C host.
- The wasm module's gzipped size budget is raised to 432 KiB for the
  iterative rewrites that fixed deep nesting (decision 0029).
- `CodeHighlighter` gains a defaulted `take_error`, so a highlighter
  can report a failure into the document's problems.
- Breaking for code that matches `Mdast` exhaustively: the enum
  gains a hidden `Deferred` variant, which the export uses while it
  builds and never leaves in a finished tree.
- `zmark_json::to_value` says that it recurses once per level of
  nesting; `to_json`, which the bindings and the CLI use, does not.
- Only ASCII bytes are inline triggers. The parser ignores a
  non-ASCII byte in `inline_triggers` or `inline_skip_bytes`, and a
  manifest's `[[inline_span]]` open must start with a printable ASCII
  byte, as `[wasm] inline_triggers` already had to (conformance case
  21).
- A count an extension gives in bytes or columns never leaves the
  parser inside a character: `consume` and `seek_content` run on to
  the end of a character a byte count ends inside, and `consume_cols`
  counts a character as one column. An inline claim
  (`claim_with_content`) cannot cut a character reference or an
  escape, which stays whole after the claimed node. The inline trigger
  counts do the same: `emit_node` (which a host's node decision
  reaches), `emit_text` and `emit_link` run on to the end of a
  character, and `unput` unwrites a character whole.
- The mdast and JSON exports take a span an extension set past the
  end of the source, or inside a character, back to the nearest
  boundary before it instead of panicking.
- Releases publish from the Release workflow through trusted
  publishing, after the maintainer approves them, instead of by hand
  with registry tokens (decision 0057's amendment). npm packages carry
  provenance and PyPI files carry attestations naming the workflow run
  that built them.

### Removed

- `CloseCtx::take_text_map`, `CloseCtx::set_text_map`, and the
  `parser::textmap` module with its `TextMap` type (decision 0077). The mapping of a text to the source
  is filed under its text node, so text a close hook moves keeps its
  spans with no help from the hook.

### Fixed

- A list item whose last line is an extension block's closing fence no
  longer counts as ending blank, which made its list loose (decision
  0107).
- A GFM autolink's domain is checked a character at a time, not a byte
  at a time, as GFM §6.9 reads: `www.é_a.com` stays text, since the
  last two segments may not hold `_`, and `www.a_b.é.com` links.
  cmark-gfm 0.29.0.gfm.13 gets both the other way, stepping into the
  middle of `é` (decision 0064, amended).
- Delimiter runs that fail to close keep apart by kind, by custom
  quote, and by whether the closer can also open, so
  `~a *b a~~c~~ d~~ e*` renders `~a *b a<del>c</del> d~~ e*`.
- One-call HTML that has to build the tree after all builds it in
  place, and no longer runs an extension's parse and render hooks or a
  code highlighter a second time.
- A heading inside an extension's block, such as a definition list,
  gets an id when heading ids are on.
- Incremental updates start reused blocks at line starts, handle a
  lone carriage return as a line ending, and keep zero-length problems
  at an edit's edges.
- An mdast definition keeps its label as written through incremental
  updates, and an escaped pipe in a table cell stays a pipe.
- A footnote reference and its definition treat character references
  in a label the same way.
- `TextMap::map_span` uses binary search instead of a linear scan,
  paragraph visitation and `max_nesting` track state in O(1) per open
  frame, `zmark check` resolves diagnostic line numbers in O(S + P log
  P), and `spdx_expr` manifest validation runs iteratively.
- Task lists guard fresh-item starts, non-ASCII `wiki_link` prefixes
  stay valid on character boundaries, incremental updates preserve
  latched errors on identical-source fallback and compact detached
  footnotes, and `mdast` classifies unknown extension nodes
  consistently.
- `zmark-wasm` reuses indexed JavaScript callback slots, scopes the
  trigger-line decoder cache per hook with 4 KiB line clipping, and
  compacts checked-in bundle size (full 1,034,903 bytes raw / 436,470
  named-file gzip; HTML 450,844 / 194,730).
- `zmark-simd` gates vector backends on little-endian targets and
  enabled target features.
- A link no longer forms around a link when a bracket stands between
  the inner link and the outer closer: `[[a](b)[x]](c)` is the text
  `[`, the link `a`, and the text `[x]](c)`, as the specification and
  commonmark.js have it. cmark 0.31.2 nests the two (decision 0096,
  amended).
- One-call HTML with a registered extension that rewrites text at a mark
  and does not link from the scan gives the tree path's HTML when the
  mark is written as a character reference, such as `&#64;` for `@`. It
  had looked for the mark in the source bytes alone and rendered the
  leaf without the extension's pass.
- The CommonMark writer writes a link whose text is its own address as
  an autolink when the text is several text nodes, as an escaped
  character makes it. With GFM,
  `[a\-b@example.com](mailto:a-b@example.com)` came back as a bracketed
  link, and a second pass wrote the bare address; the first pass now
  does.
- The C interface and the safe wrapper pass Miri (decision 0028,
  amended): a problem table's messages stand in one buffer instead of a
  box each, moved after pointers into them were taken, and an owned
  document may be dropped by a function that takes it by value.
- One-call HTML with GFM keeps an email address's link in a paragraph
  when an extension's block hook puts text holding a `@` outside every
  paragraph, heading, and table cell. Such a document now goes through
  the tree (decision 0092's amendment); it had lost the address's text.
- The Swift XCFramework works on Intel Macs and in the iOS simulator on
  them. Its lists named the architectures `arm64`, `x86`, and `64`, so
  Swift found no library for `x86_64`, and the Intel simulator's library
  sat in the slice for devices.
- An incremental update after whole blocks were deleted reparses nothing
  after them. It had reparsed to the end of the document, or the whole
  document when it held definitions and brackets.
- An incremental update in a document's first block reparses that block.
  It had reparsed the whole document.
- The CommonMark writer's one pass, without its check, writes more
  documents right: a thematic break right after its own bullet, a list
  beside one copied from the source, a line break written as a
  character reference beside emphasis, a bare link in a link's text,
  and indented raw HTML in lists and quotes.
- A loaded extension's attribute list reads each value's character
  references once. It had read them twice, so `&amp;lt;` became `<`, and
  a quotation mark written as `&quot;` had ended the value.
- The CommonMark writer writes a raw tag behind a task box as it is. It
  had put a link reference definition in front of it.
- The delimiters of a loaded extension's span that may not cross lines,
  when they turn back into text, have their own spans. They had an empty
  one at the start of the document.
- The mdast export takes time in proportion to the document. A list
  followed by lines of block quote marks was compared with every list
  and block around it: 2,000 nested lists before 2,000 such lines, 8 KB,
  took 20 seconds. Many lists on one long line, and definitions deep in
  nested quotes, cost the square of their number.
- A paragraph or setext heading that follows link reference definitions
  in the same lines starts at its own text. Its span had covered the
  definitions, so the mdast export could put one after the paragraph,
  and the CommonMark writer moved an item's definitions out of the item.
- A soft break's span covers a whole `\r\n`, and a paragraph that a table
  cuts short ends with its last line, trailing spaces included.
- In the mdast export, a list ends before a block quote that follows it
  with no text of its own, and an item is `spread` for a blank line
  between its blocks, not for a bare `>` that opens the next one.
- An empty list item's span covers all the spaces and tabs after its
  marker, and a task list item's its box. It ended after five columns,
  or before the box.
- The span of a block that an extension opens, such as a footnote
  definition or a description, starts at the block's first byte. It had
  started at the start of the line, before the indentation and the
  markers of the quotes and lists around the block.
- The CommonMark writer writes a footnote reference that names no
  footnote as it is, `[^x]`. It had escaped the brackets, found that the
  text no longer read back as a reference, and copied the whole
  top-level block from the source instead of normalizing it.
- A block that a hook makes with `convert_paragraph`, keeping all of the
  paragraph's text in front, starts at the hook's own line. Its span had
  covered the paragraph in front of it too.
- A carriage return alone ends a line for the CommonMark writer and for
  `zmark check`'s line numbers, as it does for the parser. The writer
  took text it copies from such a source from the wrong line, and wrote
  one more copy of a definition each time a document went through it.
  What it writes no longer depends on the source's line ends, except in
  front matter, which it copies as it is.
- Links, autolinks, raw HTML and definitions follow the specification
  where they did not (decision 0096). `<a@b->` is no email autolink; a
  definition's title in parentheses holds no unescaped parenthesis, and
  its label has the 1,000-byte limit of a reference's label; `--->`,
  `??>` and `]]]>` close a comment, an instruction and a CDATA section;
  a destination in angle brackets keeps the spaces at its ends; and in
  a destination, a title or an info string, `\&amp;` is `&amp;` and
  `&#92;*` is `\*`. The last three copied cmark 0.31.2.
- **One set of options serves several threads and nested renders.**
  Footnotes of one document could appear in another when both rendered
  with one `Options` at the same time, and in a document rendered inside
  a hook; a component extension's or host extension's state and errors
  crossed the same way (decision 0093).
- An extension that misuses the hook contexts can no longer make the
  parser panic: `unput` stops at a delimiter run or bracket that may
  still match, `scan_run` after the trigger was consumed gives an empty
  run, and counts stay on character boundaries (decision 0094).
- A block hook that consumes bytes counts a character of several bytes
  as one column, as one that consumes columns always did.
- A NUL in a prefix an extension consumed no longer shifts the spans of
  what follows it on the line.
- The CommonMark writer keeps the nesting of a list that starts a list
  item, and round-trips more shapes: an empty item before a list,
  a lone tag that would start an HTML block, a definition before a
  paragraph continuation, a heading that needs more than one line, and
  numbers and dashes that would start a list or a break.
- `zmark render`, `check`, and `format` refuse packages that declare a
  conflict with each other or with an enabled built-in, as `ext check`
  did, and every command refuses two extensions that declare the same
  node kind.
- The package loader holds `spec.md` to the format's 4 MiB.
- A document that is rendered again and again lists a hook that fails
  each time once in its problems.
- After a session had parsed about 16.7 million leaf blocks, a code
  span that followed an unclosed backtick run in the same block stayed
  literal text: the backtick memo's entries keep the low 24 bits of a
  generation that counts every block the session parses, and past them
  no entry matched. Entries now compare those bits, and the memo
  empties each time they wrap.
- A trigger byte whose hook declined was invisible to the emphasis
  flanking rules, so with a host extension on `^`, `_a ^_ b` stayed
  literal text. `Extension::inline_skip_bytes` now defaults to none;
  strikethrough, highlight and declarative package spans declare their
  delimiter bytes (decision 0083). Breaking, before 1.0, for a Rust
  extension that relied on the old default.
- Code spans after an unmatched backtick run, as in
  ``` ``x `a` and `b` ```, rendered as literal text, following a memo
  bug shared with cmark 0.31.2 and cmark-gfm; they are now code spans,
  as in the specification and commonmark.js (decision 0082).
- A footnote definition, or any extension's block start, under a table
  row became a row; it now ends the table, as in cmark-gfm, whatever
  order the extensions were registered in (decision 0082).
- A run of unclosed `<![CDATA[` openers took time quadratic in its
  length (464 ms for 144 KB); an unclosed section is now remembered,
  as unclosed comments already were (decision 0080).
- Emphasis beside the punctuation marks and symbols of Unicode 14 and
  15, the emoji of 2021 to 2023 among them: the table that classes
  characters for delimiter runs was Unicode 13's, so `a*🫠*b` was
  emphasis here and not in cmark 0.31.2. The table is Unicode 15.1's,
  the same set as cmark's.
- After an engine panic in a binding's parse or update, an error a
  host extension had latched during the failed run stayed latched and
  was reported with the next document. The bindings now drop it, and
  a document recovered after a failed in-place update reports the
  errors of the parse that recovered it.
- With autolink registered before smart typography, as the `all` set
  registers them, smart typography's dashes, quotes and
  ellipses stayed inside math instead of going back to the source's
  characters. The email pass merged every run of text nodes, hiding the
  replacements; it now merges only the nodes an address touches
  (decision 0067).
- A render hook that declined a list item an extension had moved out
  of its list, inside a tight item, rendered it tight; with no hook it
  renders loose. Such an item now reaches the hooks as any item does.
- A host extension's `post-process` callback that declined one text
  node ended the pass, so the text nodes after it were never offered.
- A C document's problem list was laid out once, at parse time, so
  errors a host extension latched while rendering never reached C or
  Swift. `zmark_document_problems` now returns a list that includes
  them; earlier lists stay valid until the document is freed.
- Deep nesting no longer overflows the call stack anywhere: the JSON
  and mdast exports, the CommonMark writer and its verification,
  extension rendering, nested footnote definitions, the autolink
  passes, heading identifiers, the subtree copy of incremental updates,
  and render hooks with claimed items (GFM task list items overflowed
  at 3,000 levels) all work from explicit stacks. A render hook gets
  its node's children rendered before the node is offered, so it sees
  a node's descendants before the node itself. Each is tested at tens of
  thousands of levels.
- Inputs that were quadratic or worse are linear: a line of nested
  list markers (the thematic break scan), long lines full of
  extension triggers (line bounds), many text runs with email
  addresses (autolink merges), long lines and many nodes in the mdast
  positions, many link definitions in the mdast export, deep
  CommonMark writing, and deeply indented lists and footnotes, whose
  indentation every container rescanned (cubic: 2.8 s at depth 2,000,
  now 0.05 s).
- A list nested in a list decided the marker of its parent's next
  sibling list, so `- a\n  1. b\n\n+ c` was written with the wrong
  marker and read back as one list.
- Found by the new fuzz targets, each with a regression test: a table
  row after a NUL ran past the end of the source; an incremental
  update panicked when the old document's prefix ended inside a
  character of the new one; a non-ASCII trigger byte panicked the
  inline parser; a block hook's prefix that ended inside a character
  shifted every later span; an email autolink split a run that was
  not its source byte for byte as if it were; and an inline claim
  gave part of a decoded character reference the span of its first
  bytes. Later, the text a table keeps in front of its header had no
  map to the source, so its inline spans were counted in the text as
  rewritten (NULs replaced, `\|` unescaped, the ends trimmed); a wiki
  link there panicked the mdast export. A block-start `consume` walked
  once per unit of its count even past the end of the line, so a host
  that answered `u32::MAX` held the parser for seconds on a short line.
- A link reference definition kept a title that had more text after
  it on its line (`[a]: /url` then `"t" ok`), and links to it carried
  that title. The title is not part of the definition, as the
  specification, commonmark.js and cmark since 0.31.2 agree; the line
  stays paragraph text and the definition has no title. cmark 0.31.2
  as released keeps it, so the core differential explains that one
  difference case by case (decision 0065). Found by running the
  differential against a newer cmark build.
- Found by the cmark-gfm differential, each with a regression test:
  the autolink triggers `w` and `:` changed the emphasis flanking of
  the text around them; a `www.` domain at the end of a line that a
  line break follows was not linked, because the domain scan stopped at
  the line's end where the reference's runs on into the next byte;
  `http://a`, a one-character host, was not linked; and a document
  starting with a byte order mark kept it, so a heading on the first
  line was a paragraph (cmark skips it).
- Found by a random differential against cmark and commonmark.js,
  each with a regression test: an HTML block's opening tag was scanned
  by a copy of the tag rule that differed from the inline one, so an
  attribute without a value before another (`<b a c="d">`) made the
  line paragraph text, and `=` with no value (`<b a=>`) opened an
  HTML block. The block parser now uses the inline scanner.
- A lazy continuation line's leading spaces and tabs are no longer
  content: after a hard break they were dropped, but in a code span, in
  raw HTML and after a consumed definition they were kept, as cmark
  0.31.2 keeps them. The specification and commonmark.js remove them,
  and so does zMark now (decision 0066).
- Footnotes, checked against comrak: a definition nested in another
  now renders inside it with one backref, in reference order, and a
  description list in a definition after a blank line is a description
  list instead of paragraph text.
- `zmark_options_enable_host` freed the host's context when it refused
  a duplicate name but not when it refused invalid data, and the Swift
  binding leaked its box on a refusal. Every refusal now leaves the
  context with the host, and Swift releases it.
- Blank lines and definitions in list items (decision 0071). A line of
  only spaces or tabs inside a list item that holds content loses the
  item's indent and keeps the rest, so a whitespace-only line in a
  fenced or indented code block inside an item keeps its extra
  whitespace, as in cmark. `---` after a paragraph of only link
  reference definitions is a thematic break. An item that began with a
  definition no longer ends at a second blank line. A definition counts
  as a block when deciding whether a list is loose, as the
  specification and commonmark.js have it; cmark 0.31.2 and cmark-gfm
  usually leave such a list tight. A blank line before definitions at
  the end of a nested item no longer loosens the list around it. The
  CommonMark writer keeps a definition that stands directly in a list
  item in that item, so a list it loosens reads back loose.

### Security

- Declarative package templates are checked and rendered by one HTML
  tokenizer, a URL attribute must be filled by its substitution whole,
  and rendered `{children}` or `{info}` HTML is never substituted into
  an attribute.
- Declarative inline spans pair only runs of one repeated byte, so a
  declaration cannot take another syntax's delimiters, and a block
  container closes only once its children's continuation is known.
- A document's retained render problems stop at 64 entries and 16 KiB.
- `zmark-ffi` hardens C string ownership with a private allocation
  length prefix read by `zmark_string_free`, zero-initializes all
  twelve C hook out-slots before calling host callbacks, tightens
  slice/null/conflict checks, restores `update_in_place` parity with
  `update` on identical input, and updates `include/zmark.h` lifetime
  and span docs (together with Rust and TypeScript span docs), verified
  under Miri (`crates/zmark-ffi/tests/soundness.rs`).
- The Wasmtime component sandbox credits each call's document budget
  for original source bytes only (never guest-produced HTML,
  attributes, sliding windows, or `post_process` text rewritten by an
  earlier extension) and runs instantiation under `[wasm] fuel` charged
  to the document budget (decision 0095, amended).
- The package loader enforces symlink-contained bounded reads on disk,
  HTML-escapes and applies the configured raw-HTML policy and tagfilter
  to declarative container `info` strings and `{info}` slots, and caps
  `[[replace]]` expansion before allocation against the original source
  both within and across declarative packages; `zmark-cli` bounds file
  reads against `--max-input-bytes`.
- A fenced code block's language ends at any whitespace (decision 0096,
  amended). It had ended at a space or a tab, so a line ending or a form
  feed written as a character reference, as in `` ```a&#10;b ``, stayed
  inside the `class` attribute, where HTML reads it as the start of a
  second class name: an author could give a code block any class a
  page's style sheet or scripts act on.
- Inputs that took quadratic time no longer do: many lines in many
  extension containers, nested brackets under a bracket hook, long lines
  of a host's or component's trigger bytes, highlight and strikethrough
  runs side by side, and attribute lists. The CommonMark writer's output
  for nested containers with lazy lines grows with the source, not with
  its square (decision 0094).
- A component extension's memory limit covers all its memories and
  tables together and what a call returns, and a parse or a render has a
  budget over all its calls (decision 0095).
- A package's `[wasm] path` must stay inside the package.
- One long link reference definition and many short references no
  longer write an output quadratic in the input (16 MiB of HTML from
  a small document, under `Options::safe()` too): reference expansion
  is bounded by the document's size (decision 0080).
- The extension sandbox requires wasmtime 51.0.2, which fixes
  RUSTSEC-2026-0691, RUSTSEC-2026-0692 and RUSTSEC-2026-0693 against
  51.0.1 (reported by cargo-deny on 2026-12-18): a guest could abort
  the host through a nested entry on an async fiber, corrupt host
  memory through Winch's table operations, or panic the host through
  a garbage collection on another thread. zMark's sandbox builds
  wasmtime without async support and compiles with Cranelift, not
  Winch.
- The extension sandbox requires wasmtime 51.0.1, which fixes the
  advisories against 51.0.0 that cargo-deny reported on 2026-12-05
  (RUSTSEC-2026-0633 onward), among them guest-triggered host panics,
  a fuel amplification and missing Spectre guards on bulk memory
  operations.
- The crates require serde_json 1.0.157, which fixes RUSTSEC-2026-0649,
  RUSTSEC-2026-0650 and RUSTSEC-2026-0659 (reported by cargo-deny on
  2026-12-12). zMark parses no JSON from documents, and only a test
  uses `RawValue`; the requirement keeps every build that uses the
  crates on a fixed version.
- GFM tables bound the empty cells they pad to short rows (decision
  0070). A 24 KiB table with a 3,000-column header over 3,000
  one-cell rows rendered 90 MB of HTML with 3.6 GB of memory, under
  `Options::safe()` as well; a table now stops taking rows once its
  padding passes `min(524,288, max(16,384, 32 × its bytes))` cells, so
  that table renders 4 MB with 163 MiB, and output matches cmark-gfm
  wherever cmark-gfm's own limit applies.
- Blank lines after a deeply nested list cost time quadratic in the
  depth: 48 KiB of nested list markers followed by as many blank lines
  took 4.75 seconds, and larger inputs did not finish. A blank line
  after a blank line now stops at the first list the previous one
  reached, so the same input parses in milliseconds, and so do the
  variants with whitespace-only lines, block quotes, ordered lists and
  fences (decision 0071).

## [0.3.0-beta.1] - 2026-12-03

The first public release, a beta (decision 0057). It covers M12 ("editor-ready"), M13 (the raw HTML policies and
limits), M14 (the known gaps), M15 (the beta release) and M16 (the
CommonMark writer, finished).

### Added

- `zmark format FILE` writes a document back as normalized Markdown
  (`--write` replaces the file), and `zmark render --format
  commonmark` does the same as a render format, both with `--builtin`
  and `--ext` (M16, decision 0058). The CommonMark writer's new
  `to_common_mark_with` keeps every built-in's syntax: tables,
  strikethrough, task items, footnotes, front matter, description
  lists, math, wiki links and highlight marks. It copies the nodes of
  loaded and host extensions from the source, and it checks its output
  by parsing it again, writing a block more cautiously or copying it
  when it reads back differently. `to_common_mark_unverified` skips
  the check. A `round_trip` fuzz target covers the writer.

- Eleven crates, the libraries with the CLI and the C ABI crate, are
  ready for crates.io, the Python binding for PyPI as `zmark`, and the
  WebAssembly binding for npm as `@bits-freeware/zmark`, each with a
  README of its own (decision 0057). `scripts/check.sh` packages and
  builds every crate as crates.io users will receive it, and installs
  the npm tarball into an empty project to test it. A new Release
  workflow builds the crates, Python wheels for Linux, macOS and
  Windows, the sdist, the npm tarball and the C libraries, and tests
  each one. It publishes nothing. `RELEASING.md` gives the publishing
  steps.

- The mdast export carries extension nodes (decision 0055): tables,
  strikethrough, task items, footnotes, front matter and math as
  remark's nodes, and the highlight mark, wiki links, description
  lists and heading identifiers as nodes whose `data` names the HTML
  zMark renders. A host extension's node exports with its kind and
  attributes. The mdast fixtures compare 392 GFM, footnote, front
  matter and math examples with remark's trees; 343 match byte for
  byte, and the other 49 are listed with a label and a reason.
- Footnote documents update incrementally, 2.4x to 3.0x faster than a
  full parse (decision 0056). The extension API gains
  `Incremental::DocumentPass` and `Extension::owns_problem` for passes
  like the footnotes' one, and `BlockStartCtx::set_text_offsets` for
  blocks that rewrite their text before the inline phase.

- Raw HTML policies (decision 0054): `allow`, the default and the
  specification's behavior, `escape`, which renders raw HTML as text,
  and `omit`, which replaces it with `<!-- raw HTML omitted -->`.
  An optional nesting limit and input size limit come with them, and
  `Options::safe()` omits raw HTML and limits nesting to 100 in one
  call. The C ABI, every binding and the CLI (`--safe`, `--raw-html`,
  `--max-nesting`, `--max-input-bytes`) expose all of it. A source
  over the size limit is the new C status `ZMARK_ERR_TOO_LARGE` (8).

- Document updates through the C ABI (`zmark_update`, with the changed
  spans) and the JavaScript binding, within the wasm size budget
  (decision 0046).
- Built-in extensions for the editor: `math` (`$…$` and `$$…$$`),
  `wiki_links` (`[[target|label]]`), `highlight` (`==…==` as `<mark>`)
  and `smart_typography` (curly quotes, en and em dashes, and
  ellipses, matching `cmark --smart` byte for byte; decision 0051).
- One built-in registry behind every binding and the CLI: every
  built-in, plus the `gfm` and `all` bundles, is enabled by the same
  name everywhere, and the CLI gains `--builtin` (decision 0049).
- Incremental updates keep their fast path with extensions registered:
  each extension declares how an update may treat it, and every
  built-in except footnotes declares a fast path (decision 0050).
  Updates on GFM documents run 2.7x to 4.1x faster than a full parse.
- The extension API gains quote delimiters on the core's delimiter
  stack, `inline_skip_bytes`, `emit_text`, `TreeCtx::source`, and
  source spans for blocks a hook converts or widens.
- A micromark differential: 1,755 cases compared with micromark's HTML,
  with all 188 differences labeled and explained (decision 0052).

### Changed

- The version is `0.3.0-beta.1`. The crates depend on each other at
  that exact version.
- The JavaScript binding's `Options.enable_builtin` is now
  `enableBuiltin`, like the binding's other methods.
- The footnote tree keeps every definition where it was written
  (decision 0056). The HTML is unchanged, but a tree walker now finds
  definitions in source order, unreferenced ones included, and an
  unresolved reference as a `footnote_reference` node holding its
  literal text. `Incremental` has a new variant.
- An extension block that renders nothing leaves no line break, and
  is not passed to its parent's render hook.
- Renamed from Geist4 to zMark (decision 0048): crates `zmark-*`, the
  `zmark` binary, the `zmark_` C ABI and `zmark.h`, the `zmark` wasm and
  Python packages, the `ZMark` Swift package, and the
  `zmark:extension@1.0.0` WIT world. The repository moved to
  BITS-Freeware/zMark.
- The minimum supported Rust version, 1.85.0, now covers the library
  crates and bindings only; the CLI and the loader's `sandbox` feature
  follow wasmtime's, currently 1.97. The MSRV CI job had been building
  with stable and now really uses 1.85.0 (decision 0053).
- Problems are reported in document order.
- The safe Rust layer in `zmark-ffi` (`OwnedDocument::parse` and
  `update`, and `render_html`) returns `ParseError`, a panic or a
  source over the size limit, in place of `PanicReport`.
- Dependencies: wasmtime 51, toml 1.2.3, jsonschema 0.63, and, for the
  benchmarks only, comrak 0.55 and iai-callgrind 0.16.

### Security

- Dangerous link schemes are matched without regard to ASCII case, so
  `JavaScript:` is dropped like `javascript:`, and the URL policy now
  applies to wiki links from the built-in and from declarative
  extensions, which had rendered `[[javascript:alert(1)]]` as a live
  link. `basic_html::is_dangerous_url` is public so extensions can
  apply the same policy.

### Fixed

- The CommonMark writer judged an emphasis opener nested two levels
  down by the first character of the text before it instead of the
  last, so how the source split that text could change the marker it
  chose, and writing twice could differ.
- A code span holding only spaces and line endings keeps all its
  spaces, as the reference does: a line ending had counted as content,
  so one space came off each side.
- A list item whose marker is followed by a tab no longer has a span
  that runs past the end of the input: the padding is counted in
  bytes, not columns.
- Tables no longer turn non-ASCII text in their cells into mojibake
  (`é` had rendered as `Ã©`).
- Inline spans after a `\|` escape in a table cell, and the spans of
  the pieces an email autolink splits a text run into, point at their
  own source bytes.
- The mdast export's positions skip a leading byte order mark, as
  remark's do.
- Incremental updates no longer copy the rest of the document unchanged
  when an edit opens a fenced code block or an HTML comment that runs
  past the edited region.
- Tables give their rows and cells real source spans, and description
  lists enclose their terms, so spans and the tree exports are right
  for those nodes.
- An extension manifest error that quotes a value with a line ending in
  it stays one line (found by the newly enabled `parse_manifest` fuzz
  target).

## [0.2.0] - 2026-11-23

The post-0.1.0 roadmap: ext coverage, syntax highlighting, incremental
reparsing.

### Added

- Syntax highlighting (`zmark-highlight`): fenced code blocks rendered
  to CSS class tokens via syntect's syntax definitions (decision 0043).
  A `CodeHighlighter` hook on `Options` (off by default, returning
  plain code when absent or when the language is unknown) and the
  `--highlight` CLI flag turn it on; the hook escapes its own text with
  the renderer's public `escape_html`, so hook and renderer escape
  byte-identically. The wasm binding ships without the engine (decision
  0044).
- Incremental reparsing (`zmark-incremental`, decision 0045):
  `Editor::update` reparses only the changed region of a document,
  rebuilding the tree from a metadata checkpoint of the previous parse
  plus one fragment reparse, falling back to a full parse whenever a
  soundness guard cannot prove the untouched blocks unchanged. The
  benchmark shows updates 2.24×–2.27× faster than a full parse.

### Changed

- Coverage is measured with `--all-features` in CI, and the
  `zmark-ext` crate is gated at 90% line coverage (decision 0042).

### Fixed

- Two fallback-path arithmetic bugs in the incremental engine found by
  the new property battery: a subtract-with-overflow in the hard-boundary
  check when the first block follows leading blank lines, and an
  out-of-bounds slice when an edit deletes the first block of a longer
  document. Both regression-tested (`tests/regressions.rs`); existing
  tests were never weakened (decision 0040).

[Unreleased]: https://github.com/BITS-Freeware/zMark/compare/v0.3.0-beta.1...HEAD
[0.3.0-beta.1]: https://github.com/BITS-Freeware/zMark/compare/v0.2.0...v0.3.0-beta.1
[0.2.0]: https://github.com/BITS-Freeware/zMark/compare/v0.1.0...v0.2.0

First release: the full engine per the roadmap's M0 through M8.

### Added

- The full CommonMark 0.31.2 engine: block and inline phases matching the
  specification byte for byte (652/652 examples), with source spans on
  every node.
- Built-in extensions, each with a reference-verified spec suite:
  `strikethrough`, `autolink`, `tables`, `tasklist`, `tagfilter`
  (cmark-gfm semantics), `footnotes`, `front_matter`,
  `heading_identifiers` (GitHub slug semantics), `description_lists`
  (comrak semantics).
- The loadable extension format (decision 0023): declarative packages
  (inline spans, wiki links, fenced block containers, replacements,
  attribute lists) and sandboxed Wasm components with fuel and memory
  limits, validated manifests, and a conformance kit in `conformance/`.
- Host extension hooks for Swift, Python, JavaScript and C
  (decision 0035).
- Bindings: C ABI (`zmark-ffi`, the safety boundary), wasm/JavaScript
  (`zmark-wasm`), Python (`zmark-python`), Swift (`bindings/swift`),
  each verified byte-for-byte against the core across the whole spec and
  extension corpus.
- The mdast export (`zmark-mdast`): the tree as
  `mdast-util-from-markdown` shapes it, with UTF-16 positions; 667
  fixtures compared byte for byte against the reference implementation.
- The JSON tree format (`zmark-json`, `zmark/tree@1`) with a published
  JSON Schema (`docs/schema/zmark-tree-v1.json`) validated against
  every cross-binding case.
- The CLI: `render` (HTML, JSON, mdast), `ast`, `check`, `ext check`,
  `ext manifest`, `format`.
- The CommonMark writer (`zmark-writer`, `zmark format`): normalized
  output with HTML round-trip and idempotence guarantees over the whole
  spec.
- The cross-binding comparison: 1158 cases every binding must render
  byte for byte like the core.
- The fuzz matrix (five libFuzzer targets), the property and differential
  suites, the pathological scaling suite, and the regression corpus
  (see `TESTING.md`).
- The instruction-count performance gate (iai-callgrind) and the wasm
  size budget (decision 0029).

[0.1.0]: https://github.com/BITS-Freeware/zMark/releases/tag/v0.1.0
