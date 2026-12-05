# zmark

zMark is a Markdown engine that follows the [CommonMark](https://spec.commonmark.org/) specification exactly. It is written in Rust, and this package is its native Python binding. Every wheel uses the stable ABI, so one wheel serves Python 3.9 and every later version.

```sh
pip install --pre zmark
```

## Use

```python
import zmark

zmark.render_html("Hello, *world*!")  # '<p>Hello, <em>world</em>!</p>\n'

options = zmark.Options()
options.enable_builtin("gfm")  # tables, strikethrough, autolinks, task lists
document = zmark.Document("| a |\n| - |\n| 1 |\n", options)
document.html()
document.problems()  # broken references and other problems, with byte offsets
```

## Untrusted Markdown

Raw HTML in the source renders as written by default, as CommonMark requires. For Markdown from someone you do not trust, start from `zmark.Options.safe()`, which omits raw HTML and limits nesting. Or sanitize the HTML zMark produces. Dangerous link destinations, such as `javascript:` links, are dropped either way.

## More

- `Options.enable_builtin(name)` takes `gfm`, `all`, or one built-in: `tables`, `strikethrough`, `autolink`, `tasklist`, `tagfilter`, `footnotes`, `front_matter`, `heading_identifiers`, `description_lists`, `math`, `wiki_links`, `highlight` or `smart_typography`.
- `Document.json()`, `mdast()` and `commonmark()` return the JSON tree, the mdast tree and normalized Markdown, and `zmark.render(source, format)` does the same in one call. Each is byte for byte what the other bindings and the `zmark` CLI produce.
- `Options.enable_highlighting()` highlights fenced code blocks with CSS classes; `Options.set_highlighter(callable)` uses your own highlighter instead. `Options.set_max_highlight_bytes(size)` leaves longer code blocks plain.
- `Options.enable_package(manifest, spec)` loads a declarative extension package from the text of its `extension.toml` and `spec.md`, and it renders exactly as it does in every other binding.
- `HostExtension` adds your own syntax with Python callbacks, with options (`Options.set_extension_option`) and an incremental class so editor updates stay fast.
- `Document.update(new_source)` reparses only what an edit changed; `changed_spans()` says which byte ranges to repaint.
- Every error is a `zmark.ZMarkError`.
- The package ships type stubs, so type checkers and editors see every class and signature.

zMark is in beta. The HTML output is stable and matches the specification byte for byte, but the Python API may still change before 1.0. The source, the Rust crates and the other bindings are at [github.com/BITS-Freeware/zMark](https://github.com/BITS-Freeware/zMark).

## License

Licensed under either of the Apache License, Version 2.0 or the MIT license, at your option.
