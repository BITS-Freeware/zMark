/* tslint:disable */
/* eslint-disable */

/**
 * One exact HTML replacement slice produced by an eager incremental edit.
 *
 * - `oldHtmlRange`: UTF-16 code-unit range `[start, end]` in `baseRevision`'s
 *   full JS HTML string (safe for `html.slice(0, start) + newHtml + html.slice(end)`
 *   and `applyHtmlPatches`).
 * - `oldHtmlByteRange`: UTF-8 byte range `[start, end]` in `baseRevision`'s
 *   UTF-8-encoded HTML (`Uint8Array`).
 * - `sourceSpan`: UTF-8 byte span `[start, end]` in `newRevision`'s source.
 * - `sourceUtf16Span`: UTF-16 code-unit span `[start, end]` in `newRevision`'s source.
 */
export interface HtmlSplice {
    /** UTF-16 code-unit range `[start, end]` in `baseRevision`'s JS HTML string. */
    oldHtmlRange: [number, number];
    /** UTF-8 byte range `[start, end]` in `baseRevision`'s UTF-8-encoded HTML. */
    oldHtmlByteRange: [number, number];
    /** Replacement HTML for `oldHtmlRange`. */
    newHtml: string;
    /** Top-level block index range `[start, end]` in `baseRevision`. */
    oldBlockRange: [number, number];
    /** Top-level block index range `[start, end]` in `newRevision`. */
    newBlockRange: [number, number];
    /** UTF-8 byte span `[start, end]` in `newRevision`'s source. */
    sourceSpan: [number, number];
    /** UTF-16 code-unit span `[start, end]` in `newRevision`'s source. */
    sourceUtf16Span: [number, number];
}

/**
 * Report returned by `IncrementalDoc.applyEdit` and `IncrementalDoc.applyEditUtf16`.
 */
export interface EagerEditReport {
    /** Revision whose full HTML `patches` and `footerPatch` index into. */
    baseRevision: number;
    /** Revision after this edit. */
    newRevision: number;
    /** Sorted, non-overlapping body HTML splices (`oldHtmlRange` in UTF-16 code units). */
    patches: HtmlSplice[];
    /** Optional footnote footer replacement slice at the end of the HTML, or `null`. */
    footerPatch: HtmlSplice | null;
    /** Changed UTF-8 byte spans `[start, end]` in `newRevision`'s source. */
    changedSpans: [number, number][];
    /** Whether this edit ran the conservative full-parse / full-render path. */
    fellBackToFull: boolean;
}

/**
 * Report returned by `IncrementalDoc.applyEditLazy` and `IncrementalDoc.applyEditUtf16Lazy`.
 */
export interface LazyInvalidation {
    /** Revision before this edit. */
    baseRevision: number;
    /** Revision after this edit. */
    newRevision: number;
    /** Replaced top-level block range `[start, end]` in `baseRevision`. */
    oldBlockRange: [number, number];
    /** Replacement top-level block range `[start, end]` in `newRevision`. */
    newBlockRange: [number, number];
    /** Sorted, coalesced dirty top-level block ranges `[start, end]` in `newRevision`. */
    dirtyBlockRanges: [number, number][];
    /** Whether the footnote footer is dirty and must be re-rendered. */
    footerDirty: boolean;
    /** Whether this edit ran the conservative full-parse path. */
    fellBackToFull: boolean;
}



/**
 * A parsed document: parse once, render or inspect many times.
 *
 * The document owns everything it borrows; dropping it (letting the
 * JavaScript reference go) frees the parse. The options used at parse
 * time are remembered, so rendering needs no other argument and the
 * options object may be dropped first.
 */
