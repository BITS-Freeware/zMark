# zmark-json

The zMark JSON tree format, `zmark/tree@1`: the parsed document as one JSON object, with every node's kind, position and fields, extension attributes in declaration order, link reference definitions and parse problems. It is described by a JSON Schema published in the repository at [`docs/schema/zmark-tree-v1.json`](https://github.com/BITS-Freeware/zMark/blob/main/docs/schema/zmark-tree-v1.json).

Positions use the mdast convention: 1-based lines and columns and 0-based offsets, counted in UTF-16 code units, so JavaScript can index the source string with them.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
