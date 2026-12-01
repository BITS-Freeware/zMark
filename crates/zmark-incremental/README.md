# zmark-incremental

Incremental reparsing for editors. Given the previous parse and the edited source, `Editor::update` returns a new document that reuses the blocks the edit did not touch. The result is always identical to a full parse: when the update cannot prove a region safe, it parses the whole document instead.

Every built-in extension declares a fast path. On GitHub Flavored Markdown documents an update runs 2.7x to 4.1x faster than a full parse, and 2.4x to 3.0x faster with footnotes registered.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