export class Document {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The same ranges as [`changed_spans`](Self::changed_spans) in
     * UTF-16 code units, as `UpdatedDocument.changedSpansUtf16` gives
     * them.
     */
    changedSpansUtf16(): Uint32Array;
    /**
     * The changed byte ranges of the last `updateInPlace`, each as
     * `[start, end]` bytes into the current source, as
     * `UpdatedDocument.changedSpans` gives them; empty for a fresh
     * parse.
     */
    changedSpans(): Uint32Array;
    /**
     * The document as normalized Markdown from the CommonMark writer,
     * byte for byte as `zmark format` prints it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    commonMark(): string;
    /**
     * The document's HTML, byte for byte as the Rust core renders it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    html(): string;
    /**
     * The document as the JSON tree format, `zmark/tree@1`, byte for
     * byte as `zmark render --format json` prints it (less the final
     * line ending). `pretty` indents it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    json(pretty?: boolean | null): string;
    /**
     * The document as mdast (unist) JSON, byte for byte as `zmark
     * render --format mdast` prints it (less the final line ending).
     * `pretty` indents it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    mdast(pretty?: boolean | null): string;
    /**
     * Parses `source` with the given options.
     *
     * # Errors
     * A source over the options' input limit; otherwise only an
     * engine bug would throw here.
     */
    static parseWith(source: string, options: Options): Document;
    /**
     * Parses `source` as plain CommonMark. The `parse_with` form takes
     * an options object with built-ins enabled; the two produce
     * identical documents when no extension is registered.
     *
     * # Errors
     * A source over the options' input limit; otherwise only an
     * engine bug would throw here.
     */
    static parse(source: string): Document;
    /**
     * The problems the parse noticed: broken references and similar
     * issues the tree absorbed without changing the output, in
     * document order.
     */
    problems(): Problem[];
    /**
     * Updates this document to `new_source` in place: the same
     * document `update` returns, without a second one alongside it.
     * The unchanged blocks move to the new source instead of being
     * copied, so an editor that keeps only the newest document saves
     * a copy and a free on every edit. `changedSpans` then reports
     * this update's ranges.
     *
     * # Errors
     * A new source over the options' input limit, which leaves the
     * document as it was; otherwise only an engine bug would throw
     * here.
     */
    updateInPlace(new_source: string): void;
    /**
     * Produces the document for `new_source` by updating `self`, the
     * way an editor drives the engine: the previous document stays
     * usable until dropped, the returned document is value-identical
     * to a fresh `parse`, and the changed spans describe what was
     * reparsed or moved.
     *
     * The spans are `[start, end]` byte pairs into the new source;
     * the reparse window extends to block boundaries and covers the
     * whole source on any fallback, so treat them as a superset of
     * the real edit, never as a minimal diff.
     *
     * # Errors
     * A new source over the options' input limit; otherwise only an
     * engine bug would throw here.
     */
    update(new_source: string): UpdatedDocument;
}

/**
 * A host extension: JavaScript callbacks the engine calls at its
 * extension points, the tier-3 counterpart of a built-in. Register
 * it on `Options` with `enableHost`.
 *
 * The config is a plain object: `{ name, kinds?, triggers?, options?,
 * incremental?, hooks? }`. `options` maps an option name to its
 * default (a string, boolean or number); `Options.setExtensionOption`
 * sets a value and `init` receives them all. `incremental` is
 * `"block_local"` or `"block_local_pass"` when the hooks keep no state
 * between top-level blocks, so editor updates stay incremental; the
 * default, `"full_parse"`, is always correct.
 * `kinds` maps a kind name to a shape — a mapping with optional
 * `attrs` (attribute names), `container` and `inline_text` flags, or
 * just a list of attribute names (an inline kind) — and `triggers`
 * is a list of one-character strings. Both are validated when the
 * extension is enabled, as a manifest would be.
 *
 * `frontMatter` claims a front matter delimiter such as `"---"`, and
 * `renderKinds` lists the node kinds `renderKind` renders: core kinds
 * such as `"link"`, `"paragraph"` or `"inline_html"`, or another
 * extension's kinds.
 *
 * `hooks` is an object of optional functions: `init(options)`,
 * `blockStartLook(line, indented, column)`, `blockStart(line,
 * indented, column, container)`, `blockContinue(line, indented,
 * column, blank)`, `blockClose()`, `inlineTrigger(text, column)`,
 * `inlineBracket(text)`, `postProcess(text)`, `render(kind, attrs,
 * children)`, `renderOverride(kind, attrs, children)`,
 * `renderKind(kind, attrs, children, span)`, `beginRender()`,
 * `documentSuffix()` and `fillSlot(key)`. `blockStart` returns
 * `{ consume, kind?, attrs? }` where `consume` is `"whole_line"`,
 * `"rest"`, `["columns", n]`, or `["claim", bytes]` (`bytes` counts
 * UTF-8 bytes and `kind` is optional for claims). `inlineTrigger` returns a
 * kind name to tag the delimiter run at the cursor, `{ kind, take,
 * attrs? }` to claim `take` characters from the cursor as one node,
 * or `{ kind, open, attrs? }` to take `open` characters ending with
 * `[` (such as `^[`) as a bracket whose content, up to the matching
 * `]` and across lines, becomes the node's children. `inlineTrigger`
 * receives a window around the trigger byte and the window-relative
 * cursor `column`: the whole line when it is 4 KiB of UTF-8 or
 * shorter, and on a longer line every whole character within 2 KiB of
 * UTF-8 of the trigger byte on each side, and never more than 4 KiB on
 * either side. Its `column`, a claim's `take` and `open`, and a
 * bracket claim's `end` count UTF-16 code units, the way JS strings
 * index, so `text.slice(column)` is the rest of the trigger window.
 * `renderKind` sees the node's data as attributes, its children as
 * `[kind, html]` pairs and its `[start, end]` span in the source, in
 * UTF-16 code units (so `source.slice(start, end)` is the node as
 * written), and returns the node's HTML or `null` to let it render as
 * usual. A render hook may
 * leave a slot, `"\0" + key + "\0"` (a key of 1 to 128 ASCII
 * letters, digits, `-`, `_`, `.`, `:` and `/`); once the render is
 * over, `fillSlot(key)` returns its HTML, or `null` to let the next
 * extension fill it. A hook may parse and render another document.
 * An absent hook declines; a hook that throws surfaces as a parse
 * problem.
 */
