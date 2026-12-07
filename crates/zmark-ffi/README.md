# zmark-ffi

A stable, C-compatible API for the zMark Markdown engine, and the base of the Swift and Python bindings. It builds as a static and a dynamic library, and the C header is [`include/zmark.h`](https://github.com/BITS-Freeware/zMark/blob/main/crates/zmark-ffi/include/zmark.h).

Handles are opaque and ownership is explicit. Text goes in and out as UTF-8 pointer-and-length pairs, and no panic ever crosses the boundary: every entry point catches it and returns a status code. This is the one crate in zMark that uses `unsafe`, confined to the handle plumbing and the panic boundary.

The `highlight` feature, on by default, compiles in the syntax highlighting engine.

## Using the C library

Each GitHub release attaches a `zmark-<version>-<platform>.tar.gz` archive for Linux (x86_64 and aarch64, glibc 2.17 or newer), macOS (arm64 and x86_64 in one file) and Windows (x86_64), with the header, the static and shared libraries, and a `pkg-config` file whose paths follow wherever the archive is unpacked:

```sh
tar -xzf zmark-<version>-linux-x86_64.tar.gz
export PKG_CONFIG_PATH="$PWD/zmark-<version>-linux-x86_64/lib/pkgconfig"
cc -o app app.c $(pkg-config --cflags --libs zmark)
```

The header carries its version in `ZMARK_VERSION_MAJOR`, `ZMARK_VERSION_MINOR` and `ZMARK_VERSION_PATCH`; `zmark_version_major()` and `zmark_version_minor()` report the loaded library's, so a program can refuse a library older than its header. From 1.0 on the ABI only grows within a major version (decision 0069), and the Linux shared library's soname carries the major version.

A host extension's `zmark_host_vtable` and a `zmark_highlighter` start with `struct_size`: zero the struct, set `struct_size` to its `sizeof`, then fill in what you use. Later 1.x releases add hooks at the end of these two structs, and a program built against an older header keeps working.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
