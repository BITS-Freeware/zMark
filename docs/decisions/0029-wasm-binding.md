# 0029 — The WebAssembly binding: one glue, checked in, with a size budget

## Context

M7's second binding (m7-2) is JavaScript. The core already builds for
`wasm32-unknown-unknown`; the question was the boundary it binds through,
the panic strategy available on that target, and how callers get the glue
and types without a Rust toolchain. No size budget had ever been recorded
for the WebAssembly build, though the browser use case — a Markdown
editor's renderer — is exactly the one that pays for every byte.

## Decision

`zmark-wasm` binds through `zmark-ffi`'s safe module, not through the C
ABI's raw pointers and not through any core internals: one unsafe boundary
(decision 0028) shared by every binding, with this crate itself fully
safe under the workspace's `forbid(unsafe_code)`.

The crate builds as `cdylib` plus `rlib`: the cdylib is what
wasm-bindgen post-processes into JavaScript glue, the rlib lets host-side
`cargo test` pin the contract before any WebAssembly is built.

wasm-bindgen 0.2.130, crate and CLI pinned together (the CLI rejects
mismatches); CI installs the CLI at the same version.

The checked-in glue is generated with `--target web`: one ES-module API
for browsers, Node, and bundlers. `init` takes no argument in a browser
(fetch) and explicit bytes in Node or a wasm-only environment. The glue,
the TypeScript declarations, and the `.wasm` live in
`crates/zmark-wasm/pkg/`, checked in like the C header so callers never
need a Rust toolchain. `scripts/check.sh` regenerates into a scratch
directory and compares the text parts (the JS glue and both `.d.ts`
files) byte for byte; the `.wasm` cannot be compared across machines
because rustc embeds platform-specific paths in panic locations, so its
correctness is pinned by running the Node harness twice — against the
freshly built glue (current source behaves) and against the checked-in
`pkg/` (the committed artifact behaves; a stale `pkg/` fails its own run
the moment a fix changes behavior). The size budget is measured on the
fresh build.

Errors are JavaScript `Error`s: option and parse results map the safe
module's `Result`s onto thrown errors. Optional arguments use paired
functions (`parse`/`parseWith`, `renderHtml`/`renderHtmlWith`) because
wasm-bindgen cannot express `Option<&T>` for an exported struct.

Panic strategy: `panic = "unwind"` is unavailable for the prebuilt
wasm32-unknown-unknown standard library, so the build uses the default
abort. A stray panic becomes a loud `WebAssembly.RuntimeError`, never
silent corruption. The safe module's `catch_unwind` compiles unchanged;
on WebAssembly it simply never fires, and host tests keep covering it.

Size budget, enforced by `scripts/check.sh` on every run and in CI: the
checked-in `zmark_bg.wasm` stays under 512 KiB raw and 192 KiB after
`gzip -9`. The artifact measured by the budget is post-processed with
`wasm-opt -Oz --enable-bulk-memory --strip-debug` (binaryen, installed
with `brew install binaryen` or `apt-get install binaryen` on macOS and
Linux; `check.sh` requires it): `-Oz` optimizes the module and
`--strip-debug` drops the wasm name section, which was 97 KiB of function
names that only aid stack traces. Windows CI has no package-manager
binaryen, so it downloads the official per-platform release tarball
(`binaryen-version_133-x86_64-windows.tar.gz`) pinned to the checksum the
project publishes for it, version and checksum bumped together, and
extracts only `binaryen-version_133/bin` — the tarball also carries a
~470 MB `lib/binaryen.lib` nothing here uses. Git Bash's GNU tar cannot
chdir to a backslash drive path (`D:\a\_temp/...` fails with "Cannot
open: No such file or directory" even after the directory is created),
so the extract step resolves `$RUNNER_TEMP` and `$GITHUB_WORKSPACE` to
POSIX form with `cygpath -u` and falls back to the cd form and then the
System32 bsdtar. The m7-2 baseline measured 418,381 bytes raw and 146,525
gzipped. In m7-5 the host-extension callback surface (the shared
`zmark-ffi` host machinery plus the wasm crate's JS interop for
closures, decision 0035) pushed the unoptimized build to ~530 KiB raw /
~180 KiB gzipped, over both lines; fat LTO with one codegen unit and
the wasm-opt step bring the shipped artifact to 400,563 raw / 164,818
gzipped — smaller raw than the m7-2 baseline, and a gzip number that
no longer fits the old 160 KiB line with room for anything. The gzip
budget is therefore amended 160 → 176 KiB (~5% headroom over the
measured artifact) rather than trip on every following binding change.
Transfer size is what an editor's page load pays; the raw bound covers
uncompressed local loads.

Amended in 0.3.0 (decision 0049): registering the math, wiki-link
and highlight-mark built-ins in the shared registry made them reachable
from the wasm module, which until then dead-code-eliminated them. The
module grew from 435,547 raw / 178,171 gzipped (the rename commit,
`00d8a604`) to 444,117 raw / 180,468 gzipped, 244 bytes over the
176 KiB gzip line, with smart typography still to come in M12. The
gzip budget is therefore amended 176 → 192 KiB (196,608 bytes), about
16 KiB of headroom for the rest of 0.3.0 and the raw-HTML policy
options planned after it; the 512 KiB raw budget is unchanged and
still has 78 KiB to spare. Both numbers were measured with the exact
`check.sh` pipeline (no-default-features release build,
wasm-bindgen 0.2.130, wasm-opt version_133 `-Oz --strip-debug`).

Incremental updates with extensions (decision 0050) then took the
module to 452,093 raw / 185,017 gzipped, measured the same way. The
problem sort it needs is a small merge sort rather than the standard
library's, which alone would have cost another 2.2 KiB gzipped.

Smart typography (decision 0051) then took it to 459,166 raw /
187,037 gzipped, the same way, leaving 9,571 bytes of gzip headroom.

Loading declarative packages from memory (decision 0059) puts the
manifest parser in the module: 739,923 raw / 307,834 gzipped, measured
the same way after the parser dropped serde. The budget is amended to
768 KiB raw (786,432 bytes) and 320 KiB gzipped (327,680 bytes).

Every output format in every binding (decision 0060) puts the JSON
tree, mdast and the CommonMark writer in the module: 960,063 raw /
392,946 gzipped, the same way, of which the three exporters are
211,181 raw / 82,750 gzipped. The budget is amended to 1 MiB raw
(1,048,576 bytes) and 400 KiB gzipped (409,600 bytes).

M20's fixes for deep nesting (the writer, the JSON, mdast and
CommonMark exporters, the renderer's hook path, heading identifiers
and incremental mounting all became iterative, and hooked nodes render
their children first) took the module to 1,032,275 raw / 424,891
gzipped, the same way. The growth is spread over the rewritten
functions rather than any one dependency (`twiggy diff` against M18a's
module). The gzipped budget is amended to 432 KiB (442,368 bytes); the
raw budget stays at 1 MiB. Bringing the module back down is M21's
work.