export class HostExtension {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Builds the extension from its config object.
     */
    constructor(config: any);
    /**
     * The extension's name.
     */
    readonly name: string;
}

/**
 * Persistent B-tree incremental Markdown document engine
 * (full `@bits-freeware/zmark` module).
 *
 * Parses lazily on construction (zero eager HTML rendering) and supports
 * UTF-8 byte (`applyEdit`, `applyEditLazy`) and UTF-16 code-unit
 * (`applyEditUtf16`, `applyEditUtf16Lazy`) delta edits, exact revisioned HTML
 * splices, lazy viewport rendering (`renderBlockRange`), and `O(1)`
 * persistent snapshots (`snapshot`, `restore`).
 */
export class IncrementalDoc {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Applies a UTF-8 byte-range delta edit `[start, end)` lazily (no HTML
     * rendering) and returns a `LazyInvalidation` object (`baseRevision`,
     * `newRevision`, `oldBlockRange`, `newBlockRange`, `dirtyBlockRanges`,
     * `footerDirty`, `fellBackToFull`).
     *
     * # Errors
     * Throws and leaves the document unchanged on invalid/non-safe-integer
     * range, non-UTF-8 boundary, or input limit overflow.
     */
    applyEditLazy(start: number, end: number, inserted: string): LazyInvalidation;
    /**
     * Applies a UTF-16 code-unit delta edit `[start, end)` lazily (no HTML
     * rendering) and returns a `LazyInvalidation` object.
     *
     * # Errors
     * Throws and leaves the document unchanged on invalid/non-safe-integer
     * range, surrogate-pair split, or input limit overflow.
     */
    applyEditUtf16Lazy(start: number, end: number, inserted: string): LazyInvalidation;
    /**
     * Applies a UTF-16 code-unit delta edit `[start, end)` eagerly and returns
     * an `EagerEditReport` object (`baseRevision`, `newRevision`, `patches`,
     * `footerPatch`, `changedSpans`, `fellBackToFull`).
     *
     * `start` and `end` are JS string UTF-16 code-unit offsets validated as
     * non-negative safe integers (`0 <= x <= 2^53 - 1`).
     *
     * # Errors
     * Throws and leaves the document unchanged on invalid/non-safe-integer
     * range, surrogate-pair split, input limit overflow, or HTML length overflow.
     */
    applyEditUtf16(start: number, end: number, inserted: string): EagerEditReport;
    /**
     * Applies a UTF-8 byte-range delta edit `[start, end)` eagerly and returns
     * an `EagerEditReport` object (`baseRevision`, `newRevision`, `patches`,
     * `footerPatch`, `changedSpans`, `fellBackToFull`).
     *
     * `start` and `end` are UTF-8 byte offsets validated as non-negative JS
     * safe integers (`0 <= x <= 2^53 - 1`). For JavaScript string indices, use
     * `applyEditUtf16`.
     *
     * # Errors
     * Throws and leaves the document unchanged on invalid/non-safe-integer
     * range, non-UTF-8 boundary, input limit overflow, or HTML length overflow.
     */
    applyEdit(start: number, end: number, inserted: string): EagerEditReport;
    /**
     * Materializes and returns the full rendered HTML of the document.
     *
     * # Errors
     * Throws on HTML length overflow or an engine error.
     */
    html(): string;
    /**
     * Parses `source` as plain CommonMark into an `IncrementalDoc` with
     * strictly lazy HTML. Use `IncrementalDoc.parseWith(source, options)` to
     * parse with extensions or options.
     *
     * # Errors
     * Throws if `source` exceeds the engine's input limit.
     */
    constructor(source: string);
    /**
     * Parses `source` with `options` into an `IncrementalDoc` with strictly
     * lazy HTML. The options object may be reused or freed afterwards.
     *
     * # Errors
     * Throws if `source` exceeds the configured `maxInputBytes` limit.
     */
    static parseWith(source: string, options: Options): IncrementalDoc;
    /**
     * Returns all parse and footnote problems in document order.
     *
     * # Errors
     * Throws only on an engine panic.
     */
    problems(): Problem[];
    /**
     * Renders only the pages intersecting top-level block range
     * `[blockStart, blockEnd)` on demand (lazy viewport rendering).
     *
     * # Errors
     * Throws on invalid/non-safe-integer range or HTML length overflow.
     */
    renderBlockRange(block_start: number, block_end: number): string;
    /**
     * Restores this document to `snapshot`, resyncing global indexes and
     * advancing `revision()` monotonically.
     *
     * # Errors
     * Throws without mutating the document if `snapshot` belongs to a
     * different document lineage.
     */
    restore(snapshot: IncrementalSnapshot): void;
    /**
     * Returns the document's current monotonic revision number.
     *
     * # Errors
     * Throws if the revision exceeds `Number.MAX_SAFE_INTEGER`.
     */
    revision(): number;
    /**
     * Takes an `O(1)` persistent snapshot of this document.
     */
    snapshot(): IncrementalSnapshot;
}

