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

On x86-64 and AArch64, the `simd` feature searches text sixteen bytes at a time with vector instructions, through [`zmark-simd`](https://crates.io/crates/zmark-simd): the output is the same, with about 8% fewer instructions on a large README. It is off by default, because the vector code needs `unsafe`, which this crate forbids.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
