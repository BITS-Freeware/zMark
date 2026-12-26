# zmark-core

The zMark CommonMark parser. It parses Markdown into an arena tree whose nodes carry source spans, renders that tree to HTML byte for byte as the CommonMark specification requires, and defines the extension API that every built-in and loaded extension uses.

```rust
use zmark_core::extension::Options;

let options = Options::safe(); // raw HTML omitted, nesting limited
let document = zmark_core::parser::parse_with("Hello, *world*!", &options);
let html = zmark_core::basic_html::render_with(&document, &options);
assert_eq!(html, "<p>Hello, <em>world</em>!</p>\n");
```

`Options::new()` gives plain CommonMark with raw HTML allowed, as the specification requires. Use `Options::safe()`, or sanitize the output, when the Markdown comes from someone you do not trust.

When you want only the HTML, `zmark_core::to_html` converts in one call. Where no registered extension needs them (with none, or with GFM's) it renders inline content straight from the parse without building those tree nodes, which takes about a fifth less work for the same HTML.

```rust
use zmark_core::extension::Options;

let html = zmark_core::to_html("Hello, *world*!", &Options::safe()).expect("within the input limit");
assert_eq!(html, "<p>Hello, <em>world</em>!</p>\n");
```

To convert many short documents, such as comments or chat messages, keep a `Session`: it reuses its storage from one document to the next, which takes about a quarter off the cost of a one-line message.

```rust
use zmark_core::{Session, extension::Options};

let options = Options::safe();
let mut session = Session::new();
for comment in ["*one*", "two"] {
    let html = session.to_html(comment, &options).expect("within the input limit");
    assert!(html.starts_with("<p>"));
}
```

For GitHub Flavored Markdown, footnotes and the other built-in extensions, add [`zmark-ext`](https://crates.io/crates/zmark-ext).

On x86-64 and AArch64, the `simd` feature accelerates byte scans and 64-byte structural classification with vector instructions (AVX2, SSSE3, or SSE2 on x86-64; NEON on AArch64) through [`zmark-simd`](https://crates.io/crates/zmark-simd): the output is byte for byte the same. It is off by default in `zmark-core`, because the vector code needs `unsafe`, which this crate forbids.

Two additional `#![forbid(unsafe_code)]` fast-path features speed up one-call HTML (`to_html` and `Session::to_html`) while matching the tree path byte for byte: `native-gfm` (decision 0099, enabled by default in `zmark-core` and `zmark-ext` on both native and default full WebAssembly builds; opt out with `default-features = false` for minimal HTML-only builds) specializes canonical GitHub Flavored Markdown directly on the one-call path, and opt-in `stage1` (decision 0100, off by default; also used by `@bits-freeware/zmark/html-simd` on WebAssembly) replaces tree construction with a reusable arena-free block tape and tiled 64-byte structural classifier. (Inside this workspace, `zmark-parallel` enables `simd`, `native-gfm`, and `stage1` by default when resolved together.) Features whose names start with `_` are internal to zMark's own crates, outside the semver promise, and may change or go in any release (decision 0105).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