/**
 * An `O(1)` persistent snapshot of an [`IncrementalDoc`].
 *
 * Restoring via `IncrementalDoc.restore(snapshot)` resyncs global indexes
 * and advances the document's revision monotonically. Snapshots belong to the
 * document lineage that created them; restoring into another document throws.
 */
export class IncrementalSnapshot {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The revision at which this snapshot was taken.
     *
     * # Errors
     * Throws if the revision exceeds `Number.MAX_SAFE_INTEGER`.
     */
    revision(): number;
}

/**
 * The parse options: which built-in extensions are registered.
 *
 * `new` is plain CommonMark; `enableBuiltin` registers built-ins by
 * name — `tables`, `strikethrough`, `autolink`, `tasklist`,
 * `tagfilter`, `footnotes`, `front_matter`, `heading_identifiers`,
 * `description_lists`, `math`, `wiki_links`, `highlight`,
 * `smart_typography`, or the bundles `gfm` and `all`. An unknown name
 * throws with the valid names listed; a name registered twice does
 * nothing, so bundles and single names compose freely.
 */
export class Options {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Registers a built-in extension by name.
     *
     * # Errors
     * An unknown name, with the valid names in the message.
     */
    enableBuiltin(name: string): void;
    /**
     * Enables built-in syntax highlighting for fenced code blocks in
     * HTML output. Off by default.
     */
    enableHighlighting(): void;
    /**
     * Registers a host extension: JavaScript callbacks at the engine's
     * hook points, the same vocabulary the tier-2 adapter exposes.
     *
     * The extension's declared data is validated exactly like a
     * tier-2 manifest's, and its name is checked against the
     * built-ins' and every earlier extension's.
     *
     * # Errors
     * Invalid declared data — a reserved name, a malformed kind, a
     * trigger that is not one byte — or a name already registered.
     */
    enableHost(extension: HostExtension): void;
    /**
     * Loads a declarative extension package from memory and registers
     * it: the text of its `extension.toml` and of its `spec.md`, as a
     * page fetches or bundles them. The package renders exactly as it
     * does in the CLI and every other binding.
     *
     * # Errors
     * A manifest that fails validation, an empty spec, a package that
     * is not declarative, or a name or kind already registered.
     */
    enablePackage(manifest: string, spec: string): void;
    /**
     * Plain CommonMark, no extensions registered.
     */
    constructor();
    /**
     * The preset for untrusted Markdown: raw HTML omitted and
     * container nesting limited to 100, with no extension registered
     * and no input size limit.
     */
    static safe(): Options;
    /**
     * Sets an option of a registered extension (a built-in, such as
     * `footnotes` with its `id_prefix`, a loaded package, or a host
     * extension): a string, boolean, or number of the declared type.
     * Every parse hands it to the extension; a host extension's `init`
     * receives it.
     *
     * # Errors
     * An unknown extension or option, or a value of another type.
     */
    setExtensionOption(extension: string, name: string, value: any): void;
    /**
     * Sets a code highlighter for fenced blocks in HTML output,
     * replacing any previous one. `highlight(code, language)` returns
     * the inner HTML of the block's `<code>` element, escaping its own
     * text, or `null` or `undefined` to render the block as plain code.
     * A highlighter that throws renders that block as plain code, and
     * the document's problems report the error.
     */
    setHighlighter(highlight: Function): void;
    /**
     * Limits highlighting to fenced code of at most `bytes` bytes of
     * UTF-8: a longer block renders as plain code, and the highlighter
     * is never called for it, so its code is never copied into
     * JavaScript. Safe integers above the platform maximum saturate.
     *
     * # Errors
     * Throws without changing the existing limit if `bytes` is not a
     * non-negative JavaScript safe integer (`0 <= bytes <= 2^53 - 1`).
     */
    setMaxHighlightBytes(bytes: number): void;
    /**
     * Limits the input to `bytes` bytes of UTF-8: parsing, updating
     * or rendering a longer source throws. Safe integers above the
     * platform maximum saturate.
     *
     * # Errors
     * Throws without changing the existing limit if `bytes` is not a
     * non-negative JavaScript safe integer (`0 <= bytes <= 2^53 - 1`).
     */
    setMaxInputBytes(bytes: number): void;
    /**
     * Limits container nesting to `depth` block quotes, list items
     * and block-holding extension blocks; a marker past the limit
     * stays text. Safe integers above the platform maximum saturate.
     *
     * # Errors
     * Throws without changing the existing limit if `depth` is not a
     * non-negative JavaScript safe integer (`0 <= depth <= 2^53 - 1`).
     */
    setMaxNesting(depth: number): void;
    /**
     * Sets what the renderer does with raw HTML: `"allow"` (the
     * default) passes it through, `"escape"` shows it as text,
     * `"omit"` replaces it with `<!-- raw HTML omitted -->`.
     *
     * # Errors
     * Any other name, with the valid names in the message.
     */
    setRawHtml(policy: string): void;
}

