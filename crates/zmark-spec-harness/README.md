# zmark-spec-harness

Parses and runs test suites written in the CommonMark specification's example format: prose with ATX headings as sections, and examples fenced by thirty-two backticks, with a line holding a single `.` between the Markdown and the expected HTML. A small, dependency-free library, used by the zMark engine, by its extensions, and by anyone writing an extension in the zMark format.

```rust
let fence = "`".repeat(32);
let spec = format!("# Emphasis\n\n{fence} example\n*hi*\n.\n<p><em>hi</em></p>\n{fence}\n");
let examples = zmark_spec_harness::parse(&spec).unwrap();
// Pass your renderer here; this stand-in answers every example the same way.
let report = zmark_spec_harness::run(&examples, &mut |_example| String::from("<p><em>hi</em></p>\n"));
assert_eq!(report.passed(), 1);
assert!(report.failures().is_empty());
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

This crate is part of [zMark](https://github.com/BITS-Freeware/zMark). zMark is in beta: the HTML output follows the CommonMark specification exactly, but the Rust API may still change before 1.0.
