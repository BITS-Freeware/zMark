# zmark-highlight

Syntax highlighting for zMark fenced code blocks. The code is highlighted by syntect (with the pure-Rust fancy-regex backend) into `<span class="…">` tokens named after syntect's scopes. The crate adds no theme and no inline colors, so the colors come from your stylesheet.

An unknown language yields `None`, and the renderer then prints plain escaped code: highlighting never fails a render. Register it on the core's `Options` with `Options::highlighter`.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