/**
 * One problem the parse noticed, with its span into the source.
 *
 * Spans are byte offsets into the UTF-8 encoding of the source, the
 * same convention the core uses; JavaScript callers indexing the
 * source as UTF-16 should convert with `TextEncoder`.
 */
export class Problem {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The span's end, exclusive, as a byte offset into the source.
     */
    readonly end: number;
    /**
     * What the problem is, as one line.
     */
    readonly message: string;
    /**
     * The span's start, as a byte offset into the source.
     */
    readonly start: number;
}

/**
 * The document an `update` returns: the same surface a parsed
 * `Document` has — `html`, `problems`, and another `update` — plus
 * the changed spans of the update that produced it, so an editor can
 * re-render only what moved.
 */
export class UpdatedDocument {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The same changed ranges as [`changed_spans`](Self::changed_spans),
     * each as `[start, end]` in UTF-16 code units: the offsets a
     * JavaScript string, and so an editor or a Yjs document, indexes
     * the new source by. The JSON tree's positions use the same
     * units.
     */
    changedSpansUtf16(): Uint32Array;
    /**
     * The changed byte ranges of the update that produced this
     * document, each as `[start, end]` bytes into the new source;
     * the reparse window extends to block boundaries and covers the
     * whole source on any full-parse fallback (including when the
     * source is unchanged), so the pairs are a superset of the real
     * edit, never a minimal diff. Otherwise, an update whose source
     * is identical reports an empty list.
     */
    changedSpans(): Uint32Array;
    /**
     * The document as normalized Markdown, as `Document.commonMark`
     * gives it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    commonMark(): string;
    /**
     * The document's HTML, byte for byte as the Rust core renders it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    html(): string;
    /**
     * The document as the JSON tree format, as `Document.json` gives
     * it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    json(pretty?: boolean | null): string;
    /**
     * The document as mdast JSON, as `Document.mdast` gives it.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    mdast(pretty?: boolean | null): string;
    /**
     * The problems the parse noticed, in document order.
     */
    problems(): Problem[];
    /**
     * Updates this document to `new_source` in place, as
     * `Document.updateInPlace` does; `changedSpans` then reports this
     * update's ranges.
     *
     * # Errors
     * A new source over the options' input limit, which leaves the
     * document as it was; otherwise only an engine bug would throw
     * here.
     */
    updateInPlace(new_source: string): void;
    /**
     * Updates again from this document, chaining an edit sequence.
     *
     * # Errors
     * Only an engine bug would throw here.
     */
    update(new_source: string): UpdatedDocument;
}

