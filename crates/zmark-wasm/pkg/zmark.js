/* @ts-self-types="./zmark.d.ts" */

/**
 * A parsed document: parse once, render or inspect many times.
 *
 * The document owns everything it borrows; dropping it (letting the
 * JavaScript reference go) frees the parse. The options used at parse
 * time are remembered, so rendering needs no other argument and the
 * options object may be dropped first.
 */
export class Document {
    static __wrap(ptr) {
        const obj = Object.create(Document.prototype);
        obj.__wbg_ptr = ptr;
        DocumentFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        DocumentFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_document_free(ptr, 0);
    }
    /**
     * The same ranges as [`changed_spans`](Self::changed_spans) in
     * UTF-16 code units, as `UpdatedDocument.changedSpansUtf16` gives
     * them.
     * @returns {Uint32Array}
     */
    changedSpansUtf16() {
        const ret = wasm.document_changedSpansUtf16(this.__wbg_ptr);
        var v1 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The changed byte ranges of the last `updateInPlace`, each as
     * `[start, end]` bytes into the current source, as
     * `UpdatedDocument.changedSpans` gives them; empty for a fresh
     * parse.
     * @returns {Uint32Array}
     */
    changedSpans() {
        const ret = wasm.document_changedSpans(this.__wbg_ptr);
        var v1 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The document as normalized Markdown from the CommonMark writer,
     * byte for byte as `zmark format` prints it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @returns {string}
     */
    commonMark() {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.document_commonMark(this.__wbg_ptr);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * The document's HTML, byte for byte as the Rust core renders it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @returns {string}
     */
    html() {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.document_html(this.__wbg_ptr);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * The document as the JSON tree format, `zmark/tree@1`, byte for
     * byte as `zmark render --format json` prints it (less the final
     * line ending). `pretty` indents it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @param {boolean | null} [pretty]
     * @returns {string}
     */
    json(pretty) {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.document_json(this.__wbg_ptr, isLikeNone(pretty) ? 0xFFFFFF : pretty ? 1 : 0);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * The document as mdast (unist) JSON, byte for byte as `zmark
     * render --format mdast` prints it (less the final line ending).
     * `pretty` indents it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @param {boolean | null} [pretty]
     * @returns {string}
     */
    mdast(pretty) {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.document_mdast(this.__wbg_ptr, isLikeNone(pretty) ? 0xFFFFFF : pretty ? 1 : 0);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * Parses `source` with the given options.
     *
     * # Errors
     * A source over the options' input limit; otherwise only an
     * engine bug would throw here.
     * @param {string} source
     * @param {Options} options
     * @returns {Document}
     */
    static parseWith(source, options) {
        _assertClass(options, Options);
        const ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.document_parseWith(ptr0, len0, options.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return Document.__wrap(ret[0]);
    }
    /**
     * Parses `source` as plain CommonMark. The `parse_with` form takes
     * an options object with built-ins enabled; the two produce
     * identical documents when no extension is registered.
     *
     * # Errors
     * A source over the options' input limit; otherwise only an
     * engine bug would throw here.
     * @param {string} source
     * @returns {Document}
     */
    static parse(source) {
        const ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.document_parse(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return Document.__wrap(ret[0]);
    }
    /**
     * The problems the parse noticed: broken references and similar
     * issues the tree absorbed without changing the output, in
     * document order.
     * @returns {Problem[]}
     */
    problems() {
        const ret = wasm.document_problems(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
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
     * @param {string} new_source
     */
    updateInPlace(new_source) {
        const ptr0 = passStringToWasm0(new_source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.document_updateInPlace(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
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
     * @param {string} new_source
     * @returns {UpdatedDocument}
     */
    update(new_source) {
        const ptr0 = passStringToWasm0(new_source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.document_update(this.__wbg_ptr, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return UpdatedDocument.__wrap(ret[0]);
    }
}
if (Symbol.dispose) Document.prototype[Symbol.dispose] = Document.prototype.free;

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
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        HostExtensionFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_hostextension_free(ptr, 0);
    }
    /**
     * The extension's name.
     * @returns {string}
     */
    get name() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.hostextension_name(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Builds the extension from its config object.
     * @param {any} config
     */
    constructor(config) {
        const ret = wasm.hostextension_new(config);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        HostExtensionFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
}
if (Symbol.dispose) HostExtension.prototype[Symbol.dispose] = HostExtension.prototype.free;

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
    static __wrap(ptr) {
        const obj = Object.create(IncrementalDoc.prototype);
        obj.__wbg_ptr = ptr;
        IncrementalDocFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        IncrementalDocFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_incrementaldoc_free(ptr, 0);
    }
    /**
     * Applies a UTF-8 byte-range delta edit `[start, end)` lazily (no HTML
     * rendering) and returns a `LazyInvalidation` object (`baseRevision`,
     * `newRevision`, `oldBlockRange`, `newBlockRange`, `dirtyBlockRanges`,
     * `footerDirty`, `fellBackToFull`).
     *
     * # Errors
     * Throws and leaves the document unchanged on invalid/non-safe-integer
     * range, non-UTF-8 boundary, or input limit overflow.
     * @param {number} start
     * @param {number} end
     * @param {string} inserted
     * @returns {LazyInvalidation}
     */
    applyEditLazy(start, end, inserted) {
        const ptr0 = passStringToWasm0(inserted, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.incrementaldoc_applyEditLazy(this.__wbg_ptr, start, end, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * Applies a UTF-16 code-unit delta edit `[start, end)` lazily (no HTML
     * rendering) and returns a `LazyInvalidation` object.
     *
     * # Errors
     * Throws and leaves the document unchanged on invalid/non-safe-integer
     * range, surrogate-pair split, or input limit overflow.
     * @param {number} start
     * @param {number} end
     * @param {string} inserted
     * @returns {LazyInvalidation}
     */
    applyEditUtf16Lazy(start, end, inserted) {
        const ptr0 = passStringToWasm0(inserted, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.incrementaldoc_applyEditUtf16Lazy(this.__wbg_ptr, start, end, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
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
     * @param {number} start
     * @param {number} end
     * @param {string} inserted
     * @returns {EagerEditReport}
     */
    applyEditUtf16(start, end, inserted) {
        const ptr0 = passStringToWasm0(inserted, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.incrementaldoc_applyEditUtf16(this.__wbg_ptr, start, end, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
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
     * @param {number} start
     * @param {number} end
     * @param {string} inserted
     * @returns {EagerEditReport}
     */
    applyEdit(start, end, inserted) {
        const ptr0 = passStringToWasm0(inserted, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.incrementaldoc_applyEdit(this.__wbg_ptr, start, end, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * Materializes and returns the full rendered HTML of the document.
     *
     * # Errors
     * Throws on HTML length overflow or an engine error.
     * @returns {string}
     */
    html() {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.incrementaldoc_html(this.__wbg_ptr);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * Parses `source` as plain CommonMark into an `IncrementalDoc` with
     * strictly lazy HTML. Use `IncrementalDoc.parseWith(source, options)` to
     * parse with extensions or options.
     *
     * # Errors
     * Throws if `source` exceeds the engine's input limit.
     * @param {string} source
     */
    constructor(source) {
        const ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.incrementaldoc_new(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        IncrementalDocFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Parses `source` with `options` into an `IncrementalDoc` with strictly
     * lazy HTML. The options object may be reused or freed afterwards.
     *
     * # Errors
     * Throws if `source` exceeds the configured `maxInputBytes` limit.
     * @param {string} source
     * @param {Options} options
     * @returns {IncrementalDoc}
     */
    static parseWith(source, options) {
        _assertClass(options, Options);
        const ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.incrementaldoc_parseWith(ptr0, len0, options.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return IncrementalDoc.__wrap(ret[0]);
    }
    /**
     * Returns all parse and footnote problems in document order.
     *
     * # Errors
     * Throws only on an engine panic.
     * @returns {Problem[]}
     */
    problems() {
        const ret = wasm.incrementaldoc_problems(this.__wbg_ptr);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Renders only the pages intersecting top-level block range
     * `[blockStart, blockEnd)` on demand (lazy viewport rendering).
     *
     * # Errors
     * Throws on invalid/non-safe-integer range or HTML length overflow.
     * @param {number} block_start
     * @param {number} block_end
     * @returns {string}
     */
    renderBlockRange(block_start, block_end) {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.incrementaldoc_renderBlockRange(this.__wbg_ptr, block_start, block_end);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * Restores this document to `snapshot`, resyncing global indexes and
     * advancing `revision()` monotonically.
     *
     * # Errors
     * Throws without mutating the document if `snapshot` belongs to a
     * different document lineage.
     * @param {IncrementalSnapshot} snapshot
     */
    restore(snapshot) {
        _assertClass(snapshot, IncrementalSnapshot);
        const ret = wasm.incrementaldoc_restore(this.__wbg_ptr, snapshot.__wbg_ptr);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Returns the document's current monotonic revision number.
     *
     * # Errors
     * Throws if the revision exceeds `Number.MAX_SAFE_INTEGER`.
     * @returns {number}
     */
    revision() {
        const ret = wasm.incrementaldoc_revision(this.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * Takes an `O(1)` persistent snapshot of this document.
     * @returns {IncrementalSnapshot}
     */
    snapshot() {
        const ret = wasm.incrementaldoc_snapshot(this.__wbg_ptr);
        return IncrementalSnapshot.__wrap(ret);
    }
}
if (Symbol.dispose) IncrementalDoc.prototype[Symbol.dispose] = IncrementalDoc.prototype.free;

/**
 * An `O(1)` persistent snapshot of an [`IncrementalDoc`].
 *
 * Restoring via `IncrementalDoc.restore(snapshot)` resyncs global indexes
 * and advances the document's revision monotonically. Snapshots belong to the
 * document lineage that created them; restoring into another document throws.
 */
export class IncrementalSnapshot {
    static __wrap(ptr) {
        const obj = Object.create(IncrementalSnapshot.prototype);
        obj.__wbg_ptr = ptr;
        IncrementalSnapshotFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        IncrementalSnapshotFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_incrementalsnapshot_free(ptr, 0);
    }
    /**
     * The revision at which this snapshot was taken.
     *
     * # Errors
     * Throws if the revision exceeds `Number.MAX_SAFE_INTEGER`.
     * @returns {number}
     */
    revision() {
        const ret = wasm.incrementalsnapshot_revision(this.__wbg_ptr);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
}
if (Symbol.dispose) IncrementalSnapshot.prototype[Symbol.dispose] = IncrementalSnapshot.prototype.free;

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
    static __wrap(ptr) {
        const obj = Object.create(Options.prototype);
        obj.__wbg_ptr = ptr;
        OptionsFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        OptionsFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_options_free(ptr, 0);
    }
    /**
     * Registers a built-in extension by name.
     *
     * # Errors
     * An unknown name, with the valid names in the message.
     * @param {string} name
     */
    enableBuiltin(name) {
        const ptr0 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.options_enableBuiltin(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Enables built-in syntax highlighting for fenced code blocks in
     * HTML output. Off by default.
     */
    enableHighlighting() {
        wasm.options_enableHighlighting(this.__wbg_ptr);
    }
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
     * @param {HostExtension} extension
     */
    enableHost(extension) {
        _assertClass(extension, HostExtension);
        const ret = wasm.options_enableHost(this.__wbg_ptr, extension.__wbg_ptr);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Loads a declarative extension package from memory and registers
     * it: the text of its `extension.toml` and of its `spec.md`, as a
     * page fetches or bundles them. The package renders exactly as it
     * does in the CLI and every other binding.
     *
     * # Errors
     * A manifest that fails validation, an empty spec, a package that
     * is not declarative, or a name or kind already registered.
     * @param {string} manifest
     * @param {string} spec
     */
    enablePackage(manifest, spec) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(manifest, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(spec, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.options_enablePackage(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Plain CommonMark, no extensions registered.
     */
    constructor() {
        const ret = wasm.options_new();
        this.__wbg_ptr = ret;
        OptionsFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * The preset for untrusted Markdown: raw HTML omitted and
     * container nesting limited to 100, with no extension registered
     * and no input size limit.
     * @returns {Options}
     */
    static safe() {
        const ret = wasm.options_safe();
        return Options.__wrap(ret);
    }
    /**
     * Sets an option of a registered extension (a built-in, such as
     * `footnotes` with its `id_prefix`, a loaded package, or a host
     * extension): a string, boolean, or number of the declared type.
     * Every parse hands it to the extension; a host extension's `init`
     * receives it.
     *
     * # Errors
     * An unknown extension or option, or a value of another type.
     * @param {string} extension
     * @param {string} name
     * @param {any} value
     */
    setExtensionOption(extension, name, value) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(extension, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.options_setExtensionOption(this.__wbg_ptr, ptr0, len0, ptr1, len1, value);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Sets a code highlighter for fenced blocks in HTML output,
     * replacing any previous one. `highlight(code, language)` returns
     * the inner HTML of the block's `<code>` element, escaping its own
     * text, or `null` or `undefined` to render the block as plain code.
     * A highlighter that throws renders that block as plain code, and
     * the document's problems report the error.
     * @param {Function} highlight
     */
    setHighlighter(highlight) {
        wasm.options_setHighlighter(this.__wbg_ptr, highlight);
    }
    /**
     * Limits highlighting to fenced code of at most `bytes` bytes of
     * UTF-8: a longer block renders as plain code, and the highlighter
     * is never called for it, so its code is never copied into
     * JavaScript. Safe integers above the platform maximum saturate.
     *
     * # Errors
     * Throws without changing the existing limit if `bytes` is not a
     * non-negative JavaScript safe integer (`0 <= bytes <= 2^53 - 1`).
     * @param {number} bytes
     */
    setMaxHighlightBytes(bytes) {
        const ret = wasm.options_setMaxHighlightBytes(this.__wbg_ptr, bytes);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Limits the input to `bytes` bytes of UTF-8: parsing, updating
     * or rendering a longer source throws. Safe integers above the
     * platform maximum saturate.
     *
     * # Errors
     * Throws without changing the existing limit if `bytes` is not a
     * non-negative JavaScript safe integer (`0 <= bytes <= 2^53 - 1`).
     * @param {number} bytes
     */
    setMaxInputBytes(bytes) {
        const ret = wasm.options_setMaxInputBytes(this.__wbg_ptr, bytes);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Limits container nesting to `depth` block quotes, list items
     * and block-holding extension blocks; a marker past the limit
     * stays text. Safe integers above the platform maximum saturate.
     *
     * # Errors
     * Throws without changing the existing limit if `depth` is not a
     * non-negative JavaScript safe integer (`0 <= depth <= 2^53 - 1`).
     * @param {number} depth
     */
    setMaxNesting(depth) {
        const ret = wasm.options_setMaxNesting(this.__wbg_ptr, depth);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Sets what the renderer does with raw HTML: `"allow"` (the
     * default) passes it through, `"escape"` shows it as text,
     * `"omit"` replaces it with `<!-- raw HTML omitted -->`.
     *
     * # Errors
     * Any other name, with the valid names in the message.
     * @param {string} policy
     */
    setRawHtml(policy) {
        const ptr0 = passStringToWasm0(policy, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.options_setRawHtml(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
}
if (Symbol.dispose) Options.prototype[Symbol.dispose] = Options.prototype.free;

/**
 * One problem the parse noticed, with its span into the source.
 *
 * Spans are byte offsets into the UTF-8 encoding of the source, the
 * same convention the core uses; JavaScript callers indexing the
 * source as UTF-16 should convert with `TextEncoder`.
 */
export class Problem {
    static __wrap(ptr) {
        const obj = Object.create(Problem.prototype);
        obj.__wbg_ptr = ptr;
        ProblemFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ProblemFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_problem_free(ptr, 0);
    }
    /**
     * The span's end, exclusive, as a byte offset into the source.
     * @returns {number}
     */
    get end() {
        const ret = wasm.problem_end(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * What the problem is, as one line.
     * @returns {string}
     */
    get message() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.problem_message(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The span's start, as a byte offset into the source.
     * @returns {number}
     */
    get start() {
        const ret = wasm.problem_start(this.__wbg_ptr);
        return ret >>> 0;
    }
}
if (Symbol.dispose) Problem.prototype[Symbol.dispose] = Problem.prototype.free;

/**
 * The document an `update` returns: the same surface a parsed
 * `Document` has — `html`, `problems`, and another `update` — plus
 * the changed spans of the update that produced it, so an editor can
 * re-render only what moved.
 */
export class UpdatedDocument {
    static __wrap(ptr) {
        const obj = Object.create(UpdatedDocument.prototype);
        obj.__wbg_ptr = ptr;
        UpdatedDocumentFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        UpdatedDocumentFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_updateddocument_free(ptr, 0);
    }
    /**
     * The same changed ranges as [`changed_spans`](Self::changed_spans),
     * each as `[start, end]` in UTF-16 code units: the offsets a
     * JavaScript string, and so an editor or a Yjs document, indexes
     * the new source by. The JSON tree's positions use the same
     * units.
     * @returns {Uint32Array}
     */
    changedSpansUtf16() {
        const ret = wasm.updateddocument_changedSpansUtf16(this.__wbg_ptr);
        var v1 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The changed byte ranges of the update that produced this
     * document, each as `[start, end]` bytes into the new source;
     * the reparse window extends to block boundaries and covers the
     * whole source on any full-parse fallback (including when the
     * source is unchanged), so the pairs are a superset of the real
     * edit, never a minimal diff. Otherwise, an update whose source
     * is identical reports an empty list.
     * @returns {Uint32Array}
     */
    changedSpans() {
        const ret = wasm.updateddocument_changedSpans(this.__wbg_ptr);
        var v1 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The document as normalized Markdown, as `Document.commonMark`
     * gives it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @returns {string}
     */
    commonMark() {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.updateddocument_commonMark(this.__wbg_ptr);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * The document's HTML, byte for byte as the Rust core renders it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @returns {string}
     */
    html() {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.updateddocument_html(this.__wbg_ptr);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * The document as the JSON tree format, as `Document.json` gives
     * it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @param {boolean | null} [pretty]
     * @returns {string}
     */
    json(pretty) {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.updateddocument_json(this.__wbg_ptr, isLikeNone(pretty) ? 0xFFFFFF : pretty ? 1 : 0);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * The document as mdast JSON, as `Document.mdast` gives it.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @param {boolean | null} [pretty]
     * @returns {string}
     */
    mdast(pretty) {
        let deferred2_0;
        let deferred2_1;
        try {
            const ret = wasm.updateddocument_mdast(this.__wbg_ptr, isLikeNone(pretty) ? 0xFFFFFF : pretty ? 1 : 0);
            var ptr1 = ret[0];
            var len1 = ret[1];
            if (ret[3]) {
                ptr1 = 0; len1 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred2_0 = ptr1;
            deferred2_1 = len1;
            return getStringFromWasm0(ptr1, len1);
        } finally {
            wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
        }
    }
    /**
     * The problems the parse noticed, in document order.
     * @returns {Problem[]}
     */
    problems() {
        const ret = wasm.updateddocument_problems(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Updates this document to `new_source` in place, as
     * `Document.updateInPlace` does; `changedSpans` then reports this
     * update's ranges.
     *
     * # Errors
     * A new source over the options' input limit, which leaves the
     * document as it was; otherwise only an engine bug would throw
     * here.
     * @param {string} new_source
     */
    updateInPlace(new_source) {
        const ptr0 = passStringToWasm0(new_source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.updateddocument_updateInPlace(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Updates again from this document, chaining an edit sequence.
     *
     * # Errors
     * Only an engine bug would throw here.
     * @param {string} new_source
     * @returns {UpdatedDocument}
     */
    update(new_source) {
        const ptr0 = passStringToWasm0(new_source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.updateddocument_update(this.__wbg_ptr, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return UpdatedDocument.__wrap(ret[0]);
    }
}
if (Symbol.dispose) UpdatedDocument.prototype[Symbol.dispose] = UpdatedDocument.prototype.free;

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
 * @param {string} html
 * @param {EagerEditReport} report
 * @returns {string}
 */
export function applyHtmlPatches(html, report) {
    const ret = wasm.applyHtmlPatches(html, report);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return takeFromExternrefTable0(ret[0]);
}

/**
 * Parses and renders in one call as plain CommonMark, in the format
 * named `format`: `"html"`, `"json"`, `"mdast"` or `"commonmark"`, the
 * names the CLI's `--format` takes. `pretty` indents the JSON and mdast
 * output. The `renderWith` form takes an options object.
 *
 * # Errors
 * An unknown format name; otherwise only an engine bug would throw
 * here.
 * @param {string} source
 * @param {string} format
 * @param {boolean | null} [pretty]
 * @returns {string}
 */
export function render(source, format, pretty) {
    let deferred4_0;
    let deferred4_1;
    try {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(format, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.render(ptr0, len0, ptr1, len1, isLikeNone(pretty) ? 0xFFFFFF : pretty ? 1 : 0);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * Parses and renders in one call, as plain CommonMark.
 *
 * The convenient path for callers who only want HTML. The `renderHtml`
 * form of the same call takes an options object.
 *
 * # Errors
 * Only an engine bug would throw here.
 * @param {string} source
 * @returns {string}
 */
export function renderHtml(source) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.renderHtml(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Parses and renders in one call with the given options.
 *
 * # Errors
 * A source over the options' input limit; otherwise only an engine
 * bug would throw here.
 * @param {string} source
 * @param {Options} options
 * @returns {string}
 */
export function renderHtmlWith(source, options) {
    let deferred3_0;
    let deferred3_1;
    try {
        _assertClass(options, Options);
        const ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.renderHtmlWith(ptr0, len0, options.__wbg_ptr);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Parses and renders in one call with the given options, in the format
 * named `format`, as `render` does.
 *
 * # Errors
 * An unknown format name, a source over the options' input limit;
 * otherwise only an engine bug would throw here.
 * @param {string} source
 * @param {string} format
 * @param {Options} options
 * @param {boolean | null} [pretty]
 * @returns {string}
 */
export function renderWith(source, format, options, pretty) {
    let deferred4_0;
    let deferred4_1;
    try {
        _assertClass(options, Options);
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(source, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(format, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.renderWith(ptr0, len0, ptr1, len1, options.__wbg_ptr, isLikeNone(pretty) ? 0xFFFFFF : pretty ? 1 : 0);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * The engine version, as in the C header's `zmark_version`.
 * @returns {string}
 */
export function version() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.version();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg_Error_208446807d0d1e30: function(arg0, arg1) {
            const ret = Error(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg___wbindgen_boolean_get_4f1baf9a00be3c74: function(arg0) {
            const v = arg0;
            const ret = typeof(v) === 'boolean' ? v : undefined;
            return isLikeNone(ret) ? 0xFFFFFF : ret ? 1 : 0;
        },
        __wbg___wbindgen_debug_string_f249a2a76caa9a55: function(arg0, arg1) {
            const ret = debugString(arg1);
            const ptr1 = passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg___wbindgen_is_function_741ff2bb612836f5: function(arg0) {
            const ret = typeof(arg0) === 'function';
            return ret;
        },
        __wbg___wbindgen_is_null_c22311b1cc228e3a: function(arg0) {
            const ret = arg0 === null;
            return ret;
        },
        __wbg___wbindgen_is_object_8b968c3ab8e96595: function(arg0) {
            const val = arg0;
            const ret = typeof(val) === 'object' && val !== null;
            return ret;
        },
        __wbg___wbindgen_is_string_fc456fee5d3317de: function(arg0) {
            const ret = typeof(arg0) === 'string';
            return ret;
        },
        __wbg___wbindgen_is_undefined_be5b34249ff1fc15: function(arg0) {
            const ret = arg0 === undefined;
            return ret;
        },
        __wbg___wbindgen_number_get_934b640d0889af78: function(arg0, arg1) {
            const obj = arg1;
            const ret = typeof(obj) === 'number' ? obj : undefined;
            getDataViewMemory0().setFloat64((arg0 >>> 0) + 8 * 1, isLikeNone(ret) ? 0 : ret, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, !isLikeNone(ret), true);
        },
        __wbg___wbindgen_string_get_7ce8eee7fd327545: function(arg0, arg1) {
            const obj = arg1;
            const ret = typeof(obj) === 'string' ? obj : undefined;
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg___wbindgen_throw_4c88d8bf264fd984: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_call_23089ef18de8d8c3: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5) {
            const ret = arg0.call(arg1, arg2, arg3, arg4, arg5);
            return ret;
        }, arguments); },
        __wbg_call_275b78b3b6520b92: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            const ret = arg0.call(arg1, arg2, arg3, arg4);
            return ret;
        }, arguments); },
        __wbg_call_40b008ba32f73991: function() { return handleError(function (arg0, arg1) {
            const ret = arg0.call(arg1);
            return ret;
        }, arguments); },
        __wbg_call_a410eb4b59ed5965: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.call(arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_call_fc92fee6137d452d: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg0.call(arg1, arg2, arg3);
            return ret;
        }, arguments); },
        __wbg_charCodeAt_851946d8f1279e11: function(arg0, arg1) {
            const ret = arg0.charCodeAt(arg1 >>> 0);
            return ret;
        },
        __wbg_entries_7bb1459bd9b5c2b9: function(arg0) {
            const ret = Object.entries(arg0);
            return ret;
        },
        __wbg_from_eac91875c8a5ffa4: function(arg0) {
            const ret = Array.from(arg0);
            return ret;
        },
        __wbg_get_2080c49015e35254: function() { return handleError(function (arg0, arg1) {
            const ret = Reflect.get(arg0, arg1);
            return ret;
        }, arguments); },
        __wbg_get_d7176cfb76d71114: function(arg0, arg1) {
            const ret = arg0[arg1 >>> 0];
            return ret;
        },
        __wbg_get_unchecked_e6325ad374eff861: function(arg0, arg1) {
            const ret = arg0[arg1 >>> 0];
            return ret;
        },
        __wbg_instanceof_Array_ff00140877e0a911: function(arg0) {
            let result;
            try {
                result = arg0 instanceof Array;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_Error_74e3cca0c4a69161: function(arg0) {
            let result;
            try {
                result = arg0 instanceof Error;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_isArray_bcf1376d0d732d08: function(arg0) {
            const ret = Array.isArray(arg0);
            return ret;
        },
        __wbg_join_0eb3fa0210561997: function(arg0, arg1, arg2) {
            const ret = arg0.join(getStringFromWasm0(arg1, arg2));
            return ret;
        },
        __wbg_length_b03a0fabb109b1e9: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_length_e83e819f48c774e4: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_new_37eb45aaf5eeb820: function() {
            const ret = new Array();
            return ret;
        },
        __wbg_new_cd4348290afae586: function() {
            const ret = new Object();
            return ret;
        },
        __wbg_new_with_length_a3dc62dea6e2e158: function(arg0) {
            const ret = new Array(arg0 >>> 0);
            return ret;
        },
        __wbg_of_e7ea0fcd535c1444: function(arg0, arg1) {
            const ret = Array.of(arg0, arg1);
            return ret;
        },
        __wbg_problem_new: function(arg0) {
            const ret = Problem.__wrap(arg0);
            return ret;
        },
        __wbg_push_c9f4893fc209f768: function(arg0, arg1) {
            const ret = arg0.push(arg1);
            return ret;
        },
        __wbg_set_2793479888329cb6: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = Reflect.set(arg0, arg1, arg2);
            return ret;
        }, arguments); },
        __wbg_set_d2d33b52458e984a: function(arg0, arg1, arg2) {
            arg0[arg1 >>> 0] = arg2;
        },
        __wbg_slice_8c7f01d7eb703b4e: function(arg0, arg1, arg2) {
            const ret = arg0.slice(arg1 >>> 0, arg2 >>> 0);
            return ret;
        },
        __wbg_toString_4d043badaf1f4f69: function(arg0) {
            const ret = arg0.toString();
            return ret;
        },
        __wbindgen_generic_0000000000000001: function(arg0) {
            // Cast intrinsic for `F64 -> Externref`.
            const ret = arg0;
            return ret;
        },
        __wbindgen_generic_0000000000000002: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            table.set(0, undefined);
            table.set(1024, undefined);
            table.set(1025, null);
            table.set(1026, true);
            table.set(1027, false);
        },
    };
    return {
        __proto__: null,
        "./zmark_bg.js": import0,
    };
}

const DocumentFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_document_free(ptr, 1));
const HostExtensionFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_hostextension_free(ptr, 1));
const IncrementalDocFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_incrementaldoc_free(ptr, 1));
const IncrementalSnapshotFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_incrementalsnapshot_free(ptr, 1));
const OptionsFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_options_free(ptr, 1));
const ProblemFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_problem_free(ptr, 1));
const UpdatedDocumentFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_updateddocument_free(ptr, 1));

function addToExternrefTable0(obj) {
    const idx = wasm.__externref_table_alloc();
    wasm.__wbindgen_externrefs.set(idx, obj);
    return idx;
}

function _assertClass(instance, klass) {
    if (!(instance instanceof klass)) {
        throw new Error(`expected instance of ${klass.name}`);
    }
}

function debugString(val) {
    switch (typeof val) {
        // primitive types
        case 'number':
        case 'boolean':
        case 'undefined':
        return `${val}`;
        case 'string':
        return JSON.stringify(val);
        case 'bigint':
        return `${val}n`;
        case 'symbol':
        return val.description !== undefined
            ? `Symbol(${val.description})`
            : 'Symbol';
        case 'function':
        return typeof val.name === 'string' && val.name !== ''
            ? `Function(${val.name})`
            : 'Function';
        case 'object': {
            if (val === null) {
                return 'null';
            }
            // objects
            if (Array.isArray(val)) {
                return '[' + Array.from(val, debugString).join(', ') + ']';
            }
            // errors
            if (val instanceof Error) {
                return `${val.name}: ${val.message}\n${val.stack}`;
            }

            const toStringOutput = toString.call(val);
            // Test for built-in
            const className = /\[object ([^\]]+)\]/.exec(toStringOutput)?.[1];

            // Failed to match the standard '[object ClassName]'
            if (className === undefined) {
                return toStringOutput;
            }
            if (className === 'Object') {
                // we're a user defined class or Object
                // JSON.stringify avoids problems with cycles, and is generally much
                // easier than looping through ownProperties of `val`.
                try {
                    return 'Object(' + JSON.stringify(val) + ')';
                } catch (_) {
                    return 'Object';
                }
            }
            // TODO we could test for more things here, like `Set`s and `Map`s.
            return className;
        }
        // Per MDN: 'This list of values is exhaustive.'
        // https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/typeof#description
    }
}

function getArrayJsValueFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    const mem = getDataViewMemory0();
    const result = [];
    for (let i = ptr; i < ptr + 4 * len; i += 4) {
        result.push(wasm.__wbindgen_externrefs.get(mem.getUint32(i, true)));
    }
    wasm.__externref_drop_slice(ptr, len);
    return result;
}

function getArrayU32FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint32ArrayMemory0().subarray(ptr / 4, ptr / 4 + len);
}

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
}

function getStringFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return decodeText(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

let cachedUint32ArrayMemory0 = null;
function getUint32ArrayMemory0() {
    if (cachedUint32ArrayMemory0 === null || cachedUint32ArrayMemory0.byteLength === 0) {
        cachedUint32ArrayMemory0 = new Uint32Array(wasm.memory.buffer);
    }
    return cachedUint32ArrayMemory0;
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function handleError(f, args) {
    try {
        return f.apply(this, args);
    } catch (e) {
        const idx = addToExternrefTable0(e);
        wasm.__wbindgen_exn_store(idx);
    }
}

function isLikeNone(x) {
    return x === undefined || x === null;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

function takeFromExternrefTable0(idx) {
    const value = wasm.__wbindgen_externrefs.get(idx);
    wasm.__externref_table_dealloc(idx);
    return value;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
cachedTextDecoder.decode();
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(bytes) {
    numBytesDecoded += bytes.length;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
        cachedTextDecoder.decode();
        numBytesDecoded = bytes.length;
    }
    return cachedTextDecoder.decode(bytes);
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedDataViewMemory0 = null;
    cachedUint32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (!module.ok) {
            throw new Error(`failed to fetch Wasm: ${module.status} ${module.statusText} fetching '${module.url}'`);
        }

        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
            } catch (e) {
                const validResponse = expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

let __wbg_init_promise;
async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;
    if (__wbg_init_promise === undefined) {
        __wbg_init_promise = __wbg_init_once(module_or_path);
        __wbg_init_promise.catch(() => { __wbg_init_promise = undefined; });
    }
    return __wbg_init_promise;
}

async function __wbg_init_once(module_or_path) {

    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }

    if (module_or_path === undefined) {
        module_or_path = new URL('zmark_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
