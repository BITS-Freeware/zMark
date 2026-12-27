# 0087 — Vector searches in an optional crate

## Context

Three searches read nearly every byte of a document: the next line
ending, which the block phase looks for on every line; the next stop
byte of an inline text run; and the next byte HTML text must escape.
Since M21 they read eight bytes at a time as one machine word, in safe
code. On the battery's 120 timed READMEs they still came to about a
sixth of the instructions spent in the engine's own code.

A vector instruction compares sixteen bytes at once, and a table
lookup instruction (SSSE3's `pshufb`, NEON's `tbl`) classifies sixteen
bytes against any small set in a few more. pulldown-cmark's `simd`
feature does this for its special bytes.

The core forbids `unsafe` code (a Fixed Choice in `ROADMAP.md`), and
stable Rust still needs it here: a vector load takes a raw pointer,
and a vector instruction can be called without `unsafe` only inside a
function that enables its feature, even SSE2, which every x86-64
processor has. The Fixed Choices name the way out: a speed-up that
truly needs `unsafe` lives in a separate, optional crate with a
decision record, Miri in CI, and its own fuzz target.

## Decision

- **A new crate, `zmark-simd`,** published with the others, holds the
  vector code behind a safe interface: `find_line_end`,
  `find_html_special`, and `ByteSet` (built at compile time from a
  table of 256 flags, with `find` and `contains`). Every answer is the
  answer of a byte-at-a-time search. Each `unsafe` block is a vector
  load or a vector instruction, with the reason it is sound written
  beside it; the crate denies undocumented `unsafe` blocks.
- **Instruction sets.** On x86-64, SSE2 finds line endings and
  escapable bytes; a set is found with SSSE3's table lookup when the
  processor has it, which the standard library asks the processor once
  and remembers. On AArch64, NEON does all three. Every other target,
  WebAssembly included, has no vector code (`zmark_simd::VECTORS` is
  false there).
- **Reads stay inside the slice.** A search reads sixteen bytes at a
  time from its start; the last, shorter piece is read as the slice's
  final sixteen bytes, with the bytes before the start left out.
- **Sets.** A byte's high and low four bits each pick an entry of a
  sixteen-entry table, and the byte is in the set when the two entries
  share a bit. Each bit stands for a group of high halves with the
  same low halves, so a set fits when its bytes fall into at most
  eight such groups; one that does not is searched a byte at a time.
  CommonMark's stop bytes fall into five groups, and every built-in
  extension's added to them into six.
- **The core uses it behind its `simd` feature,** off by default. With
  it, on a target with vector code, slices of sixteen bytes or more go
  to `zmark-simd`; shorter ones, and every slice without the feature,
  keep the core's eight-byte search. The default build, the
  WebAssembly modules and every binding do not change.
- **Checks.** The crate's tests compare every search with a
  byte-at-a-time search on every placement of up to two hits in
  slices of up to 40 bytes from every start, on sets at the edges of
  what the tables hold, and on pseudo-random sets and slices. CI runs
  them on Linux and Windows (x86-64) and macOS (AArch64), and under
  Miri on x86-64 with SSE2 alone, with SSSE3, and on AArch64. The fuzz
  target `simd_scan` walks fuzzed text from hit to hit with each
  search. The core's whole test suite runs with the feature on, as
  `check.sh` tests with every feature, and the bindings and the
  WebAssembly tests run it off. On the battery's 2,582 documents the
  HTML is byte for byte the same with and without the feature, in
  CommonMark and with GFM.
- **AVX2 is left out.** On the READMEs the median line is 18 bytes and
  the median run of inline text 7, so most searches end in their
  first sixteen bytes. Thirty-two-byte windows would save about 1% of
  the instructions, against a run-time check on every search.

## Consequences

- Instructions per parse and render of the 256 KiB README document:
  CommonMark 13.97M to 12.87M (7.9% fewer), GFM 15.62M to 14.50M
  (7.1% fewer), with 12% fewer mispredicted branches in both
  (pulldown-cmark 11.57M). Converting the 120 timed READMEs takes 5.8%
  fewer instructions in CommonMark and 4.8% fewer with GFM, counting
  the harness's own work; the Rust book's chapters 7.8% fewer, and
  their Chinese translation 8.5% fewer. In time, on a shared machine
  whose timings vary by about a tenth, the READMEs convert about 9%
  faster in CommonMark and 7% faster with GFM, the chapters 10% and
  the translation 15%.
- Twelve crates publish. Cargo publishes `zmark-simd` before
  `zmark-core`, and its first version needs a token as every crate's
  first version does (`RELEASING.md`).
- `unsafe` has two homes now: the C boundary in `zmark-ffi`, and the
  vector code in `zmark-simd`. `docs/security-model.md` says so.
- Turning the feature on by default in the native builds (the command
  line, the C library, the Python wheel, the Swift package) is a later
  decision. So is a WebAssembly build with `simd128`, which needs a
  second module or a check in the loader.

## Amendments

- **Its own version (decision 0106).** `zmark-simd` is still published
  by the same release workflow, but at its own version, below 1.0.0,
  which `zmark-core` pins exactly, so that its API can change with the
  core's needs without a new major version for every crate.