/**
 * Validates and applies an [`EagerEditReport`]'s UTF-16 `patches` and
 * optional `footerPatch` to `html` directly in JavaScript UTF-16 space
 * without copying or UTF-8-encoding `html` through WebAssembly linear memory.
 *
 * Validates all splice bounds, non-negative safe integers, sorted non-overlapping
 * order, UTF-16 surrogate-pair boundaries, and strict string types before
 * assembling the output in a single forward pass.
 *
 * # Errors
 * Throws a JS `Error` if `html` is not a string, `report` is malformed, any
 * `oldHtmlRange` is out of bounds, unsorted, overlapping, or splits a UTF-16
 * surrogate pair, or any `newHtml` is not a string.
 */
export function applyHtmlPatches(html: string, report: EagerEditReport): string;

/**
 * Parses and renders in one call as plain CommonMark, in the format
 * named `format`: `"html"`, `"json"`, `"mdast"` or `"commonmark"`, the
 * names the CLI's `--format` takes. `pretty` indents the JSON and mdast
 * output. The `renderWith` form takes an options object.
 *
 * # Errors
 * An unknown format name; otherwise only an engine bug would throw
 * here.
 */
export function render(source: string, format: string, pretty?: boolean | null): string;

/**
 * Parses and renders in one call, as plain CommonMark.
 *
 * The convenient path for callers who only want HTML. The `renderHtml`
 * form of the same call takes an options object.
 *
 * # Errors
 * Only an engine bug would throw here.
 */
export function renderHtml(source: string): string;

/**
 * Parses and renders in one call with the given options.
 *
 * # Errors
 * A source over the options' input limit; otherwise only an engine
 * bug would throw here.
 */
export function renderHtmlWith(source: string, options: Options): string;

/**
 * Parses and renders in one call with the given options, in the format
 * named `format`, as `render` does.
 *
 * # Errors
 * An unknown format name, a source over the options' input limit;
 * otherwise only an engine bug would throw here.
 */
export function renderWith(source: string, format: string, options: Options, pretty?: boolean | null): string;

/**
 * The engine version, as in the C header's `zmark_version`.
 */
