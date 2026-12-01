# zmark-cli

The `zmark` command-line tool.

```sh
cargo install zmark-cli
zmark render README.md --builtin gfm      # HTML
zmark render README.md --format mdast     # the mdast tree as JSON
zmark check README.md                     # report problems, such as broken references
zmark ext check path/to/extension         # run an extension's own spec examples
```

`--safe` omits raw HTML and limits nesting for untrusted input. `--ext` loads an extension in the zMark format, and compiled extensions run in the WebAssembly sandbox. `zmark --help` lists every subcommand and flag.

The CLI's minimum Rust version follows wasmtime's, which is above the libraries'.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
