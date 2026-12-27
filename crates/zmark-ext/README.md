# zmark-ext

The built-in zMark extensions: GitHub Flavored Markdown (tables, strikethrough, extended autolinks, task list items and the disallowed raw HTML filter), footnotes, front matter, heading identifiers, description lists, math, wiki links, highlight marks and smart typography. Each one ships with its own spec file of examples.

```rust
use zmark_core::extension::Options;

let mut options = Options::new();
for extension in zmark_ext::by_name("gfm").unwrap() {
    options.extension(extension);
}
let document = zmark_core::parser::parse_with("~~old~~ new", &options);
let html = zmark_core::basic_html::render_with(&document, &options);
assert_eq!(html, "<p><del>old</del> new</p>\n");
```

`zmark_ext::BUILTIN_NAMES` lists every name `by_name` accepts, including the `gfm` and `all` bundles. The `native-gfm` feature (on by default in `zmark-ext`, decision 0099; `#![forbid(unsafe_code)]`) backs the canonical GFM constructors with `zmark-core`'s non-delegable one-call fast path while keeping tree parsing and mixed extension registries unchanged; with `default-features = false`, the built-ins use only the core's public extension API, exactly as a third-party extension would.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
