# zmark-mdast

Exports a zMark document as [mdast](https://github.com/syntax-tree/mdast), the tree remark and the unified ecosystem use. On every CommonMark specification example, the export is byte for byte the tree `mdast-util-from-markdown` builds, positions included.

Extension nodes export as remark's nodes where remark has a utility for them (tables, strikethrough, task items, footnotes, front matter and math). The others export as nodes whose `data` names the HTML zMark renders, so `mdast-util-to-hast` produces the same HTML. The repository's tests list every case where the GFM, footnote, front matter and math trees differ from remark's, with the reason.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
