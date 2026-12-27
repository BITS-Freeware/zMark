# @bits-freeware/zmark

zMark is a Markdown engine that follows the [CommonMark](https://spec.commonmark.org/) specification exactly, compiled to WebAssembly, with TypeScript types. It has no dependencies and comes as three modules:

- `@bits-freeware/zmark/html`, about 191 KiB gzipped (SIMD-free, runs on every WebAssembly runtime including Safari/WKWebView `< 16.4`), converts Markdown to HTML with every built-in extension, the safety options and limits, problem reports and a highlighter callback. Use it on a page that only shows Markdown.
- `@bits-freeware/zmark/html-simd`, about 250 KiB gzipped (opt-in `wasm32` `simd128` + Stage-1 block tape, requires WebAssembly SIMD: Chrome 91+, Firefox 89+, Safari/WKWebView 16.4+, Node 16+, Deno), has the exact same API and HTML output as `@bits-freeware/zmark/html` at higher throughput on CommonMark and GFM workloads.
- `@bits-freeware/zmark`, about 569 KiB gzipped (SIMD-free), adds persistent B-tree `IncrementalDoc` and legacy incremental updates for editors, the JSON, mdast and CommonMark outputs, extension packages, extensions written in JavaScript, and the baseline-compatible native GFM one-call fast path.

All three share the same API for what they cover, so moving between them is a change of import.

```sh
npm install @bits-freeware/zmark
```

## Use

Call the default export once to load the WebAssembly module. In a browser or with a bundler, it fetches `zmark_bg.wasm` from next to `zmark.js`:

```js
import init, { renderHtml, Options, Document } from "@bits-freeware/zmark";

await init();

renderHtml("Hello, *world*!"); // "<p>Hello, <em>world</em>!</p>\n"

const options = new Options();
options.enableBuiltin("gfm"); // tables, strikethrough, autolinks, task lists
const document = Document.parseWith("| a |\n| - |\n| 1 |\n", options);
document.html();
document.problems(); // broken references and other problems, with their positions
```

The HTML module loads the same way:

```js
import init, { renderHtmlWith, Options } from "@bits-freeware/zmark/html";

await init();
const options = Options.safe();
options.enableBuiltin("gfm");
renderHtmlWith("~~done~~", options); // "<p><del>done</del></p>\n"
```

In Node, pass the module's bytes instead:

```js
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import init, { renderHtml } from "@bits-freeware/zmark";

const require = createRequire(import.meta.url);
await init({ module_or_path: readFileSync(require.resolve("@bits-freeware/zmark/zmark_bg.wasm")) });
```

## Untrusted Markdown

Raw HTML in the source renders as written by default, as CommonMark requires. For Markdown from someone you do not trust, start from `Options.safe()`, which omits raw HTML and limits nesting. Or sanitize the HTML zMark produces. Dangerous link destinations, such as `javascript:` links, are dropped either way.

## More

- `Options.enableBuiltin(name)` takes `gfm`, `all`, or one built-in: `tables`, `strikethrough`, `autolink`, `tasklist`, `tagfilter`, `footnotes`, `front_matter`, `heading_identifiers`, `description_lists`, `math`, `wiki_links`, `highlight` or `smart_typography`.
- `Options.setHighlighter((code, language) => html)` highlights fenced code with your own highlighter, such as Shiki or Prism. Return `null` to leave a block plain. `Options.setMaxHighlightBytes(bytes)` leaves longer blocks plain without calling it.

The full module, `@bits-freeware/zmark`, adds:

- `Document.json()`, `mdast()` and `commonMark()` return the JSON tree, the mdast tree and normalized Markdown, and `render(source, format)` and `renderWith(source, format, options)` do the same in one call. Each is byte for byte what the other bindings and the `zmark` CLI produce.
- `Document.update(source)` reparses an edited document, reusing the blocks the edit did not touch. `changedSpans()` on the result says which parts of the source changed.
- `Options.enablePackage(manifest, spec)` loads a declarative extension package from the text of its `extension.toml` and `spec.md`, and it renders exactly as it does in every other binding.
- `HostExtension` adds your own syntax with JavaScript callbacks, with options (`Options.setExtensionOption`) and an incremental class so editor updates stay fast.

zMark is in beta. The HTML output is stable and matches the specification byte for byte, but the JavaScript API may still change before 1.0. The source, the Rust crates and the other bindings are at [github.com/BITS-Freeware/zMark](https://github.com/BITS-Freeware/zMark).

## License

Licensed under either of the Apache License, Version 2.0 or the MIT license, at your option.