M21 (decision 0068) packed the entity table and took `serde` out of
the bindings' exporters, then added the in-place update to every
binding: 1,009,145 raw / 422,801 gzipped, the same way, against
M20's module at 1,033,336 / 425,719 rebuilt beside it. The budgets
stay as they are, with 39,431 raw and 19,567 gzipped bytes of
headroom.

The performance milestones and the security review after it
(decisions 0083 to 0096) spent all but 1,023 bytes of that raw
headroom. Rendering GFM's strikethrough and email addresses from the
inline scan (decision 0092) then took the module to 1,051,528 raw /
439,778 gzipped, the same way, from 1,047,553 / 438,495: 2,952 bytes
past the raw budget. The growth is the one-call path's text runs, the
links the renderer writes over them, and the streamed nodes' hooks.
The raw budget is amended to 1,088 KiB (1,114,112 bytes); the gzipped
budget stays at 432 KiB, with 2,590 bytes to spare.

Amended when GitHub's `ubuntu-latest` moved to Ubuntu 26.04 (decision
0098): its binaryen package is version 120, older than the version 133
the checked-in modules are built with, and its wasm-opt makes larger
modules than the ones that ship, about 1.1 KiB gzipped larger for the
HTML module, so CI measured modules nobody gets. CI's Linux job now
downloads the version 133 release tarball, pinned to its published
checksum as Windows does, and `scripts/build-wasm.sh` refuses a wasm-opt
older than 133. macOS takes Homebrew's, the latest release. The budgets
are unchanged.

Amended when the persistent B-tree `IncrementalDoc` engine joined the
default full WebAssembly module (decision 0105): shipping
`IncrementalDoc` and `IncrementalSnapshot` directly in
`@bits-freeware/zmark` avoids splitting editor callers across two Wasm
instances (separate `init()` calls and distinct `Options`/`Problem`
class identities) while keeping the page-load `@bits-freeware/zmark/html`
module untouched under decision 0075's unchanged budget and keeping both
default modules SIMD-free (`0` `simd128` opcodes). The full module
measures 1,415,709 bytes raw and 587,400 bytes named-file gzipped with
`binaryen 133` at full `-O3` for `zmark-core`, `zmark-ext`, and
`zmark-incremental`. The full module's budget is therefore amended to
1,440 KiB raw (1,474,560 bytes) and 592 KiB gzipped (606,208 bytes).

## Consequences

Callers get `pkg/` and import it directly; a Rust toolchain is needed
only to regenerate it, and staleness is a gate failure, not a drift.
The JavaScript contract is pinned by a Node harness
(`crates/zmark-wasm/node-tests/run.mjs`) that loads the checked-in
glue with explicit bytes and asserts the same byte-exact HTML, problem
reporting, and error behavior the Rust and C tests do — so all three
bindings can never quietly diverge. Growing past either budget is a
deliberate act: bump the budget in this decision with a reason, never
silently in a build script.
