# zmark-simd

Cross-ISA vector scans and 64-byte Stage-1 structural classifiers for zMark: line ends, HTML escapes, byte sets, GFM autolink bigrams (`ww`, `:/`), GFM table pipe/cell scans, and tiled 64-byte structural bitmasks. On x86-64 it dispatches once at run time across AVX2, SSSE3, and SSE2 (no AVX-512); on AArch64 it uses portable ARMv8.0-A NEON (no SVE or SME). Every other target, WebAssembly included, searches a byte at a time.

The zMark core forbids `unsafe` code, and these instructions need it in stable Rust, so they live in this optional crate behind a safe interface (decision 0087). Every search and classifier gives the same answer as a byte-at-a-time scalar reference; Miri, a fuzz target, and exhaustive scalar-differential tests check that on every pull request.

You do not need this crate directly. Turn on `zmark-core`'s `simd` feature instead:

```sh
cargo add zmark-core --features simd
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
