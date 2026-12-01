# zmark-ffi

A stable, C-compatible API for the zMark Markdown engine, and the base of the Swift and Python bindings. It builds as a static and a dynamic library, and the C header is [`include/zmark.h`](https://github.com/BITS-Freeware/zMark/blob/main/crates/zmark-ffi/include/zmark.h).

Handles are opaque and ownership is explicit. Text goes in and out as UTF-8 pointer-and-length pairs, and no panic ever crosses the boundary: every entry point catches it and returns a status code. This is the one crate in zMark that uses `unsafe`, confined to the handle plumbing and the panic boundary.

The `highlight` feature, on by default, compiles in the syntax highlighting engine.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
