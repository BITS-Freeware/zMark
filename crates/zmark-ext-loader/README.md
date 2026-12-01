# zmark-ext-loader

Loads zMark extensions in the standard, versioned extension format: a directory holding an `extension.toml` manifest, a spec file of examples, and either declarative rules or a compiled WebAssembly component.

Compiled extensions run in a sandbox behind the `sandbox` feature, backed by wasmtime. The sandbox gives an extension no imports beyond the defined interface and stops it cleanly at its fuel or memory limit. The feature is off by default. Its minimum Rust version follows wasmtime's, which is above the rest of the workspace.

The format is specified in [`docs/extensions/format.md`](https://github.com/BITS-Freeware/zMark/blob/main/docs/extensions/format.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
