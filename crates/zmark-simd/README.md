# zmark-simd

Vector searches for zMark: the next line ending, the next byte HTML text must escape, and the next byte of a set, sixteen bytes at a time. On x86-64 it uses SSE2, and SSSE3 for sets when the processor has it; on AArch64 it uses NEON. Every other target, WebAssembly included, searches a byte at a time.

The zMark core forbids `unsafe` code, and these instructions need it in stable Rust, so they live in this optional crate behind a safe interface (decision 0087). Every search gives the same answer as a byte-at-a-time search; Miri, a fuzz target, and exhaustive tests check that on every pull request.

You do not need this crate directly. Turn on `zmark-core`'s `simd` feature instead:

```sh
cargo add zmark-core --features simd
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
