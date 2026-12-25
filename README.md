# zMark

A Markdown engine in Rust: a parser, renderer and checker that conforms exactly to [CommonMark](https://spec.commonmark.org/), with a standard, loadable format for extensions to the language.

**Status:** beta. Version `0.3.0-beta.1` is published on crates.io, PyPI and npm. The HTML output is stable and matches the specification byte for byte, but the Rust, JavaScript and Python APIs may still change before 1.0 (decision 0057). Progress is tracked in [STATUS.md](STATUS.md) and the plan is in [ROADMAP.md](ROADMAP.md).

## Install

| Use it from | Install | Read |
| --- | --- | --- |
| Rust | `cargo add zmark-core@0.3.0-beta.1 zmark-ext@0.3.0-beta.1` | [zmark-core](crates/zmark-core/README.md), [zmark-ext](crates/zmark-ext/README.md) |
| The command line | `cargo install zmark-cli --version 0.3.0-beta.1` | [zmark-cli](crates/zmark-cli/README.md) |
| JavaScript and TypeScript | `npm install @bits-freeware/zmark@beta` | [the npm package](crates/zmark-wasm/npm/README.md) |
| Python | `pip install --pre zmark` | [the Python package](crates/zmark-python/README.md) |
| C | the `zmark-<version>-<platform>.tar.gz` archive attached to each GitHub release: header, static and shared libraries, and a `pkg-config` file | [zmark-ffi](crates/zmark-ffi/README.md) |
| Swift | from 1.0.0, add `https://github.com/BITS-Freeware/zMark` in Swift Package Manager; until then, build the XCFramework with `bindings/swift/make-xcframework.sh` | [decision 0033](docs/decisions/0033-swift-binding.md), [decision 0069](docs/decisions/0069-the-1.0-api-and-its-stability-promises.md) |

The other crates are [`zmark-incremental`](crates/zmark-incremental/README.md) for editors, [`zmark-mdast`](crates/zmark-mdast/README.md) and [`zmark-json`](crates/zmark-json/README.md) for the tree exports, [`zmark-highlight`](crates/zmark-highlight/README.md) for code highlighting, [`zmark-simd`](crates/zmark-simd/README.md) for vector searches behind `zmark-core`'s `simd` feature, [`zmark-parallel`](crates/zmark-parallel/README.md) for native multi-core rendering (workspace-only, currently unpublished), [`zmark-ext-loader`](crates/zmark-ext-loader/README.md) for loading extensions, and [`zmark-spec-harness`](crates/zmark-spec-harness/README.md) for testing them.

Every binding has the same surface: the four outputs (HTML, the JSON tree, mdast and normalized Markdown), the options, the extensions, a highlighter callback and incremental updates. [docs/bindings.md](docs/bindings.md) names each C entry point's counterpart in JavaScript, Python and Swift, and a check keeps it complete.

## Goals

1. **Correct.** Every example in the CommonMark specification passes, and so does every example of every extension. Behavior is defined by tests, not by accident.
2. **Reliable.** It never panics, never hangs, and runs in linear time on any input, including hostile input. It is tested by spec suites, unit tests, property tests, fuzzing, differential tests against the reference implementation, pathological-input tests and mutation testing. See [TESTING.md](TESTING.md).
3. **Secure.** No `unsafe` code in the core, dangerous link destinations dropped by an explicit policy, optional limits on nesting and size, and compiled extensions run in a sandbox with fuel and memory limits. Raw HTML renders as CommonMark requires by default; for untrusted input, a safe preset omits it and limits nesting, or the host sanitizes the output. See [SECURITY.md](SECURITY.md).
4. **Fast.** Single pass per phase, no regular expressions, no needless copies. Benchmarked against the leading engines on every change.
5. **Extensible.** Additions to Markdown are described in one standard, versioned extension format, so the engine can parse, check, and render them like the core language, and each extension ships its own spec tests.

## Layout

| Path | What it is |
| --- | --- |
| `ROADMAP.md` | Milestones, each with a "Done when" line |
| `STATUS.md` | Where the work stands now |
| `TESTING.md` | How the engine is tested, and how to run every suite |
| `RELEASING.md` | How a version is published |
| `crates/` | The engine (`zmark-core`), the built-in extensions (`zmark-ext`), the extension loader, the exports, incremental updates, the CLI, and the C, Python and WebAssembly bindings |
| `bindings/swift/` | The Swift package over the C ABI |
| `conformance/` | The extension format's conformance kit |
| `spec/` | The vendored CommonMark specification |
| `docs/decisions/` | Decision records, one per decision |
| `docs/extensions/` | The extension format specification |
| `docs/migration-guide.md` | Moving from markdown-it, marked, micromark/remark, python-markdown, league/commonmark or cmark |
| `docs/web-pages.md` | Every public web page about zMark, checked at each release |

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option. The CommonMark specification and its tests, vendored under `spec/`, keep their own license (CC BY-SA 4.0).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
