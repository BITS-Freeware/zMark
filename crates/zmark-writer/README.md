# zmark-writer

The zMark CommonMark writer: a parsed document written back as normalized Markdown. The written text parses to the same HTML, and writing it again gives the same text.

`to_common_mark_with` keeps the syntax of every built-in extension the document was parsed with (tables, strikethrough, task items, footnotes, front matter, description lists, math, wiki links and highlight marks). It copies the nodes of loaded and host extensions from the source, and it checks its output by parsing it again. `to_common_mark` is the core-only writer. The `zmark format` command in `zmark-cli` is built on it.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