export function version(): string;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_document_free: (a: number, b: number) => void;
    readonly __wbg_hostextension_free: (a: number, b: number) => void;
    readonly __wbg_incrementaldoc_free: (a: number, b: number) => void;
    readonly __wbg_incrementalsnapshot_free: (a: number, b: number) => void;
    readonly __wbg_options_free: (a: number, b: number) => void;
    readonly __wbg_problem_free: (a: number, b: number) => void;
    readonly __wbg_updateddocument_free: (a: number, b: number) => void;
    readonly applyHtmlPatches: (a: any, b: any) => [number, number, number];
    readonly document_changedSpans: (a: number) => [number, number];
    readonly document_changedSpansUtf16: (a: number) => [number, number];
    readonly document_commonMark: (a: number) => [number, number, number, number];
    readonly document_html: (a: number) => [number, number, number, number];
    readonly document_json: (a: number, b: number) => [number, number, number, number];
    readonly document_mdast: (a: number, b: number) => [number, number, number, number];
    readonly document_parse: (a: number, b: number) => [number, number, number];
    readonly document_parseWith: (a: number, b: number, c: number) => [number, number, number];
    readonly document_problems: (a: number) => [number, number];
    readonly document_update: (a: number, b: number, c: number) => [number, number, number];
    readonly document_updateInPlace: (a: number, b: number, c: number) => [number, number];
    readonly hostextension_name: (a: number) => [number, number];
    readonly hostextension_new: (a: any) => [number, number, number];
    readonly incrementaldoc_applyEdit: (a: number, b: any, c: any, d: number, e: number) => [number, number, number];
    readonly incrementaldoc_applyEditLazy: (a: number, b: any, c: any, d: number, e: number) => [number, number, number];
    readonly incrementaldoc_applyEditUtf16: (a: number, b: any, c: any, d: number, e: number) => [number, number, number];
    readonly incrementaldoc_applyEditUtf16Lazy: (a: number, b: any, c: any, d: number, e: number) => [number, number, number];
    readonly incrementaldoc_html: (a: number) => [number, number, number, number];
    readonly incrementaldoc_new: (a: number, b: number) => [number, number, number];
    readonly incrementaldoc_parseWith: (a: number, b: number, c: number) => [number, number, number];
    readonly incrementaldoc_problems: (a: number) => [number, number, number, number];
    readonly incrementaldoc_renderBlockRange: (a: number, b: any, c: any) => [number, number, number, number];
    readonly incrementaldoc_restore: (a: number, b: number) => [number, number];
    readonly incrementaldoc_revision: (a: number) => [number, number, number];
    readonly incrementaldoc_snapshot: (a: number) => number;
    readonly incrementalsnapshot_revision: (a: number) => [number, number, number];
    readonly options_enableBuiltin: (a: number, b: number, c: number) => [number, number];
    readonly options_enableHighlighting: (a: number) => void;
    readonly options_enableHost: (a: number, b: number) => [number, number];
    readonly options_enablePackage: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly options_new: () => number;
    readonly options_safe: () => number;
    readonly options_setExtensionOption: (a: number, b: number, c: number, d: number, e: number, f: any) => [number, number];
    readonly options_setHighlighter: (a: number, b: any) => void;
    readonly options_setMaxHighlightBytes: (a: number, b: any) => [number, number];
    readonly options_setMaxInputBytes: (a: number, b: any) => [number, number];
    readonly options_setMaxNesting: (a: number, b: any) => [number, number];
    readonly options_setRawHtml: (a: number, b: number, c: number) => [number, number];
    readonly problem_end: (a: number) => number;
    readonly problem_message: (a: number) => [number, number];
    readonly problem_start: (a: number) => number;
    readonly render: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly renderHtml: (a: number, b: number) => [number, number, number, number];
    readonly renderHtmlWith: (a: number, b: number, c: number) => [number, number, number, number];
    readonly renderWith: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly updateddocument_changedSpans: (a: number) => [number, number];
    readonly updateddocument_changedSpansUtf16: (a: number) => [number, number];
    readonly updateddocument_commonMark: (a: number) => [number, number, number, number];
    readonly updateddocument_html: (a: number) => [number, number, number, number];
    readonly updateddocument_json: (a: number, b: number) => [number, number, number, number];
    readonly updateddocument_mdast: (a: number, b: number) => [number, number, number, number];
    readonly updateddocument_problems: (a: number) => [number, number];
    readonly updateddocument_update: (a: number, b: number, c: number) => [number, number, number];
    readonly updateddocument_updateInPlace: (a: number, b: number, c: number) => [number, number];
    readonly version: () => [number, number];
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __externref_drop_slice: (a: number, b: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
